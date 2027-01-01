//! One turn, from the user's message to the last snapshot of the files.
//!
//! Worktree, setup commands, snapshot, agent, prompt: each step is a job, and the end of
//! one starts the next. [`Actor::finish_turn`] is the only way out, whatever happened.

use super::{
    Reply,
    actor::{Actor, Done, JobKind},
    checkpoint::{FolderUse, Ready, baseline, measure},
    message,
    queue::Steer,
    resume,
    session::Live,
    setup::{self, Progress},
    timeline::Verdict,
    unsaved::Changes,
    workspace::{self, Created},
    writer,
};
use crate::util::{internal, new_id, now};
use rustycrew_agents::{AgentCommand, Failure, capabilities, output_file};
use rustycrew_platform::shell::Shell;
use rustycrew_proto::*;
use rustycrew_store::Together;
use std::time::Duration;
use tokio::time::Instant;

/// How long a look at the commands left running may take.
const LOOK_LIMIT: Duration = Duration::from_secs(5);

fn millis(time: Duration) -> Millis {
    Millis::try_from(time.as_millis()).unwrap_or(Millis::MAX)
}

/// The turn in progress.
pub(super) struct OpenTurn {
    pub turn: Turn,
    /// What the user said. `None` when the agent started by itself.
    pub message: Option<QueuedMessage>,
    /// The agent works on it. Until then, what the agent says is about something else.
    pub prompted: bool,
    /// The user asked to stop.
    pub interrupted: bool,
    /// When to stop waiting for the agent to stop.
    pub kill_at: Option<Instant>,
    /// The folder, and whether its state before the turn was saved.
    folder: Option<FolderUse>,
    baseline: bool,
    /// Messages sent during the turn that the agent may not have read yet.
    pub steers: Vec<Steer>,
    /// What was done in a new worktree, until the agent starts in it.
    setup: Option<Progress>,
    /// Automatic tries in a row that led to this turn, see [`super::resume`].
    pub tries: u8,
    /// The queue was paused by a usage limit alone, before this turn.
    pub held: bool,
    /// The server is stopping while the agent works: whether the queue was not paused.
    pub cut: Option<bool>,
}

impl OpenTurn {
    /// A turn that nothing has happened in yet.
    fn new(turn: Turn) -> Self {
        Self {
            turn,
            message: None,
            prompted: false,
            interrupted: false,
            kill_at: None,
            folder: None,
            baseline: false,
            steers: Vec::new(),
            setup: None,
            tries: 0,
            held: false,
            cut: None,
        }
    }
}

impl Actor {
    /// Records the message and its turn, then prepares the agent.
    pub(super) async fn begin_turn(&mut self, message: QueuedMessage) -> Reply<()> {
        // What is newer must not be written first.
        self.retry().await?;
        self.catch_up_first().await?;
        let before = self.thread.clone();
        let parent = self
            .app
            .engine
            .parent_mode(&self.app, self.thread.origin.as_ref())
            .await?;
        if let Some(limit) = parent {
            let mode = &mut self.thread.config.mode;
            *mode = super::lower(*mode, limit);
        }
        let first = self.last_turn == 0 && self.thread.title == writer::UNTITLED;
        if first {
            self.thread.title = writer::heuristic_title(&message.text, &message.attachments);
        }
        // Whoever sends a message has seen the thread.
        self.thread.restart_resumed = false;
        let turn = self.new_turn();
        let item = self.timeline.new_item(
            Some(&turn.id),
            ItemBody::User {
                text: message.text.clone(),
                attachments: message.attachments.clone(),
                comments: message.comments.clone(),
                state: MessageState::Sent,
                fresh: message.fresh,
            },
        );
        self.thread.status = ThreadStatus::Starting;
        let mut waiting = self.queue.clone();
        waiting.retain(|queued| queued.id != message.id);
        let queue = (waiting.len() < self.queue.len()).then_some(waiting);
        if let Err(error) = self.save_start(&turn, vec![item], queue).await {
            self.thread = before;
            return Err(error);
        }
        if first {
            self.ask_for_title(&message);
        }
        self.open = Some(OpenTurn {
            message: Some(message),
            ..OpenTurn::new(turn)
        });
        self.prepare().await
    }

    /// The agent works without having been asked, e.g. because a background task ended.
    pub(super) async fn begin_agent_turn(&mut self) -> Reply<()> {
        let before = self.thread.clone();
        // The user did not take over: a limit met again still counts the earlier tries.
        let plan = self.thread.auto_resume.as_ref();
        let (tries, held) = plan.map_or((0, false), |plan| (plan.tries, plan.unpause));
        let mut turn = self.new_turn();
        if let Some(live) = &self.live {
            turn.config = live.config.clone();
        }
        self.thread.status = ThreadStatus::Running;
        if let Err(error) = self.save_start(&turn, Vec::new(), None).await {
            self.thread = before;
            return Err(error);
        }
        self.open = Some(OpenTurn {
            prompted: true,
            tries,
            held,
            ..OpenTurn::new(turn)
        });
        self.get_ready();
        Ok(())
    }

    fn new_turn(&mut self) -> Turn {
        self.last_turn += 1;
        let started_at = now();
        self.thread.last_activity_at = started_at;
        self.thread.turn_started_at = Some(started_at);
        self.thread.reason = None;
        self.thread.auto_resume = None;
        self.thread.stop_asked = false;
        (self.hold, self.review_at) = (None, None);
        if self.thread.settled_at.take().is_some() {
            self.thread.unsettled_at = Some(started_at);
        }
        Turn {
            id: new_id("turn").into(),
            thread_id: self.id.clone(),
            ordinal: self.last_turn,
            status: TurnStatus::Running,
            error: None,
            failure: None,
            config: self.thread.config.clone(),
            started_at,
            ended_at: None,
            usage: None,
            checkpoint: Checkpoint::Pending,
        }
    }

    /// Saves and publishes a turn that begins, rows of it, the queue its message leaves, and the
    /// thread. After a failure there is no such turn, and the queue is as it was.
    async fn save_start(
        &mut self,
        turn: &Turn,
        items: Vec<Item>,
        queue: Option<Vec<QueuedMessage>>,
    ) -> Reply<()> {
        let mut gate = self.app.hub.gate(&self.id).await;
        // Together, or a restart could find the message in both places, or in none. A refused
        // turn keeps its number, in case that is what the store refuses.
        let start = Together {
            turns: vec![turn.clone()],
            items,
            queue,
            ..Together::default()
        };
        let saved = self.app.store.save_together(&self.id, &start).await;
        saved.map_err(internal)?;
        for item in &start.items {
            self.crew_saw(item);
        }
        let mut begun = Changes {
            turns: start.turns,
            items: start.items,
            ..Changes::default()
        };
        if let Some(queue) = start.queue {
            self.queue = queue;
            self.thread.queue_paused &= !self.queue.is_empty();
            begun.queue = true;
        }
        self.tell(&mut gate, begun);
        self.keep_with(&mut gate, Changes::thread()).await;
        Ok(())
    }

    /// Ends a turn that nobody works on: a step of it failed, and nothing would start the next.
    pub(super) async fn end_abandoned(&mut self) {
        let Some(open) = self.open.as_ref().filter(|_| self.job.is_none()) else {
            return;
        };
        if open.prompted && self.live.is_some() {
            return;
        }
        tracing::error!(thread = %self.id, "nobody works on the turn, so it ends");
        let _ = if open.interrupted {
            self.finish_turn(TurnStatus::Interrupted, None).await
        } else {
            self.fail_turn("Something went wrong on the server. Its log has the details.")
                .await
        };
    }

    /// Has a better title found meanwhile.
    fn ask_for_title(&self, message: &QueuedMessage) {
        let (app, id) = (self.app.clone(), self.id.clone());
        let old = self.thread.title.clone();
        let agent = self.thread.config.agent.clone();
        let prompt = writer::title_prompt(message);
        tokio::spawn(async move {
            let answer = app.engine.write_title(&app, &agent, &prompt).await;
            let title = match answer {
                Ok(answer) => answer.as_deref().and_then(writer::clean_title),
                Err(error) => {
                    tracing::warn!(thread = %id, "no title from the writer: {error}");
                    None
                }
            };
            if let Some(title) = title {
                let retitle = app.engine.ask(&app, &id, move |actor| {
                    Box::pin(async move { actor.retitle(&old, title).await })
                });
                // The thread may be gone by now.
                let _ = retitle.await;
            }
        });
    }

    async fn prepare(&mut self) -> Reply<()> {
        let project = self.app.store.project(&self.thread.project_id).await;
        let missing = project
            .map_err(internal)?
            .is_some_and(|project| workspace::is_missing(&self.thread.workspace, &project));
        let Some(open) = self.open.as_ref().filter(|_| missing) else {
            self.get_ready();
            return Ok(());
        };
        let progress = Progress::new(&open.turn.id, self.rows.clone());
        self.thread.reason = Some(StatusReason::SettingUp);
        self.save_alone().await?;
        self.record(progress.key(), None, progress.body()).await?;
        let (app, thread) = (self.app.clone(), self.thread.clone());
        self.run_job(JobKind::Worktree, async move {
            Done::Worktree(workspace::create(&app, &thread, progress).await)
        });
        Ok(())
    }

    pub(super) async fn worktree_created(&mut self, created: Result<Created, String>) -> Reply<()> {
        let created = match created {
            Ok(created) => created,
            Err(error) => {
                return self
                    .fail_turn(format!("The worktree could not be created. {error}"))
                    .await;
            }
        };
        let Created {
            workspace,
            commands,
            progress,
        } = created;
        self.thread.workspace = workspace;
        self.save_alone().await?;
        let Some(open) = &self.open else {
            return Ok(());
        };
        if open.interrupted {
            return self.finish_turn(TurnStatus::Interrupted, None).await;
        }
        if commands.is_empty() {
            return self.set_up(progress).await;
        }
        if !self.may_set_up() {
            self.set_up(progress).await?;
            return self
                .notice(
                    NoticeLevel::Info,
                    "The setup commands of this project were not run: an agent started this thread, and it plans or does not have full access.",
                )
                .await;
        }
        let settings = self.app.store.settings().await.map_err(internal)?;
        let shell = Shell::choose(&settings.shell);
        let folder = self.thread.workspace.path.clone().into();
        let app = self.app.clone();
        self.run_job(JobKind::SetUp, async move {
            Done::SetUp(setup::run_commands(&app, progress, commands, shell, folder).await)
        });
        Ok(())
    }

    /// The worktree is ready for the agent.
    pub(super) async fn set_up(&mut self, mut progress: Progress) -> Reply<()> {
        progress.begin(setup::START_AGENT);
        self.record(progress.key(), None, progress.body()).await?;
        if let Some(open) = &mut self.open {
            open.setup = Some(progress);
        }
        self.get_ready();
        Ok(())
    }

    /// Claims the folder and saves its state.
    pub(super) fn get_ready(&mut self) {
        let Some(open) = &self.open else { return };
        let turn = open.turn.id.clone();
        let (app, thread) = (self.app.clone(), self.thread.clone());
        self.run_job(JobKind::Ready, async move {
            Done::Ready(baseline(&app, &thread, &turn).await)
        });
    }

    pub(super) async fn ready(&mut self, ready: Result<Ready, String>) -> Reply<()> {
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        match ready {
            Ok(ready) => {
                open.folder = Some(ready.folder);
                open.baseline = ready.baseline;
                if open.prompted {
                    return Ok(());
                }
                self.connect(false).await
            }
            Err(_) if open.prompted => Ok(()),
            Err(error) => self.fail_turn(error).await,
        }
    }

    pub(super) async fn launched(&mut self, live: Result<Box<Live>, String>) -> Reply<()> {
        match live {
            Ok(mut live) => {
                let copied_from = live.copied_from.take();
                self.live = Some(live);
                if let Some(holder) = copied_from {
                    let place = match holder {
                        SessionHolder::Terminal => "in a terminal",
                        SessionHolder::Program => "in another program",
                    };
                    let text = format!(
                        "This conversation is still open {place}. This thread goes on with a copy, so what is said there no longer appears here."
                    );
                    self.notice(NoticeLevel::Info, text).await?;
                }
                self.prompt().await
            }
            Err(error) => self.fail_turn(error).await,
        }
    }

    /// Hands the message to the agent.
    pub(super) async fn prompt(&mut self) -> Reply<()> {
        // It may have changed since the turn began.
        self.apply_mode();
        let (Some(open), Some(live)) = (&mut self.open, &mut self.live) else {
            return Ok(());
        };
        let Some(message) = &open.message else {
            return Ok(());
        };
        let images = capabilities(live.driver()).images;
        let earlier = live.earlier.take();
        let prompt = message::prompt(&self.app.config, message, images, earlier).await;
        // Fails when the agent just ended. Its last event, still to be read, tells why.
        let _ = live.session.commands.try_send(AgentCommand::Prompt(prompt));
        open.prompted = true;
        if let Some(mut progress) = open.setup.take() {
            progress.end(SetupState::Done);
            self.record(progress.key(), None, progress.body()).await?;
        }
        self.sync_status().await
    }

    pub(super) async fn fail_turn(&mut self, failure: impl Into<Failure>) -> Reply<()> {
        self.finish_turn(TurnStatus::Failed, Some(failure.into()))
            .await
    }

    /// Closes the turn and everything it left open. The user sees the thread at rest from
    /// here on; the files are measured after that. The turn is over whatever the store says:
    /// see [`super::unsaved`].
    pub(super) async fn finish_turn(
        &mut self,
        status: TurnStatus,
        failure: Option<Failure>,
    ) -> Reply<()> {
        self.cancel_job();
        let Some(open) = self.open.take() else {
            return Ok(());
        };
        let now = now();
        let mut turn = open.turn;
        turn.status = status;
        turn.ended_at = Some(now);
        let was_paused = self.thread.queue_paused;
        turn.failure = match failure.as_ref().filter(|_| status == TurnStatus::Failed) {
            Some(failure) => Some(TurnFailure {
                class: failure.class,
                retry_at: self.retry_at(failure.class, &turn.config.agent).await,
            }),
            None => None,
        };
        turn.error = failure.map(|failure| failure.message);
        if !open.baseline {
            turn.checkpoint = Checkpoint::Unavailable;
        }
        let keep_background = self.live.is_some();
        let mut items = self.timeline.close(keep_background);
        let mut queue = false;
        if status == TurnStatus::Completed && !open.interrupted {
            items.extend(mark(&open.steers, MessageState::Read));
        } else if !open.steers.is_empty() {
            items.extend(self.take_back(open.steers));
            self.pause_queue();
            queue = true;
        }
        if status == TurnStatus::Failed {
            // What comes next was written for a thread where this turn worked.
            self.pause_queue();
        }
        let requests = std::mem::take(&mut self.requests);
        // Whoever waits for one is told that nobody will answer.
        self.secrets.clear();
        self.crew_waits(None);
        self.thread.status = match status {
            TurnStatus::Failed => ThreadStatus::Failed,
            _ => ThreadStatus::Idle,
        };
        self.thread.reason = match &turn.failure {
            Some(failure) if failure.class == FailureClass::UsageLimit => {
                let resets_at = failure.retry_at;
                Some(StatusReason::UsageLimited { resets_at })
            }
            _ => None,
        };
        self.thread.auto_resume = match self.thread.reason {
            Some(StatusReason::UsageLimited { resets_at }) if !open.interrupted => {
                Some(AutoResume {
                    turn_id: turn.id.clone(),
                    at: resume::schedule(open.tries, resets_at, now, &self.id),
                    tries: open.tries,
                    unpause: open.held || !was_paused,
                    restart: false,
                })
            }
            _ => None,
        };
        self.follow_rows(false);
        if status == TurnStatus::Completed && self.thread.reason.is_none() {
            // It got through: another restart may take it up again.
            self.thread.restart_resumed = false;
        }
        self.thread.last_activity_at = now;
        self.thread.last_turn_ended_at = Some(now);
        self.thread.last_turn_outcome = outcome(status);
        if open.interrupted {
            // Whoever pressed Stop was looking.
            self.thread.see(now);
        }
        if status == TurnStatus::Failed {
            self.wake_up();
        }
        if let Some(unpause) = open.cut {
            let unpause = open.held || unpause;
            self.thread.cut_off(turn.id.clone(), now, unpause);
        }
        let ended = Changes {
            turns: vec![turn.clone()],
            items,
            requests: requests.into_values().map(|request| request.id).collect(),
            queue,
            thread: true,
            ..Changes::default()
        };
        self.keep(ended).await;
        if self.thread.auto_resume.is_some() {
            self.app.engine.ring_alarm();
        }
        if open.baseline {
            let (thread, path) = (self.id.clone(), self.thread.workspace.path.clone());
            let folder = open.folder;
            self.run_job(JobKind::Measure, async move {
                turn.checkpoint = measure(&thread, &path, &turn.id).await;
                drop(folder);
                Done::Measured(Box::new(turn))
            });
        }
        Ok(())
    }

    pub(super) async fn measured(&mut self, turn: Turn) -> Reply<()> {
        let measured = Changes {
            turns: vec![turn],
            ..Changes::default()
        };
        self.keep(measured).await;
        Ok(())
    }

    /// Puts messages the agent never read back in front of the queue. Their rows stay, and
    /// say that they were cancelled. The caller saves both.
    pub(super) fn take_back(&mut self, steers: Vec<Steer>) -> Vec<Item> {
        let items = mark(&steers, MessageState::Cancelled);
        let messages = steers.into_iter().map(|steer| steer.message);
        self.queue.splice(0..0, messages);
        items
    }

    /// The agent read the oldest messages sent into the turn.
    pub(super) async fn steers_were_read(&mut self, count: usize) -> Reply<()> {
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        let count = count.min(open.steers.len());
        let read: Vec<Steer> = open.steers.drain(..count).collect();
        let read = Changes {
            items: mark(&read, MessageState::Read),
            ..Changes::default()
        };
        // After an older version of these rows that may still have to be written.
        self.keep(read).await;
        Ok(())
    }

    /// When it makes sense to try again after a failure of this kind.
    async fn retry_at(&self, class: FailureClass, agent: &AgentId) -> Option<Millis> {
        if class != FailureClass::UsageLimit {
            return None;
        }
        // Without them the user still sees that a limit was reached.
        let limits = self.app.store.limits().await.unwrap_or_default();
        next_reset(&limits, agent, now())
    }

    /// The agent told its limits after it had stopped because of one.
    pub(super) async fn follow_limits(&mut self) -> Reply<()> {
        if !matches!(self.thread.reason, Some(StatusReason::UsageLimited { .. })) {
            return Ok(());
        }
        let agent = &self.thread.config.agent;
        let resets_at = self.retry_at(FailureClass::UsageLimit, agent).await;
        let reason = Some(StatusReason::UsageLimited { resets_at });
        if resets_at.is_none() || reason == self.thread.reason {
            return Ok(());
        }
        self.thread.reason = reason;
        let id = &self.id;
        if let Some(plan) = self.thread.auto_resume.as_mut().filter(|p| p.at.is_some()) {
            plan.at = resume::schedule(plan.tries, resets_at, now(), id);
        }
        self.save_alone().await?;
        self.app.engine.ring_alarm();
        Ok(())
    }

    /// Makes the thread tell what still runs. Returns whether that changed. With
    /// `follow_up`, the agent is there and may start a turn about a task that just ended.
    pub(super) fn follow_rows(&mut self, follow_up: bool) -> bool {
        let in_runs = u32::try_from(self.crew.at_work()).unwrap_or(u32::MAX);
        let subagents = self.timeline.subagent_count().saturating_add(in_runs);
        let mut changed = self.thread.subagent_count != subagents;
        self.thread.subagent_count = subagents;
        self.review_at = None;
        if self.open.is_some() || self.thread.status != ThreadStatus::Idle {
            self.hold = None;
            return changed;
        }
        let timing = &self.app.engine.timing;
        let patience = millis(timing.command_working);
        let (at, clock) = (now(), Instant::now());
        let count = self.timeline.background_count();
        let (working, next) = self.timeline.working(patience);
        let was_working = self.thread.is_working();
        if working > 0 || !follow_up {
            self.hold = None;
        } else if was_working && self.hold.is_none() {
            self.hold = Some(clock + timing.handover);
        }
        let held = self.hold.filter(|until| *until > clock);
        let busy = working > 0 || held.is_some();
        let reason = (busy || count > 0).then_some(StatusReason::Background {
            count,
            quiet: !busy,
        });
        changed |= self.thread.reason != reason;
        self.thread.reason = reason;
        if was_working && !busy {
            // Done only now, however long ago the turn ended.
            self.hold = None;
            self.thread.last_turn_ended_at = Some(at);
            self.thread.last_turn_outcome = Some(TurnOutcome::Completed);
            self.thread.last_activity_at = at;
            changed = true;
        }
        self.review_at = held.or_else(|| {
            let left = u64::try_from(next?.saturating_sub(at)).unwrap_or(0);
            Some(clock + Duration::from_millis(left))
        });
        changed
    }

    /// Finds out which commands that have run for long are servers.
    async fn look_at_commands(&mut self) {
        let timing = self.app.engine.timing;
        let suspects = self
            .timeline
            .suspects(now(), millis(timing.command_working));
        if suspects.is_empty() {
            return;
        }
        let look = tokio::task::spawn_blocking(move || {
            let listens = |call: &ToolCall| (timing.listens)(&output_file(call)?);
            let seen = suspects.into_iter();
            seen.map(|(id, call)| (id, listens(&call)))
                .collect::<Vec<_>>()
        });
        let Ok(Ok(seen)) = tokio::time::timeout(LOOK_LIMIT, look).await else {
            // As if they were servers: what cannot be seen must not keep a thread working.
            let suspects = self
                .timeline
                .suspects(now(), millis(timing.command_working));
            for (id, _) in suspects {
                self.timeline.judge(id, Verdict::Server);
            }
            return;
        };
        let again = now().saturating_add(millis(timing.look_again));
        for (id, listens) in seen {
            let verdict = match listens {
                Some(false) => Verdict::Works(again),
                // Where nobody can tell, time decides.
                Some(true) | None => Verdict::Server,
            };
            self.timeline.judge(id, verdict);
        }
    }

    /// A deadline passed: a wait for the agent's next turn, or for a look at a command.
    pub(super) async fn review(&mut self) -> Reply<()> {
        self.look_at_commands().await;
        if self.follow_rows(false) {
            self.save_alone().await?;
        }
        Ok(())
    }

    /// Makes the thread's status follow what happens in the open turn.
    async fn sync_status(&mut self) -> Reply<()> {
        let gate = self.app.hub.gate(&self.id).await;
        if self.follow_requests() {
            self.save_thread(&gate).await?;
        }
        Ok(())
    }

    /// Returns whether that changed something.
    pub(super) fn follow_requests(&mut self) -> bool {
        let Some(open) = &self.open else {
            return false;
        };
        let asked = |questions: bool| {
            self.requests.values().any(|request| {
                matches!(
                    request.body,
                    RequestBody::Questions { .. } | RequestBody::Secret { .. }
                ) == questions
            })
        };
        let status = if asked(false) {
            ThreadStatus::NeedsApproval
        } else if asked(true) {
            ThreadStatus::NeedsAnswer
        } else if open.prompted {
            ThreadStatus::Running
        } else {
            ThreadStatus::Starting
        };
        if status == self.thread.status {
            return false;
        }
        self.thread.status = status;
        if status != ThreadStatus::Starting {
            self.thread.reason = None;
        }
        true
    }
}

/// The rows of messages sent into a turn, with what became of them.
fn mark(steers: &[Steer], now: MessageState) -> Vec<Item> {
    let marked = steers.iter().map(|steer| {
        let mut item = steer.item.clone();
        if let ItemBody::User { state, .. } = &mut item.body {
            *state = now;
        }
        item
    });
    marked.collect()
}

/// `None` while the turn runs.
pub(super) fn outcome(status: TurnStatus) -> Option<TurnOutcome> {
    match status {
        TurnStatus::Running | TurnStatus::Unknown => None,
        TurnStatus::Completed => Some(TurnOutcome::Completed),
        TurnStatus::Interrupted => Some(TurnOutcome::Interrupted),
        TurnStatus::Failed => Some(TurnOutcome::Failed),
    }
}

/// When an agent whose usage limit is reached can work again: once every full window has
/// started anew. Agents do not always say which one is full, so else the fullest counts.
fn next_reset(limits: &[LimitWindow], agent: &AgentId, now: Millis) -> Option<Millis> {
    const FULL: f64 = 0.99;
    let open: Vec<(f64, Millis)> = limits
        .iter()
        .filter(|limit| limit.agent == *agent)
        .filter_map(|limit| Some((limit.used, limit.resets_at.filter(|at| *at > now)?)))
        .collect();
    let full = open.iter().filter(|(used, _)| *used >= FULL);
    let fullest = open.iter().max_by(|a, b| a.0.total_cmp(&b.0));
    full.map(|(_, at)| *at).max().or(fullest.map(|(_, at)| *at))
}

/// Whether a new row shows that the agent is at work.
pub(super) fn is_work(body: &ItemBody) -> bool {
    body.is_open()
        || matches!(
            body,
            ItemBody::Assistant { .. } | ItemBody::Reasoning { .. } | ItemBody::Tool(_)
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_ends_with_the_last_full_window() {
        let window = |agent: &str, used, resets_at| LimitWindow {
            agent: agent.into(),
            label: "Window".into(),
            used,
            resets_at,
            updated_at: 0,
            window_ms: None,
        };
        let agent = AgentId::new("a");
        let next = |limits: &[LimitWindow]| next_reset(limits, &agent, 100);
        assert_eq!(next(&[]), None);
        assert_eq!(next(&[window("b", 1.0, Some(200))]), None, "another agent");
        assert_eq!(next(&[window("a", 1.0, Some(100))]), None, "over already");
        assert_eq!(next(&[window("a", 1.0, None)]), None);
        let both = [window("a", 1.0, Some(200)), window("a", 0.99, Some(300))];
        assert_eq!(next(&both), Some(300));
        let one = [window("a", 0.5, Some(900)), window("a", 0.98, Some(300))];
        assert_eq!(next(&one), Some(300), "the fullest");
    }
}

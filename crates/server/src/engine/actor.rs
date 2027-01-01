//! The task that owns one thread. Everything that changes a thread runs here, one step
//! at a time, so nothing in it needs a lock.
//!
//! Slow work (git, starting an agent) is a [`Job`] polled next to the mailbox: Stop is
//! always heard at once.

use super::{
    Op, Reply,
    checkpoint::{Ready, Revert},
    conflict,
    crew::Book,
    invalid,
    secrets::Outcome,
    session::{Closing, Live, wait},
    setup::Progress,
    timeline::Timeline,
    turn::OpenTurn,
    unsaved::{Changes, Unsaved},
    workspace::{Cleanup, Created, is_missing, shared_worktree},
    writer::MAX_TITLE_CHARS,
};
use crate::{
    Shared,
    hub::Gate,
    terminals,
    util::{first_chars, internal, now},
};
use futures_util::future::BoxFuture;
use rustycrew_agents::{AgentCommand, AgentEvent};
use rustycrew_proto::{rpc::ThreadPatch, *};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, PoisonError},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{Instant, sleep_until, timeout},
};

/// Streamed text joined into one change while the agent is faster than us.
const MAX_JOINED: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JobKind {
    Worktree,
    SetUp,
    Ready,
    Launch,
    Measure,
    Revert,
    Delete,
}

/// How a job ended.
pub(super) enum Done {
    Worktree(Result<Created, String>),
    SetUp(Progress),
    Ready(Result<Ready, String>),
    Launched(Result<Box<Live>, String>),
    Measured(Box<Turn>),
    Reverted {
        revert: Revert,
        result: Reply<()>,
    },
    Deleted {
        reply: oneshot::Sender<Reply<()>>,
        result: Reply<()>,
    },
}

pub(super) struct Job {
    pub kind: JobKind,
    /// Never locked: the mutex only makes the actor `Sync`, which its futures need.
    work: Mutex<BoxFuture<'static, Done>>,
}

/// A call that waits for the job to end.
pub(super) enum Deferred {
    Revert(Revert),
    Delete {
        worktree: bool,
        reply: oneshot::Sender<Reply<()>>,
    },
}

impl Job {
    fn work_mut(&mut self) -> &mut BoxFuture<'static, Done> {
        self.work.get_mut().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(super) struct Actor {
    pub app: Shared,
    pub id: ThreadId,
    pub thread: Thread,
    pub queue: Vec<QueuedMessage>,
    /// Queued messages that start as soon as they can, also while the queue is paused.
    pub urgent: Vec<QueuedId>,
    /// Requests by the agent's id.
    pub requests: HashMap<String, Request>,
    /// Secrets asked for in this turn whose answer no call has read, by the id of their request.
    pub secrets: HashMap<String, watch::Sender<Option<Outcome>>>,
    pub timeline: Timeline,
    pub crew: Book,
    /// Ordinal of the newest turn.
    pub last_turn: u32,
    pub open: Option<OpenTurn>,
    pub live: Option<Box<Live>>,
    /// The agent used before, on its way out.
    pub closing: Option<Closing>,
    pub job: Option<Job>,
    /// Rows written by jobs.
    pub rows: mpsc::Sender<AgentEvent>,
    written: mpsc::Receiver<AgentEvent>,
    /// Read from the agent but not handled yet.
    pub next_event: Option<AgentEvent>,
    /// Until when the thread counts as at work although its last background task ended.
    pub hold: Option<Instant>,
    /// When to look again at what still runs.
    pub review_at: Option<Instant>,
    pub deferred: VecDeque<Deferred>,
    /// What the store did not take yet.
    pub unsaved: Unsaved,
    deleting: bool,
    ended: bool,
}

/// What woke the actor up.
enum Wake {
    Op(Option<Op>),
    Row(AgentEvent),
    Done(Done),
    /// `None` when the agent ended without a word.
    Event(Option<AgentEvent>),
    Flush,
    Kill,
    Review,
    Retry,
    Idle,
}

impl Actor {
    pub async fn run(app: Shared, id: ThreadId, mut mailbox: mpsc::UnboundedReceiver<Op>) {
        let mut actor = match Self::load(&app, &id).await {
            Ok(Some(actor)) => actor,
            // Callers whose request is dropped look up why.
            Ok(None) | Err(_) => return app.engine.remove(&id),
        };
        let mut idle_at = actor.idle_at();
        while !actor.ended {
            actor.end_abandoned().await;
            if actor.is_idle() && actor.go_on().await {
                continue;
            }
            let wake = actor.sleep(&mut mailbox, idle_at).await;
            if matches!(wake, Wake::Review | Wake::Retry) {
                // Nothing happened: looking at a command does not make it live longer.
                idle_at = idle_at.min(actor.idle_at());
            } else if !matches!(wake, Wake::Idle) {
                idle_at = actor.idle_at();
            } else if actor.leave(&mailbox).await {
                return;
            }
            // Already logged. The thread stays usable, as far as the store allows.
            let _ = actor.wake(wake).await;
        }
    }

    /// When to end the agent if nothing happens. Work it left behind gets more time.
    fn idle_at(&self) -> Instant {
        let timing = &self.app.engine.timing;
        let working = self.timeline.background_count() > 0;
        Instant::now()
            + if working {
                timing.background
            } else {
                timing.idle
            }
    }

    async fn load(app: &Shared, id: &ThreadId) -> Reply<Option<Self>> {
        let store = &app.store;
        let Some(thread) = store.thread(id).await.map_err(internal)? else {
            return Ok(None);
        };
        let (rows, written) = mpsc::channel(64);
        let turns = store.turns(id).await.map_err(internal)?;
        let mut actor = Self {
            queue: store.queue(id).await.map_err(internal)?,
            timeline: Timeline::after(store.last_ordinal(id).await.map_err(internal)?),
            crew: Book::default(),
            last_turn: store.last_turn_ordinal(id).await.map_err(internal)?,
            app: app.clone(),
            id: id.clone(),
            thread,
            urgent: Vec::new(),
            requests: HashMap::new(),
            secrets: HashMap::new(),
            open: None,
            live: None,
            closing: None,
            job: None,
            rows,
            written,
            next_event: None,
            hold: None,
            review_at: None,
            deferred: VecDeque::new(),
            unsaved: Unsaved::default(),
            deleting: false,
            ended: false,
        };
        actor.clean_up(turns).await?;
        Ok(Some(actor))
    }

    async fn sleep(&mut self, mailbox: &mut mpsc::UnboundedReceiver<Op>, idle_at: Instant) -> Wake {
        let idle = self.is_idle();
        // Between turns the end snapshot comes first: what an agent does on its own
        // meanwhile belongs to the next turn.
        let listening = self.open.is_some() || self.job.is_none();
        if listening && let Some(event) = self.next_event.take() {
            return Wake::Event(Some(event));
        }
        let kill_at = self.open.as_ref().and_then(|open| open.kill_at);
        let flush_at = [self.timeline.flush_at, self.crew.flush_at];
        let flush_at = flush_at.into_iter().flatten().min();
        tokio::select! {
            biased;
            op = mailbox.recv() => Wake::Op(op),
            Some(event) = self.written.recv() => Wake::Row(event),
            done = finish(&mut self.job) => {
                self.job = None;
                Wake::Done(done)
            }
            () = at(flush_at) => Wake::Flush,
            () = at(kill_at) => Wake::Kill,
            () = at(self.review_at) => Wake::Review,
            () = at(self.unsaved.retry_at) => Wake::Retry,
            event = next(&mut self.live), if listening => Wake::Event(event),
            () = sleep_until(idle_at), if idle && self.unsaved.is_empty() => Wake::Idle,
        }
    }

    async fn wake(&mut self, wake: Wake) -> Reply<()> {
        match wake {
            Wake::Op(Some(op)) => {
                op(self).await;
                Ok(())
            }
            // The registry only lets go of an actor that asked for it.
            Wake::Op(None) => {
                self.ended = true;
                Ok(())
            }
            Wake::Row(event) => self.event(event).await,
            Wake::Done(done) => {
                while let Ok(event) = self.written.try_recv() {
                    // Already logged. The turn waits for the end of the job.
                    let _ = self.event(event).await;
                }
                self.done(done).await
            }
            Wake::Event(Some(event)) => {
                let event = self.join(event);
                self.event(event).await
            }
            Wake::Event(None) => self.agent_gone(None).await,
            Wake::Flush => self.flush().await,
            Wake::Kill => self.kill().await,
            Wake::Review => self.review().await,
            Wake::Retry => self.retry_everything().await,
            Wake::Idle => Ok(()),
        }
    }

    /// Joins pieces of the same text that already arrived, to publish them as one.
    fn join(&mut self, event: AgentEvent) -> AgentEvent {
        let AgentEvent::Append { key, mut text } = event else {
            return event;
        };
        while text.len() < MAX_JOINED
            && let Some(live) = &mut self.live
            && let Ok(next) = live.session.events.try_recv()
        {
            match next {
                AgentEvent::Append {
                    key: other,
                    text: more,
                } if other == key => text.push_str(&more),
                other => {
                    self.next_event = Some(other);
                    break;
                }
            }
        }
        AgentEvent::Append { key, text }
    }

    async fn done(&mut self, done: Done) -> Reply<()> {
        match done {
            Done::Worktree(created) => self.worktree_created(created).await,
            Done::SetUp(progress) => self.set_up(progress).await,
            Done::Ready(ready) => self.ready(ready).await,
            Done::Launched(live) => self.launched(live).await,
            Done::Measured(turn) => self.measured(*turn).await,
            Done::Reverted { revert, result } => {
                self.reverted(revert, result).await;
                Ok(())
            }
            Done::Deleted { reply, result } => {
                self.deleted(reply, result).await;
                Ok(())
            }
        }
    }

    pub fn run_job(&mut self, kind: JobKind, work: impl Future<Output = Done> + Send + 'static) {
        self.job = Some(Job {
            kind,
            work: Mutex::new(Box::pin(work)),
        });
    }

    /// Drops the job, and what it wrote that nobody read.
    pub fn cancel_job(&mut self) {
        self.job = None;
        while self.written.try_recv().is_ok() {}
    }

    /// No turn, and nothing left to do for the last one.
    pub fn is_idle(&self) -> bool {
        self.open.is_none() && self.job.is_none()
    }

    /// The user sees the agent working, and did not ask it to stop.
    pub fn is_working(&self) -> bool {
        self.open.as_ref().is_some_and(|open| !open.interrupted)
    }

    /// Starts what was waiting for the thread to be idle. False when nothing was.
    async fn go_on(&mut self) -> bool {
        match self.deferred.pop_front() {
            Some(Deferred::Revert(revert)) => {
                self.revert(revert).await;
                return true;
            }
            Some(Deferred::Delete { worktree, reply }) => {
                self.delete(worktree, reply).await;
                return true;
            }
            None => {}
        }
        // The queue waits for the store, and goes on by itself once everything is written.
        if self.thread.archived_at.is_some() || self.unsaved.is_blocking() {
            return false;
        }
        match self.next_message() {
            // The message is still queued when its turn did not begin. Trying again at once would not help.
            Some(message) => match self.begin_turn(message).await {
                Ok(()) => true,
                // The turn has the message, but nobody works on it: the main loop ends it.
                Err(_) if self.open.is_some() => true,
                Err(_) => {
                    self.thread.queue_paused = true;
                    self.keep(Changes::thread()).await;
                    false
                }
            },
            None => false,
        }
    }

    /// Ends the agent after a long silence. False when a call came in meanwhile.
    async fn leave(&mut self, mailbox: &mpsc::UnboundedReceiver<Op>) -> bool {
        self.retire().await;
        wait(self.closing.clone()).await;
        self.unsaved.is_empty() && self.app.engine.remove_if_unused(&self.id, mailbox)
    }

    /// Publishes the thread to every client. The caller holds its gate.
    pub async fn save_thread(&self, _gate: &Gate) -> Reply<()> {
        self.app
            .store
            .thread_save(&self.thread)
            .await
            .map_err(internal)?;
        self.app.hub.shell(ShellChange::Thread {
            thread: self.thread.clone(),
        });
        self.app.engine.changed.notify_waiters();
        Ok(())
    }

    pub async fn save_alone(&self) -> Reply<()> {
        let gate = self.app.hub.gate(&self.id).await;
        self.save_thread(&gate).await
    }

    /// Whether it takes messages.
    pub fn available(&self) -> Reply<()> {
        self.refuse_if_deleting()?;
        if self.thread.archived_at.is_some() {
            return conflict("This thread is archived. Restore it to go on.");
        }
        Ok(())
    }

    pub fn refuse_if_deleting(&self) -> Reply<()> {
        if self.deleting {
            return conflict("This thread is being deleted.");
        }
        Ok(())
    }
}

async fn finish(job: &mut Option<Job>) -> Done {
    match job {
        Some(job) => job.work_mut().await,
        None => std::future::pending().await,
    }
}

async fn next(live: &mut Option<Box<Live>>) -> Option<AgentEvent> {
    match live {
        Some(live) => live.session.events.recv().await,
        None => std::future::pending().await,
    }
}

async fn at(time: Option<Instant>) {
    match time {
        Some(time) => sleep_until(time).await,
        None => std::future::pending().await,
    }
}

/// Calls.
impl Actor {
    pub(super) async fn update(&mut self, mut patch: ThreadPatch) -> Reply<Thread> {
        self.refuse_if_deleting()?;
        let title = patch.title.as_deref().map(clean_title).transpose()?;
        let config = match patch.config.take() {
            Some(config) => {
                let config = self.app.engine.supported(&self.app, config).await?;
                self.refuse_above_parent(config.mode).await?;
                Some(config)
            }
            None => None,
        };
        if patch.archived == Some(true) && (self.open.is_some() || self.thread.is_working()) {
            return conflict("The agent is still working. Stop it before you archive this thread.");
        }
        let background = self.unfinished_background();
        self.thread
            .check_place(&patch, self.queue.len(), background, now())?;
        if let Some(title) = title {
            self.thread.title = title;
        }
        self.thread.apply_place(&patch, now());
        if patch.archived == Some(true) || patch.settled == Some(true) {
            self.thread.auto_resume = None;
        }
        // Also a thread waiting for its limit that was just woken: the alarm passed it over.
        if self.thread.is_snoozed() || self.thread.auto_resume.is_some() {
            self.app.engine.alarm.notify_one();
        }
        if let Some(config) = config {
            self.thread.config = config;
            self.apply_mode();
        }
        self.save_alone().await?;
        if patch.archived == Some(true) || patch.settled == Some(true) {
            self.retire().await;
        }
        Ok(self.thread.clone())
    }

    /// Background tasks that settling the thread would cut short.
    pub(super) fn unfinished_background(&self) -> u32 {
        let count = self.timeline.background_count();
        count.max(u32::from(self.thread.is_working()))
    }

    /// The agent gets a new permission mode at once, everything else next turn.
    pub(super) fn apply_mode(&mut self) {
        let Some(live) = &mut self.live else { return };
        if live.config.agent == self.thread.config.agent {
            let config = RunConfig {
                mode: self.thread.config.mode,
                ..live.config.clone()
            };
            let native = self.app.catalog.native(&config);
            live.configure(&config, native);
        }
    }

    async fn refuse_above_parent(&self, mode: PermissionMode) -> Reply<()> {
        let limit = self
            .app
            .engine
            .parent_mode(&self.app, self.thread.origin.as_ref())
            .await?;
        match limit {
            Some(limit) if super::rank(mode) > super::rank(limit) => conflict(format!(
                "Another thread started this one, so it cannot have more rights than that thread: at most “{}”.",
                limit.label()
            )),
            _ => Ok(()),
        }
    }

    /// Lends the thread to a caller that edits it. Its status stays ours.
    pub(super) async fn touch(
        &mut self,
        lend: oneshot::Sender<Thread>,
        edited: oneshot::Receiver<Thread>,
    ) -> Reply<Thread> {
        let _ = lend.send(self.thread.clone());
        // An error means that the caller gave up.
        if let Ok(edited) = edited.await {
            let was_open = !is_over(&self.thread);
            self.thread = Thread {
                id: self.id.clone(),
                status: self.thread.status,
                queue_paused: self.thread.queue_paused,
                ..edited
            };
            self.save_alone().await?;
            if was_open && is_over(&self.thread) {
                self.settle_with_pull_request().await?;
            }
        }
        Ok(self.thread.clone())
    }

    /// Replaces a title nobody chose.
    pub(super) async fn retitle(&mut self, old: &str, new: String) -> Reply<()> {
        if self.thread.title != old {
            return Ok(());
        }
        self.thread.title = new;
        self.save_alone().await
    }

    pub(super) async fn respond(&mut self, id: &RequestId, mut answer: RequestAnswer) -> Reply<()> {
        let found = self.requests.iter().find(|(_, request)| request.id == *id);
        let Some((native, request)) = found.map(|(native, r)| (native.clone(), r.clone())) else {
            return conflict("This request was already answered or is no longer needed.");
        };
        fits(&request.body, &answer)?;
        if matches!(request.body, RequestBody::Secret { .. }) {
            return self.answer_secret(&native, answer).await;
        }
        if let RequestAnswer::ApprovePlan { mode } = &mut answer {
            self.refuse_above_parent(*mode).await?;
            if let Some(live) = &self.live {
                let config = RunConfig {
                    mode: *mode,
                    ..live.config.clone()
                };
                *mode = self.app.engine.supported(&self.app, config).await?.mode;
            }
        }
        let sent = self.live.as_ref().is_some_and(|live| {
            let command = AgentCommand::Respond {
                request_id: native.clone(),
                answer: answer.clone(),
            };
            live.session.commands.try_send(command).is_ok()
        });
        if !sent {
            return conflict("The agent is no longer waiting for this answer.");
        }
        // From here on the agent has it: a full disk must not make it look refused.
        if let Some(answered) = answered(&request, &answer) {
            let item = self.timeline.new_item(Some(&request.turn_id), answered);
            if let Err(error) = self.save_rows(vec![item]).await {
                tracing::warn!(thread = %self.id, "an answer is not in the conversation: {error}");
            }
        }
        if let RequestAnswer::ApprovePlan { mode } = answer {
            // The agent changes its own mode when it gets this answer.
            for config in [
                Some(&mut self.thread.config),
                self.live.as_mut().map(|live| &mut live.config),
            ]
            .into_iter()
            .flatten()
            {
                config.mode = mode;
                config.plan = false;
            }
        }
        if let Err(error) = self.close_request(&native).await {
            tracing::warn!(thread = %self.id, "an answered request is still stored: {error}");
        }
        Ok(())
    }

    /// Stops the agent and holds the queue.
    pub(super) async fn interrupt(&mut self) -> Reply<()> {
        if self.is_idle() && self.repair().await? {
            return Ok(());
        }
        let mut changed = self.thread.auto_resume.take().is_some();
        if self.open.is_some() {
            // Kept, should the server be lost before the agent has stopped.
            self.thread.stop_asked = true;
            changed = true;
        }
        if !self.queue.is_empty() {
            self.pause_queue();
            self.urgent.clear();
            changed = true;
        }
        if changed {
            self.keep(Changes::thread()).await;
        }
        let grace = self.app.engine.timing.stop_grace;
        if self.open.is_none() && self.unfinished_background() > 0 {
            if self.thread.is_working() {
                // Stopped, not done. Whoever pressed Stop was looking.
                let now = now();
                (self.thread.reason, self.hold) = (None, None);
                self.thread.last_turn_outcome = Some(TurnOutcome::Interrupted);
                self.thread.last_turn_ended_at = Some(now);
                self.thread.see(now);
                self.retire().await;
                self.keep(Changes::thread()).await;
                return Ok(());
            }
            // What the last turn left behind ends with its agent.
            self.retire().await;
            return Ok(());
        }
        let Some(open) = self.open.as_mut().filter(|open| !open.interrupted) else {
            return Ok(());
        };
        open.interrupted = true;
        if open.prompted {
            open.kill_at = Some(Instant::now() + grace);
            let told = self.live.as_ref().is_some_and(|live| {
                let commands = &live.session.commands;
                commands.try_send(AgentCommand::Interrupt).is_ok()
            });
            return if told { Ok(()) } else { self.kill().await };
        }
        // A worktree is on its way: the thread has to know about it before it stops.
        if self.job.as_ref().map(|job| job.kind) == Some(JobKind::Worktree) {
            return Ok(());
        }
        self.finish_turn(TurnStatus::Interrupted, None).await
    }

    /// The agent does not react: its process has to go.
    async fn kill(&mut self) -> Reply<()> {
        if let Some(open) = &mut self.open {
            // Once: a time that has passed would wake the actor again and again.
            open.kill_at = None;
        }
        self.live = None;
        self.next_event = None;
        self.close_rows().await;
        // Already logged. The turn ends without this line too.
        let _ = self
            .notice(
                NoticeLevel::Warning,
                "The agent did not stop when asked, so its process was ended. The next message continues the conversation in a new one.",
            )
            .await;
        self.finish_turn(TurnStatus::Interrupted, None).await
    }

    pub(super) async fn restart_session(&mut self) -> Reply<()> {
        if let Some(open) = self.open.as_mut().filter(|open| open.prompted) {
            open.interrupted = true;
            self.pause_queue();
            self.finish_turn(TurnStatus::Interrupted, None).await?;
        }
        self.retire().await;
        Ok(())
    }

    /// The server is stopping.
    pub(super) async fn shut_down(&mut self) {
        let unpause = !self.thread.queue_paused;
        self.pause_queue();
        self.ended = true;
        self.await_worktree().await;
        // Not a thread that waits for the user, or that the user is stopping.
        let cut = !self.thread.stop_asked && self.thread.is_working();
        if let Some(open) = &mut self.open {
            open.cut = cut.then_some(unpause);
            let _ = self.finish_turn(TurnStatus::Interrupted, None).await;
        } else {
            if cut {
                // The turn has ended, but what it left running has not.
                let _ = self.cut_off_between_turns(unpause).await;
            }
            let _ = self.save_alone().await;
        }
        self.retire().await;
        if cut {
            // Not done, although nothing runs any more.
            self.thread.last_turn_outcome = Some(TurnOutcome::Interrupted);
            let _ = self.save_alone().await;
        }
        let job = self.job.take();
        let limit = self.app.engine.timing.last_job;
        let last = async {
            match job {
                Some(mut job) => timeout(limit, job.work_mut()).await.ok(),
                None => None,
            }
        };
        let ((), done) = tokio::join!(wait(self.closing.clone()), last);
        // Without it, the next start marks the snapshot as missing.
        if let Some(done) = done {
            let _ = self.done(done).await;
        }
        self.retry_for_the_last_time().await;
    }

    /// Git finishes a worktree even if nobody waits, so the thread has to know about it.
    async fn await_worktree(&mut self) {
        let Some(job) = self
            .job
            .as_mut()
            .filter(|job| job.kind == JobKind::Worktree)
        else {
            return;
        };
        let limit = self.app.engine.timing.last_job;
        if let Ok(Done::Worktree(Ok(created))) = timeout(limit, job.work_mut()).await {
            self.thread.workspace = created.workspace;
        }
        self.job = None;
    }

    pub(super) async fn delete(&mut self, worktree: bool, reply: oneshot::Sender<Reply<()>>) {
        let cleanup = match self.prepare_delete(worktree).await {
            Ok(cleanup) => cleanup,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let Some(cleanup) = cleanup else {
            self.deferred
                .push_back(Deferred::Delete { worktree, reply });
            return;
        };
        self.deleting = true;
        let app = self.app.clone();
        let terminals = app.terminals.close_for(&app, Some(&self.id), None);
        app.browser.close_for(&app, &self.id);
        let closing = self.closing.clone();
        self.run_job(JobKind::Delete, async move {
            wait(closing).await;
            if cleanup.worktree.is_some() {
                // A program that still writes there would bring the folder back.
                terminals::ended(terminals).await;
            }
            let result = cleanup.run(&app).await;
            Done::Deleted { reply, result }
        });
    }

    /// Stops what runs for this thread. `None` while its last work has yet to end.
    async fn prepare_delete(&mut self, worktree: bool) -> Reply<Option<Cleanup>> {
        if self.deleting {
            return conflict("This thread is already being deleted.");
        }
        if self.job.as_ref().map(|job| job.kind) == Some(JobKind::Worktree) {
            return conflict(
                "The worktree of this thread is being created. Try again in a moment.",
            );
        }
        let project = self.app.store.project(&self.thread.project_id).await;
        let project = project.map_err(internal)?;
        let workspace = &self.thread.workspace;
        let created = project
            .as_ref()
            .is_none_or(|project| !is_missing(workspace, project));
        if worktree && workspace.borrowed {
            return conflict(format!(
                "RustyCrew did not make the worktree {}, so it does not remove it. Delete only the thread.",
                workspace.path
            ));
        }
        let worktree = (worktree && created && workspace.kind == WorkspaceKind::Worktree)
            .then(|| workspace.path.clone());
        let app = &self.app;
        if worktree.is_some()
            && let Some(other) = app.engine.worktree_neighbour(app, &self.thread).await?
        {
            return shared_worktree(&other);
        }
        if self.open.is_some() {
            self.pause_queue();
            self.urgent.clear();
            self.finish_turn(TurnStatus::Interrupted, None).await?;
        }
        self.retire().await;
        Ok(self.job.is_none().then(|| Cleanup {
            project,
            thread: self.thread.clone(),
            worktree,
        }))
    }

    async fn deleted(&mut self, reply: oneshot::Sender<Reply<()>>, result: Reply<()>) {
        let result = match result {
            Ok(()) => self.forget().await,
            Err(error) => Err(error),
        };
        self.ended = result.is_ok();
        self.deleting = false;
        let _ = reply.send(result);
    }

    async fn forget(&self) -> Reply<()> {
        let app = &self.app;
        let _gate = app.hub.gate(&self.id).await;
        app.store.thread_delete(&self.id).await.map_err(internal)?;
        app.auth.mcp_revoke(&self.id);
        app.engine.forget_fork(&self.id);
        crate::secrets::forget(&app.config, &self.id).await;
        app.engine.forget_refusals(&self.id);
        app.engine.remove(&self.id);
        app.hub.shell(ShellChange::ThreadRemoved {
            id: self.id.clone(),
        });
        app.engine.changed.notify_waiters();
        Ok(())
    }
}

pub(super) fn clean_title(title: &str) -> Reply<String> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return invalid("A title cannot be empty.");
    }
    Ok(first_chars(&title, MAX_TITLE_CHARS).to_owned())
}

/// Whether the pull request of a thread needs no more work.
fn is_over(thread: &Thread) -> bool {
    let state = thread.pull_request.as_ref().map(|known| known.state);
    matches!(state, Some(PrState::Merged | PrState::Closed))
}

/// The row that keeps questions and their answers, which are gone with the request.
fn answered(request: &Request, answer: &RequestAnswer) -> Option<ItemBody> {
    let RequestBody::Questions { questions } = &request.body else {
        return None;
    };
    let answers = match answer {
        RequestAnswer::Answers { answers } => answers.clone(),
        _ => Default::default(),
    };
    Some(ItemBody::Answered {
        questions: questions.clone(),
        answers,
    })
}

/// Whether this kind of answer can be given to this kind of request.
fn fits(body: &RequestBody, answer: &RequestAnswer) -> Reply<()> {
    let fits = match (body, answer) {
        (RequestBody::Approval { .. }, RequestAnswer::Allow { .. }) => true,
        (
            RequestBody::Approval { .. }
            | RequestBody::Questions { .. }
            | RequestBody::Secret { .. },
            RequestAnswer::Deny { .. },
        ) => true,
        (RequestBody::Secret { .. }, RequestAnswer::Secret { .. }) => true,
        (RequestBody::Questions { questions }, RequestAnswer::Answers { answers }) => answers
            .keys()
            .all(|id| questions.iter().any(|question| question.id == *id)),
        (
            RequestBody::Plan { .. },
            RequestAnswer::ApprovePlan { .. } | RequestAnswer::RejectPlan { .. },
        ) => true,
        _ => false,
    };
    if fits {
        Ok(())
    } else {
        invalid("This answer does not fit the question.")
    }
}

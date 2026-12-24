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
    session::Live,
    timeline,
    workspace::{self, Created},
    writer,
};
use crate::{
    hub::Gate,
    util::{internal, new_id, now},
};
use rustycrew_agents::{AgentCommand, capabilities};
use rustycrew_proto::*;
use tokio::time::Instant;

/// The turn in progress.
pub(super) struct OpenTurn {
    pub turn: Turn,
    /// What the user said. `None` when the agent started by itself.
    message: Option<QueuedMessage>,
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
}

impl Actor {
    /// Records the message and its turn, then prepares the agent.
    pub(super) async fn begin_turn(&mut self, message: QueuedMessage) -> Reply<()> {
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
            self.thread.title = writer::heuristic_title(&message);
        }
        let turn = self.new_turn();
        let item = self.timeline.new_item(
            Some(&turn.id),
            ItemBody::User {
                text: message.text.clone(),
                attachments: message.attachments.clone(),
                comments: message.comments.clone(),
                steered: false,
            },
        );
        self.thread.status = ThreadStatus::Starting;
        self.thread.settled_at = None;
        self.save_turn(&turn, vec![item]).await?;
        // Only now: a message in two places after a crash is better than in none.
        if self.queue.iter().any(|queued| queued.id == message.id) {
            self.queue.retain(|queued| queued.id != message.id);
            self.save_queue().await?;
        }
        if first {
            self.ask_for_title(&message);
        }
        self.open = Some(OpenTurn {
            turn,
            message: Some(message),
            prompted: false,
            interrupted: false,
            kill_at: None,
            folder: None,
            baseline: false,
            steers: Vec::new(),
        });
        self.prepare().await
    }

    /// The agent works without having been asked, e.g. because a background task ended.
    pub(super) async fn begin_agent_turn(&mut self) -> Reply<()> {
        let mut turn = self.new_turn();
        if let Some(live) = &self.live {
            turn.config = live.config.clone();
        }
        self.thread.status = ThreadStatus::Running;
        self.thread.settled_at = None;
        self.save_turn(&turn, Vec::new()).await?;
        self.open = Some(OpenTurn {
            turn,
            message: None,
            prompted: true,
            interrupted: false,
            kill_at: None,
            folder: None,
            baseline: false,
            steers: Vec::new(),
        });
        self.get_ready();
        Ok(())
    }

    fn new_turn(&mut self) -> Turn {
        self.last_turn += 1;
        let started_at = now();
        self.thread.last_activity_at = started_at;
        Turn {
            id: new_id("turn").into(),
            thread_id: self.id.clone(),
            ordinal: self.last_turn,
            status: TurnStatus::Running,
            error: None,
            config: self.thread.config.clone(),
            started_at,
            ended_at: None,
            usage: None,
            checkpoint: Checkpoint::Pending,
        }
    }

    /// Saves and publishes a turn, rows of it, and the thread.
    async fn save_turn(&self, turn: &Turn, items: Vec<Item>) -> Reply<()> {
        let store = &self.app.store;
        let mut gate = self.app.hub.gate(&self.id).await;
        store.turn_save(turn).await.map_err(internal)?;
        gate.publish(ThreadChange::Turn { turn: turn.clone() });
        if !items.is_empty() {
            store
                .items_save(&self.id, items.clone())
                .await
                .map_err(internal)?;
        }
        for item in items {
            gate.live_clear(&item.id);
            gate.publish(ThreadChange::Item { item });
        }
        self.save_thread(&gate).await
    }

    /// Has the writer find a better title meanwhile.
    fn ask_for_title(&self, message: &QueuedMessage) {
        let (app, id) = (self.app.clone(), self.id.clone());
        let old = self.thread.title.clone();
        let prompt = writer::title_prompt(message);
        tokio::spawn(async move {
            // Not in the project: a title needs none of its files or instructions.
            let answer = app.engine.write_text(&app, &app.config.home, &prompt).await;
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
        if missing {
            let (app, thread) = (self.app.clone(), self.thread.clone());
            self.run_job(JobKind::Worktree, async move {
                Done::Worktree(workspace::create(&app, &thread).await)
            });
        } else {
            self.get_ready();
        }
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
        self.thread.workspace = created.workspace;
        self.save_alone().await?;
        let Some(open) = &self.open else {
            return Ok(());
        };
        if open.interrupted {
            return self.finish_turn(TurnStatus::Interrupted, None).await;
        }
        if created.commands.is_empty() {
            self.get_ready();
            return Ok(());
        }
        let turn = open.turn.id.clone();
        if !self.may_set_up() {
            self.get_ready();
            return self
                .notice(
                    NoticeLevel::Info,
                    "The setup commands of this project were not run: an agent started this thread, and it does not have full access.",
                )
                .await;
        }
        let settings = self.app.store.settings().await.map_err(internal)?;
        let shell = workspace::shell(&settings);
        let folder = self.thread.workspace.path.clone().into();
        let rows = self.rows.clone();
        self.run_job(JobKind::SetUp, async move {
            workspace::set_up(turn, created.commands, shell, folder, rows).await;
            Done::SetUp
        });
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
            Ok(live) => {
                self.live = Some(live);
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
        self.sync_status().await
    }

    pub(super) async fn fail_turn(&mut self, error: impl Into<String>) -> Reply<()> {
        self.finish_turn(TurnStatus::Failed, Some(error.into()))
            .await
    }

    /// Closes the turn and everything it left open. The user sees the thread at rest from
    /// here on; the files are measured after that.
    pub(super) async fn finish_turn(
        &mut self,
        status: TurnStatus,
        error: Option<String>,
    ) -> Reply<()> {
        self.cancel_job();
        let Some(open) = self.open.take() else {
            return Ok(());
        };
        let mut turn = open.turn;
        turn.status = status;
        turn.error = error;
        turn.ended_at = Some(now());
        if !open.baseline {
            turn.checkpoint = Checkpoint::Unavailable;
        }
        let keep_background = self.live.is_some();
        let mut items = self.timeline.close(keep_background);
        if status != TurnStatus::Completed && !open.steers.is_empty() {
            items.extend(self.take_back(open.steers).await?);
        }
        if status == TurnStatus::Failed {
            // What comes next was written for a thread where this turn worked.
            self.pause_queue();
        }
        self.close_requests().await?;
        self.thread.status = match status {
            TurnStatus::Failed => ThreadStatus::Failed,
            _ => ThreadStatus::Idle,
        };
        self.thread.unread = !open.interrupted;
        self.thread.last_activity_at = now();
        self.save_turn(&turn, items).await?;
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
        let mut gate = self.app.hub.gate(&self.id).await;
        self.app.store.turn_save(&turn).await.map_err(internal)?;
        gate.publish(ThreadChange::Turn { turn });
        Ok(())
    }

    /// Puts messages the agent never read back in front of the queue. Their rows become
    /// notes, so that they do not show up twice.
    async fn take_back(&mut self, steers: Vec<Steer>) -> Reply<Vec<Item>> {
        const NOTE: &str = "A message sent here did not reach the agent. It is back in the queue.";
        let (items, messages): (Vec<Item>, Vec<QueuedMessage>) = steers
            .into_iter()
            .map(|Steer { item, message }| {
                let level = NoticeLevel::Info;
                let text = NOTE.to_owned();
                let body = ItemBody::Notice { level, text };
                (Item { body, ..item }, message)
            })
            .unzip();
        self.queue.splice(0..0, messages);
        self.pause_queue();
        self.save_queue().await?;
        Ok(items)
    }

    /// Makes the thread's status follow what happens in the open turn.
    async fn sync_status(&mut self) -> Reply<()> {
        let gate = self.app.hub.gate(&self.id).await;
        self.follow_requests(&gate).await
    }

    /// The same for a caller that publishes a request: clients see both change at once.
    pub(super) async fn follow_requests(&mut self, gate: &Gate) -> Reply<()> {
        let Some(open) = &self.open else {
            return Ok(());
        };
        let asked = |questions: bool| {
            self.requests
                .values()
                .any(|request| matches!(request.body, RequestBody::Questions { .. }) == questions)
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
            return Ok(());
        }
        self.thread.status = status;
        self.save_thread(gate).await
    }
}

/// Whether a new row shows that the agent is at work.
pub(super) fn is_work(body: &ItemBody) -> bool {
    timeline::is_open(body)
        || matches!(
            body,
            ItemBody::Assistant { .. } | ItemBody::Reasoning { .. } | ItemBody::Tool(_)
        )
}

//! Side conversations: questions about a thread, asked next to it. One is a thread of its own
//! that starts from what was said in the other. It never writes there.

use super::{
    Draft, Engine, Reply,
    actor::{Actor, JobKind},
    conflict, invalid, message, transcript, workspace, writer,
};
use crate::{
    Shared,
    util::{internal, new_id, now},
};
use futures_util::future::BoxFuture;
use rustycrew_proto::*;

const TASK: &str = "You are in a side conversation next to the main thread. The main thread may \
still be at work in this same folder. Answer the questions of the user here. Do not continue or \
redo the task of the main thread.";

impl Engine {
    /// Opens a side conversation about the thread, whatever its agent is doing.
    pub async fn side(
        &self,
        app: &Shared,
        id: &ThreadId,
        message: Option<MessageInput>,
    ) -> Reply<Thread> {
        let message = match message {
            Some(message) => Some(message::check(app, message).await?),
            None => None,
        };
        let asked_at = message.as_ref().map(|message| message.created_at);
        let thread = self
            .ask(app, id, move |actor| Box::pin(actor.side(asked_at)))
            .await?;
        let draft = Draft {
            thread,
            message,
            own_folder: false,
        };
        self.begin(app, draft).await
    }

    /// The side conversations of a thread, archived or not.
    async fn sides(&self, app: &Shared, id: &ThreadId) -> Reply<Vec<Thread>> {
        let mut threads = app.store.threads(false).await.map_err(internal)?;
        threads.extend(app.store.threads(true).await.map_err(internal)?);
        threads.retain(|thread| thread.beside() == Some(id));
        Ok(threads)
    }

    /// Fails while the agent of a side conversation works.
    pub(super) async fn refuse_if_side_works(&self, app: &Shared, id: &ThreadId) -> Reply<()> {
        let sides = self.sides(app, id).await?;
        match sides.iter().find(|side| side.is_working()) {
            None => Ok(()),
            Some(side) => conflict(format!(
                "The agent is still working in the side conversation “{}”. Stop it first.",
                side.title
            )),
        }
    }

    /// Side conversations are archived and restored with their thread.
    pub(super) async fn archive_sides(&self, app: &Shared, id: &ThreadId, archived: bool) {
        let patch = rpc::ThreadPatch {
            archived: Some(archived),
            ..rpc::ThreadPatch::default()
        };
        for side in self.sides(app, id).await.unwrap_or_default() {
            if side.archived_at.is_some() != archived {
                let patch = patch.clone();
                let changed = self.ask(app, &side.id, |actor| Box::pin(actor.update(patch)));
                if let Err(error) = changed.await {
                    tracing::warn!(thread = %side.id, "a side conversation did not follow its thread: {}", error.message);
                }
            }
        }
    }

    /// Side conversations go where their thread goes.
    pub(super) async fn move_sides(&self, app: &Shared, thread: &Thread) {
        for side in self.sides(app, &thread.id).await.unwrap_or_default() {
            let (project, place) = (thread.project_id.clone(), thread.workspace.clone());
            let moved = self.ask(app, &side.id, |actor| {
                Box::pin(actor.follow(project, place))
            });
            if let Err(error) = moved.await {
                tracing::warn!(thread = %side.id, "a side conversation did not follow its thread: {}", error.message);
            }
        }
    }

    /// Deletes the side conversations of a thread that is being deleted, which takes no new
    /// ones. Boxed: deleting a thread leads here.
    pub(super) fn delete_sides<'a>(
        &'a self,
        app: &'a Shared,
        id: &'a ThreadId,
    ) -> BoxFuture<'a, Reply<()>> {
        Box::pin(async move {
            for side in self.sides(app, id).await? {
                match self.delete(app, &side.id, false).await {
                    // Deleted meanwhile.
                    Err(error) if error.code == ErrorCode::NotFound => {}
                    other => other?,
                }
            }
            Ok(())
        })
    }
}

impl Actor {
    /// Saves a new side conversation of this thread. Done here, so that deleting this thread
    /// either sees it or comes first.
    async fn side(&mut self, asked_at: Option<Millis>) -> Reply<Thread> {
        self.available()?;
        let source = &self.thread;
        if source.is_side() {
            return invalid("A side conversation cannot have one of its own.");
        }
        let project = self.app.store.project(&source.project_id).await;
        let missing = project
            .map_err(internal)?
            .is_some_and(|project| workspace::is_missing(&source.workspace, &project));
        let job = self.job.as_ref().map(|job| job.kind);
        if missing || matches!(job, Some(JobKind::Worktree | JobKind::SetUp)) {
            return conflict(
                "The worktree of this thread is not ready yet. Start the side conversation once it is.",
            );
        }
        let mut config = source.config.clone().for_another_thread();
        // It answers. What it may do without asking stays as in the thread.
        config.plan = false;
        let side = Thread {
            origin: Some(ThreadOrigin {
                kind: OriginKind::Side,
                thread_id: Some(source.id.clone()),
            }),
            last_user_message_at: asked_at,
            auto_settle: false,
            ..Thread::new(
                new_id("thr").into(),
                source.project_id.clone(),
                writer::UNTITLED,
                config,
                source.workspace.clone(),
                now(),
            )
        };
        let store = &self.app.store;
        store.thread_save(&side).await.map_err(internal)?;
        if self.open.is_none() {
            self.offer_conversation(&side.id).await?;
        }
        Ok(side)
    }

    /// Lets the side conversation branch the native one, if it is used before this thread
    /// moves on. Else it gets a transcript.
    async fn offer_conversation(&self, side: &ThreadId) -> Reply<()> {
        let turns = self.app.store.turns(&self.id).await.map_err(internal)?;
        match turns.last() {
            Some(last) => self.offer_native_fork(side, &last.id).await,
            None => Ok(()),
        }
    }

    /// What the agent of a new session in a side conversation is told with the first prompt.
    /// `branched` when it has the native conversation of the main thread.
    pub(super) async fn beside_what(&self, turn: &TurnId, branched: bool) -> Reply<Option<String>> {
        let Some(main) = self.thread.beside() else {
            return Ok(None);
        };
        let (own, fresh) = transcript::own(&self.app, &self.id, turn).await?;
        if fresh {
            // The user asked for a session that knows nothing of what came before.
            return Ok(own);
        }
        let told = if branched {
            None
        } else {
            transcript::of_main(&self.app, main).await?
        };
        let task = format!(
            "<side_conversation>\n{TASK} Its id is {main}: if you have the tool thread_read, it \
             shows the current state of the main thread.\n</side_conversation>"
        );
        let parts: Vec<String> = [Some(task), told, own].into_iter().flatten().collect();
        Ok(Some(parts.join("\n\n")))
    }
}

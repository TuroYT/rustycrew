//! A copy of a thread up to one of its turns.

use super::{Reply, actor::Actor, conflict, invalid, not_found, recovery, session::ForkPoint};
use crate::{
    Shared,
    util::{first_chars, internal, new_id, now},
};
use rustycrew_proto::*;

const SUFFIX: &str = " (fork)";

impl Actor {
    /// Copies the conversation up to and including `turn`. Both threads then work in the
    /// same folder. The files stay as they are.
    pub(super) async fn fork(&mut self, turn: &TurnId) -> Reply<Thread> {
        self.refuse_if_deleting()?;
        if self.thread.is_side() {
            return invalid("A side conversation cannot be forked. Fork its main thread instead.");
        }
        let store = &self.app.store;
        let turns = store.turns(&self.id).await.map_err(internal)?;
        let Some(last) = turns.iter().find(|known| known.id == *turn) else {
            return not_found("This message is no longer part of the conversation.");
        };
        if last.status == TurnStatus::Running {
            return conflict(
                "The agent is still working on this message. Fork the thread when it is done.",
            );
        }
        let is_newest = turns.last().is_some_and(|newest| newest.id == *turn);
        let fork = self.copy_of_thread(is_newest);
        // Rows still streaming in this thread have newer text here than in the store.
        self.flush().await?;
        if let Err(error) = copy(&self.app, &self.id, &fork, last.ordinal).await {
            let _ = self.app.store.thread_delete(&fork.id).await;
            return Err(error);
        }
        if is_newest {
            self.offer_native_fork(&fork.id, turn).await?;
        }
        self.app.hub.shell(ShellChange::Thread {
            thread: fork.clone(),
        });
        Ok(fork)
    }

    fn copy_of_thread(&self, whole: bool) -> Thread {
        let source = &self.thread;
        let room = super::writer::MAX_TITLE_CHARS - SUFFIX.len();
        let title = source.title.trim_end_matches(SUFFIX);
        let origin = ThreadOrigin {
            kind: OriginKind::Fork,
            thread_id: Some(source.id.clone()),
        };
        Thread {
            origin: Some(origin),
            pull_request: source.pull_request.clone(),
            context: source.context.filter(|_| whole),
            ..Thread::new(
                new_id("thr").into(),
                source.project_id.clone(),
                format!("{}{SUFFIX}", first_chars(title, room)),
                source.config.clone().for_another_thread(),
                source.workspace.clone(),
                now(),
            )
        }
    }

    /// Lets the copy branch the native conversation, if it is used before this thread
    /// moves on.
    pub(super) async fn offer_native_fork(&self, fork: &ThreadId, turn: &TurnId) -> Reply<()> {
        let native = self.app.store.session(&self.id).await.map_err(internal)?;
        if let Some(native) = native {
            let point = ForkPoint {
                thread: self.id.clone(),
                turn: turn.clone(),
                native,
            };
            super::lock(&self.app.engine.forks).insert(fork.clone(), point);
        }
        Ok(())
    }
}

async fn copy(app: &Shared, from: &ThreadId, fork: &Thread, last: u32) -> Reply<()> {
    let store = &app.store;
    store.thread_save(fork).await.map_err(internal)?;
    let copied = store.copy_history(from, &fork.id, last).await;
    copied.map_err(internal)?;
    for mut turn in store.turns(&fork.id).await.map_err(internal)? {
        // The snapshots belong to the original, and go when it is deleted.
        turn.checkpoint = Checkpoint::Unavailable;
        store.turn_save(&turn).await.map_err(internal)?;
    }
    close_rows(app, &fork.id).await?;
    super::crew::stop_left(app, &fork.id).await
}

/// Background work goes on in the original only.
async fn close_rows(app: &Shared, fork: &ThreadId) -> Reply<()> {
    let rows = recovery::closed_rows(app, fork).await?;
    if rows.is_empty() {
        return Ok(());
    }
    app.store.items_save(fork, rows).await.map_err(internal)
}

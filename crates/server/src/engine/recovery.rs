//! Puts a thread at rest after the task that ran it was lost. `Store::recover` does the
//! same for all threads when the server starts.

use super::{Reply, actor::Actor};
use crate::{
    App,
    util::{internal, now},
};
use rustycrew_proto::*;

/// The rows of a thread that nobody will finish, closed but not saved.
pub(super) async fn closed_rows(app: &App, thread: &ThreadId) -> Reply<Vec<Item>> {
    let (mut items, _) = app
        .store
        .items_before(thread, None, u32::MAX)
        .await
        .map_err(internal)?;
    items.retain(|item| item.body.is_open());
    let now = now();
    items.iter_mut().for_each(|item| item.close(now));
    Ok(items)
}

fn is_unfinished(turn: &Turn) -> bool {
    turn.status == TurnStatus::Running || turn.checkpoint == Checkpoint::Pending
}

impl Actor {
    /// Messages sent into a lost turn that no agent read wait in front again.
    async fn requeue_unread(&mut self, turns: &[Turn]) -> Reply<()> {
        let store = &self.app.store;
        let all = store.items_before(&self.id, None, u32::MAX).await;
        let (mut items, _) = all.map_err(internal)?;
        items.retain(|item| {
            turns
                .iter()
                .any(|turn| Some(&turn.id) == item.turn_id.as_ref())
        });
        let taken = items
            .into_iter()
            .filter_map(|mut item| Some((item.take_back()?, item)));
        let (messages, rows): (Vec<_>, Vec<_>) = taken.unzip();
        if messages.is_empty() {
            return Ok(());
        }
        self.queue.splice(0..0, messages);
        self.save_queue().await?;
        self.save_rows(rows).await
    }

    /// Does nothing after a normal end: an actor only leaves a thread at rest.
    pub(super) async fn clean_up(&mut self, turns: Vec<Turn>) -> Reply<()> {
        let unfinished: Vec<Turn> = turns.into_iter().filter(is_unfinished).collect();
        if unfinished.is_empty() && !self.thread.status.is_busy() {
            return Ok(());
        }
        tracing::error!(thread = %self.id, "the task of this thread was lost");
        let rows = closed_rows(&self.app, &self.id).await?;
        self.save_rows(rows).await?;
        self.crew.clear();
        super::crew::stop_left(&self.app, &self.id).await?;
        self.requeue_unread(&unfinished).await?;
        self.thread.subagent_count = 0;
        self.thread.reason = None;
        self.thread.auto_resume = None;
        for request in self.app.store.requests(&self.id).await.map_err(internal)? {
            self.drop_request(request.id).await?;
        }
        if self.thread.status.is_busy() {
            self.thread.status = ThreadStatus::Idle;
        }
        self.pause_queue();
        for mut turn in unfinished {
            if turn.status == TurnStatus::Running {
                turn.status = TurnStatus::Interrupted;
                self.thread.last_turn_ended_at = Some(now());
                self.thread.last_turn_outcome = Some(TurnOutcome::Interrupted);
            }
            turn.ended_at.get_or_insert_with(now);
            turn.checkpoint = Checkpoint::Unavailable;
            self.measured(turn).await?;
        }
        self.save_alone().await
    }
}

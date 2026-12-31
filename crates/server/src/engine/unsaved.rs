//! Changes that are true whether or not the store takes them, like the end of a turn.
//!
//! Clients are told at once. What could not be written, e.g. because the disk is full, is
//! kept here and tried again. If the server is lost first, `Store::recover` closes the turn.

use super::{Reply, actor::Actor};
use crate::{hub::Gate, util::internal};
use rustycrew_proto::*;
use std::time::Duration;
use tokio::time::Instant;

const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// Tries when the server stops, and the time between them.
const LAST_TRIES: u32 = 3;
const LAST_WAIT: Duration = Duration::from_millis(200);

#[derive(Clone, Default)]
pub(super) struct Changes {
    pub turns: Vec<Turn>,
    pub items: Vec<Item>,
    /// Requests that are closed.
    pub requests: Vec<RequestId>,
    /// The queue, as the actor has it.
    pub queue: bool,
    /// The agent is gone, and with it whoever worked for it.
    pub crew: bool,
    /// The thread, as the actor has it.
    pub thread: bool,
}

impl Changes {
    pub fn thread() -> Self {
        Self {
            thread: true,
            ..Self::default()
        }
    }

    fn is_empty(&self) -> bool {
        let Self {
            turns,
            items,
            requests,
            queue,
            crew,
            thread,
        } = self;
        let rows = turns.is_empty() && items.is_empty() && requests.is_empty();
        rows && !(*queue || *crew || *thread)
    }

    /// Newer versions replace older ones.
    fn add(&mut self, new: Self) {
        self.turns
            .retain(|old| new.turns.iter().all(|turn| turn.id != old.id));
        self.turns.extend(new.turns);
        self.items
            .retain(|old| new.items.iter().all(|item| item.id != old.id));
        self.items.extend(new.items);
        self.requests.extend(new.requests);
        self.queue |= new.queue;
        self.crew |= new.crew;
        self.thread |= new.thread;
    }
}

#[derive(Default)]
pub(super) struct Unsaved {
    changes: Changes,
    /// When to try again. `None` when everything is written.
    pub retry_at: Option<Instant>,
    wait: Duration,
}

impl Unsaved {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// A newer version of this row was written.
    pub fn forget_item(&mut self, id: &ItemId) {
        self.changes.items.retain(|item| item.id != *id);
    }
}

impl Actor {
    /// Tells these changes to every client and writes them down, now or later.
    pub(super) async fn keep(&mut self, changes: Changes) {
        let mut gate = self.app.hub.gate(&self.id).await;
        self.keep_with(&mut gate, changes).await;
    }

    /// The same for a caller that holds the gate of the thread.
    pub(super) async fn keep_with(&mut self, gate: &mut Gate, changes: Changes) {
        for item in &changes.items {
            self.crew_saw(item);
        }
        self.unsaved.changes.add(changes.clone());
        self.write().await;
        self.tell(gate, changes);
    }

    /// Tries again to write what is missing in the store. Fails when something still is.
    pub(super) async fn retry(&mut self) -> Reply<()> {
        if self.unsaved.is_empty() {
            return Ok(());
        }
        let mut gate = self.app.hub.gate(&self.id).await;
        let written = self.write().await;
        // Whoever loaded the thread meanwhile saw what was stored.
        self.tell(&mut gate, written);
        if self.unsaved.is_empty() {
            return Ok(());
        }
        Err(internal(format!(
            "changes of the thread {} are not saved yet",
            self.id
        )))
    }

    /// The server is about to stop.
    pub(super) async fn retry_for_the_last_time(&mut self) {
        for _ in 0..LAST_TRIES {
            if self.retry().await.is_ok() {
                return;
            }
            tokio::time::sleep(LAST_WAIT).await;
        }
    }

    /// Writes as much as the store takes, each part by itself. Returns what was written.
    async fn write(&mut self) -> Changes {
        let mut left = std::mem::take(&mut self.unsaved.changes);
        let mut written = Changes::default();
        let (store, id) = (&self.app.store, &self.id);
        if left.queue {
            let saved = store.queue_set(id, self.queue.clone()).await;
            written.queue = saved.map_err(internal).is_ok();
            left.queue = !written.queue;
        }
        for request in std::mem::take(&mut left.requests) {
            match store.request_delete(&request).await.map_err(internal) {
                Ok(()) => written.requests.push(request),
                Err(_) => left.requests.push(request),
            }
        }
        for turn in std::mem::take(&mut left.turns) {
            match store.turn_save(&turn).await.map_err(internal) {
                Ok(()) => written.turns.push(turn),
                Err(_) => left.turns.push(turn),
            }
        }
        // Rows may say that a message went back to the queue: it has to be there first.
        if !left.items.is_empty() && !left.queue {
            let saved = store.items_save(id, left.items.clone()).await;
            if saved.map_err(internal).is_ok() {
                written.items = std::mem::take(&mut left.items);
            }
        }
        if left.crew {
            // A new agent brings its own.
            let over =
                self.live.is_some() || super::crew::stop_left(&self.app, &self.id).await.is_ok();
            left.crew = !over;
        }
        if left.thread {
            written.thread = store
                .thread_save(&self.thread)
                .await
                .map_err(internal)
                .is_ok();
            left.thread = !written.thread;
        }
        let unsaved = &mut self.unsaved;
        if left.is_empty() {
            (unsaved.retry_at, unsaved.wait) = (None, Duration::ZERO);
        } else {
            unsaved.wait = (unsaved.wait * 2).clamp(FIRST_WAIT, LONGEST_WAIT);
            unsaved.retry_at = Some(Instant::now() + unsaved.wait);
        }
        unsaved.changes = left;
        written
    }

    /// Together, or a client shows for a moment that work goes on before what was asked.
    pub(super) fn tell(&self, gate: &mut Gate, changes: Changes) {
        for id in changes.requests {
            gate.publish(ThreadChange::RequestClosed { id });
        }
        if changes.queue {
            gate.publish(ThreadChange::Queue {
                queue: self.queue.clone(),
            });
        }
        for turn in changes.turns {
            gate.publish(ThreadChange::Turn { turn });
        }
        for item in changes.items {
            gate.live_clear(&item.id);
            gate.publish(ThreadChange::Item { item });
        }
        if changes.thread {
            self.app.hub.shell(ShellChange::Thread {
                thread: self.thread.clone(),
            });
            self.app.engine.changed.notify_waiters();
        }
    }
}

//! Changes that are true whether or not the store takes them, like the end of a turn.
//!
//! Clients are told at once. What could not be written, e.g. because the disk is full, is
//! kept here and tried again. If the server is lost first, `Store::recover` closes the turn.

use super::{Reply, actor::Actor};
use crate::{hub::Gate, util::internal};
use rustycrew_proto::*;
use rustycrew_store::Together;
use std::{mem::take, time::Duration};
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
    /// Subagents and workflows that changed.
    pub crew: Crew,
    /// Where the agent writes down what they do.
    pub files: Vec<(CrewId, String)>,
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
            // Nothing without its member.
            files: _,
            thread,
        } = self;
        let rows = turns.is_empty() && items.is_empty() && requests.is_empty();
        rows && crew.is_empty() && !(*queue || *thread)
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
        let mut crew = take(&mut self.crew);
        crew.runs
            .retain(|old| new.crew.runs.iter().all(|run| run.row != old.row));
        crew.members
            .retain(|old| new.crew.members.iter().all(|member| member.id != old.id));
        crew.runs.extend(new.crew.runs);
        crew.members.extend(new.crew.members);
        self.crew = Crew::new(crew.runs, crew.members);
        self.files.extend(new.files);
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

    /// Whether something is missing that the next turn or the queue builds on. Subagents are
    /// only shown: they are written when it works, and nothing waits for them.
    pub fn is_blocking(&self) -> bool {
        let Changes {
            turns,
            items,
            requests,
            queue,
            crew: _,
            files: _,
            thread,
        } = &self.changes;
        let rows = turns.is_empty() && items.is_empty() && requests.is_empty();
        !rows || *queue || *thread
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

    /// Tries again to write what the next step builds on. Fails when some of it is still missing.
    pub(super) async fn retry(&mut self) -> Reply<()> {
        if !self.unsaved.is_blocking() {
            return Ok(());
        }
        let everything = self.retry_everything().await;
        if self.unsaved.is_blocking() {
            return everything;
        }
        Ok(())
    }

    /// The same with the subagents, for a caller that is about to replace rows they belong to.
    pub(super) async fn retry_everything(&mut self) -> Reply<()> {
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
            if self.retry_everything().await.is_ok() {
                return;
            }
            tokio::time::sleep(LAST_WAIT).await;
        }
    }

    /// Writes what is missing. Returns what was written.
    async fn write(&mut self) -> Changes {
        let mut left = std::mem::take(&mut self.unsaved.changes);
        let mut written = Changes::default();
        let (store, id) = (&self.app.store, &self.id);
        // All or nothing: a message must not leave the queue without its turn, nor the reverse.
        let together = Together {
            turns: left.turns.clone(),
            items: left.items.clone(),
            requests: left.requests.clone(),
            queue: left.queue.then(|| self.queue.clone()),
            thread: left.thread.then(|| self.thread.clone()),
        };
        let saved = store.save_together(id, &together).await;
        if saved.map_err(internal).is_ok() {
            let (crew, files) = (take(&mut left.crew), take(&mut left.files));
            written = std::mem::replace(
                &mut left,
                Changes {
                    crew,
                    files,
                    ..Changes::default()
                },
            );
            // By itself: it must not hold up the end of a turn. Only now, as it needs its rows.
            if !left.crew.is_empty() {
                let saved = store.crew_save(id, &left.crew, &left.files).await;
                if saved.map_err(internal).is_ok() {
                    written.crew = take(&mut left.crew);
                    left.files.clear();
                }
            }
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
        if !changes.crew.is_empty() {
            gate.publish(ThreadChange::Crew { crew: changes.crew });
        }
        if changes.thread {
            self.app.hub.shell(ShellChange::Thread {
                thread: self.thread.clone(),
            });
            self.app.engine.changed.notify_waiters();
        }
    }
}

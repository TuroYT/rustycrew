//! Which conversations are open, and their subscriptions.

use super::put;
use super::shell::Shell;
use super::thread::{Applied, Phase, ThreadState};
use crate::net::Net;
use leptos::prelude::*;
use rustycrew_proto::rpc::{ItemsBefore, ThreadSubscribe, ThreadUnsubscribe};
use rustycrew_proto::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Conversations kept up to date after their view closed, so going back is instant.
const KEEP_CLOSED: usize = 4;
const PAGE: u32 = 200;

struct Entry {
    state: ThreadState,
    views: usize,
}

/// Least recently opened first.
type Entries = Vec<Entry>;

/// Where the reader left a conversation.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    End,
    /// The top of this part of the conversation was that far under the top of the view.
    At {
        part: String,
        offset: f64,
    },
}

/// What the reader opened, closed and scrolled in a thread. It lasts as long as the page,
/// for every thread, even those no longer kept up to date.
#[derive(Clone, Default)]
pub struct Memory {
    /// Turns folded or unfolded by hand: these change which rows there are.
    pub turns: ArcRwSignal<HashMap<String, bool>>,
    /// Everything else that opens, by key. `None` until the reader decides.
    folds: Arc<Mutex<HashMap<String, ArcRwSignal<Option<bool>>>>>,
    place: Arc<Mutex<Option<Place>>>,
    /// Scroll positions of the boxes inside the conversation, by key.
    scrolls: Arc<Mutex<HashMap<String, i32>>>,
    /// When the agent was last asked to stop.
    pub stopped_at: ArcRwSignal<Option<Millis>>,
}

/// Shows the text that came, a little in each frame until none is left. Those who asked for
/// less movement get it as it comes.
fn show_text(state: ThreadState) {
    request_animation_frame(move || {
        if state.flush(crate::ui::motion::moves()) {
            show_text(state);
        }
    });
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Memory {
    pub fn fold(&self, key: String) -> ArcRwSignal<Option<bool>> {
        lock(&self.folds).entry(key).or_default().clone()
    }

    /// `None` the first time a thread is opened.
    pub fn place(&self) -> Option<Place> {
        lock(&self.place).clone()
    }

    pub fn set_place(&self, place: Place) {
        *lock(&self.place) = Some(place);
    }

    pub fn scroll(&self, key: &str) -> Option<i32> {
        lock(&self.scrolls).get(key).copied()
    }

    /// `None` for a box left at its end.
    pub fn set_scroll(&self, key: &str, top: Option<i32>) {
        let mut scrolls = lock(&self.scrolls);
        match top {
            Some(top) => {
                scrolls.insert(key.to_owned(), top);
            }
            None => {
                scrolls.remove(key);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct OpenThreads {
    net: Net,
    shell: Shell,
    entries: StoredValue<Rc<RefCell<Entries>>, LocalStorage>,
    memories: StoredValue<HashMap<ThreadId, Memory>>,
}

/// Removes and returns the closed entries beyond the `keep` most recent ones.
fn evict(entries: &mut Entries, keep: usize) -> Vec<ThreadId> {
    let closed = entries.iter().filter(|entry| entry.views == 0).count();
    let mut excess = closed.saturating_sub(keep);
    let mut evicted = Vec::new();
    entries.retain(|entry| {
        let drop = excess > 0 && entry.views == 0;
        if drop {
            excess -= 1;
            evicted.push(entry.state.id.clone());
        }
        !drop
    });
    evicted
}

impl OpenThreads {
    pub fn new(net: Net, shell: Shell) -> Self {
        Self {
            net,
            shell,
            entries: StoredValue::new_local(Rc::default()),
            memories: StoredValue::default(),
        }
    }

    /// What the reader did in a thread since the page was loaded.
    pub fn memory(&self, id: &ThreadId) -> Memory {
        self.memories
            .try_update_value(|memories| memories.entry(id.clone()).or_default().clone())
            .unwrap_or_default()
    }

    fn entries(&self) -> Rc<RefCell<Entries>> {
        self.entries.get_value()
    }

    fn find(&self, id: &ThreadId) -> Option<ThreadState> {
        self.entries()
            .borrow()
            .iter()
            .find(|entry| entry.state.id == *id)
            .map(|entry| entry.state.clone())
    }

    /// Opens a conversation for the calling component, until it is unmounted.
    pub fn open(&self, id: &ThreadId) -> ThreadState {
        let (state, is_new) = {
            let entries = self.entries();
            let mut entries = entries.borrow_mut();
            let known = entries.iter().position(|entry| entry.state.id == *id);
            let mut entry = known.map_or_else(
                || Entry {
                    state: ThreadState::new(id.clone()),
                    views: 0,
                },
                |at| entries.remove(at),
            );
            entry.views += 1;
            let state = entry.state.clone();
            entries.push(entry);
            (state, known.is_none())
        };
        let failed = matches!(state.phase.get_untracked(), Phase::Failed(_));
        if (is_new || failed) && state.start_sync() {
            self.subscribe(&state);
        }
        let this = *self;
        let closing = id.clone();
        on_cleanup(move || this.close(&closing));
        state
    }

    fn close(&self, id: &ThreadId) {
        let evicted = {
            // The whole app may be going away, and its storage with it.
            let Some(entries) = self.entries.try_get_value() else {
                return;
            };
            let mut entries = entries.borrow_mut();
            if let Some(entry) = entries.iter_mut().find(|entry| entry.state.id == *id) {
                entry.views = entry.views.saturating_sub(1);
            }
            evict(&mut entries, KEEP_CLOSED)
        };
        for id in evicted {
            if self.net.is_live() {
                self.net.call_then(ThreadUnsubscribe { id }, |_| {});
            }
        }
    }

    /// Fetches a snapshot again, e.g. from a "Try again" button.
    pub fn retry(&self, state: &ThreadState) {
        if state.start_sync() {
            self.subscribe(state);
        }
    }

    fn subscribe(&self, state: &ThreadState) {
        if !self.net.is_live() {
            // `resume` does it later.
            return state.cancel_sync();
        }
        let (net, shell) = (self.net, self.shell);
        let state = state.clone();
        let call = ThreadSubscribe {
            id: state.id.clone(),
        };
        self.net.call_then(call, move |reply| match reply {
            Ok(view) => {
                shell.put_thread(view.thread.clone());
                state.snapshot(view);
            }
            Err(_) if !net.is_live() => state.cancel_sync(),
            Err(error) => state.fail_sync(error),
        });
    }

    /// Subscribes to everything again after a reconnection or a lag.
    pub fn resume(&self) {
        let states: Vec<ThreadState> = self
            .entries()
            .borrow()
            .iter()
            .map(|entry| entry.state.clone())
            .collect();
        for state in states {
            // Even with a snapshot on its way: it may predate changes that were missed.
            state.start_sync();
            self.subscribe(&state);
        }
    }

    pub fn change(&self, id: &ThreadId, seq: u64, change: ThreadChange) {
        let Some(state) = self.find(id) else {
            return;
        };
        match state.apply(seq, change) {
            Applied::Done | Applied::Ignored => {}
            // Not called while the page is hidden; the text waits.
            Applied::Flush => show_text(state),
            Applied::Resync => self.retry(&state),
        }
    }

    /// Fetches the page before the oldest row, unless one is on its way.
    pub fn load_older(&self, state: &ThreadState) {
        let oldest = state
            .rows
            .with_untracked(|rows| rows.first().map(|r| r.ordinal));
        let Some(ordinal) = oldest
            .filter(|_| state.has_older.get_untracked() && !state.loading_older.get_untracked())
        else {
            return;
        };
        state.loading_older.set(true);
        let state = state.clone();
        let call = ItemsBefore {
            thread_id: state.id.clone(),
            ordinal,
            limit: PAGE,
        };
        self.net.call_then(call, move |reply| {
            match reply {
                Ok(page) => {
                    put(&state.older_problem, None);
                    state.prepend(page);
                }
                Err(error) => put(&state.older_problem, Some(error.message)),
            }
            state.loading_older.set(false);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_memory_is_shared_by_its_clones() {
        let memory = Memory::default();
        let same = memory.clone();
        assert_eq!(same.place(), None);
        let place = Place::At {
            part: "é".into(),
            offset: -3.5,
        };
        memory.set_place(place.clone());
        assert_eq!(same.place(), Some(place));
        memory.fold("a".into()).set(Some(true));
        assert_eq!(same.fold("a".into()).get_untracked(), Some(true));
        assert_eq!(same.fold("b".into()).get_untracked(), None);
        memory.set_scroll("box", Some(12));
        assert_eq!(same.scroll("box"), Some(12));
        memory.set_scroll("box", None);
        assert_eq!(same.scroll("box"), None);
    }

    fn entries(list: &[(&str, usize)]) -> Entries {
        list.iter()
            .map(|(id, views)| Entry {
                state: ThreadState::new((*id).into()),
                views: *views,
            })
            .collect()
    }

    #[test]
    fn only_the_oldest_closed_threads_are_evicted() {
        let mut list = entries(&[("a", 0), ("open", 1), ("b", 0), ("c", 0)]);
        assert_eq!(evict(&mut list, 2), ["a".into()]);
        assert_eq!(evict(&mut list, 2), []);
        assert_eq!(evict(&mut list, 0), ["b".into(), "c".into()]);
        assert_eq!(list.len(), 1);
        assert_eq!(evict(&mut Vec::new(), 0), []);
    }
}

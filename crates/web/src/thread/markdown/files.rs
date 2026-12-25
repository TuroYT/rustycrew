//! Which files named in messages exist: the others are not links. The server is asked for
//! many at a time, and again when files of the workspace changed.

use crate::app::App;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::ThreadId;
use rustycrew_proto::rpc::{FilesResolve, RESOLVE_LIMIT};
use std::cell::RefCell;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// The path to open. Until the server answers, the one that was written.
    At(String),
    Missing,
}

/// The paths named in one thread.
#[derive(Default)]
struct Named {
    thread: Option<ThreadId>,
    known: BTreeMap<String, ArcRwSignal<Found>>,
    /// Not asked for yet.
    waiting: Vec<String>,
}

thread_local! {
    /// Of the last thread that named one: only the thread on screen shows links.
    static NAMED: RefCell<Named> = RefCell::default();
}

/// Where a file named in a message is.
pub fn find(app: App, thread: &ThreadId, path: &str) -> ArcRwSignal<Found> {
    let (found, asks) = NAMED.with_borrow_mut(|named| named.find(thread, path));
    if asks {
        // Once the whole message is drawn.
        let thread = thread.clone();
        set_timeout(move || ask(app, &thread), std::time::Duration::ZERO);
    }
    found
}

/// Looks again for every file, after some may have come or gone.
pub fn look_again(app: App, thread: &ThreadId) {
    let asks = NAMED.with_borrow_mut(|named| named.look_again(thread));
    if asks {
        ask(app, thread);
    }
}

impl Named {
    /// The second value says that somebody has to ask for what waits.
    fn find(&mut self, thread: &ThreadId, path: &str) -> (ArcRwSignal<Found>, bool) {
        if self.thread.as_ref() != Some(thread) {
            *self = Self {
                thread: Some(thread.clone()),
                ..Self::default()
            };
        }
        if let Some(found) = self.known.get(path) {
            return (found.clone(), false);
        }
        let found = ArcRwSignal::new(Found::At(path.to_owned()));
        self.known.insert(path.to_owned(), found.clone());
        self.waiting.push(path.to_owned());
        (found, self.waiting.len() == 1)
    }

    fn look_again(&mut self, thread: &ThreadId) -> bool {
        if self.thread.as_ref() != Some(thread) || self.known.is_empty() {
            return false;
        }
        self.waiting = self.known.keys().cloned().collect();
        true
    }

    fn take_waiting(&mut self, thread: &ThreadId) -> Vec<String> {
        if self.thread.as_ref() == Some(thread) {
            std::mem::take(&mut self.waiting)
        } else {
            Vec::new()
        }
    }

    /// The signals to change, for the caller to do once nothing is borrowed.
    fn answers(
        &self,
        thread: &ThreadId,
        paths: Vec<String>,
        found: Vec<Option<String>>,
    ) -> Vec<(ArcRwSignal<Found>, Found)> {
        if self.thread.as_ref() != Some(thread) {
            return Vec::new();
        }
        let answer = |(path, found): (String, Option<String>)| {
            let signal = self.known.get(&path)?.clone();
            Some((signal, found.map_or(Found::Missing, Found::At)))
        };
        paths.into_iter().zip(found).filter_map(answer).collect()
    }
}

fn ask(app: App, thread: &ThreadId) {
    let waiting = NAMED.with_borrow_mut(|named| named.take_waiting(thread));
    for paths in waiting.chunks(RESOLVE_LIMIT) {
        let (thread, paths) = (thread.clone(), paths.to_vec());
        let reply = app.net.call(FilesResolve {
            thread_id: thread.clone(),
            paths: paths.clone(),
        });
        spawn_local(async move {
            // Without an answer they stay links, which say what is wrong when followed.
            let Ok(found) = reply.await else { return };
            let answers = NAMED.with_borrow(|named| named.answers(&thread, paths, found));
            for (signal, found) in answers {
                crate::state::put(&signal, found);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_asked_for_once_and_its_answer_reaches_every_link() {
        let (thread, other) = (ThreadId::new("a"), ThreadId::new("b"));
        let mut named = Named::default();
        assert!(!named.look_again(&thread), "nothing to look for");
        let (first, asks) = named.find(&thread, "é.rs");
        assert!(asks);
        assert_eq!(first.get_untracked(), Found::At("é.rs".into()));
        assert!(!named.find(&thread, "b.rs").1, "one question for both");
        assert!(!named.find(&thread, "é.rs").1);
        let waiting = named.take_waiting(&thread);
        assert_eq!(waiting, ["é.rs", "b.rs"]);
        assert!(named.take_waiting(&thread).is_empty());

        let found = vec![None, Some("src/b.rs".into())];
        for (signal, found) in named.answers(&thread, waiting, found) {
            signal.set(found);
        }
        assert_eq!(first.get_untracked(), Found::Missing);
        let second = named.find(&thread, "b.rs").0;
        assert_eq!(second.get_untracked(), Found::At("src/b.rs".into()));

        // The answer still shows while it is asked for again.
        assert!(named.look_again(&thread));
        assert_eq!(first.get_untracked(), Found::Missing);
        assert_eq!(named.take_waiting(&thread).len(), 2);

        assert!(named.find(&other, "é.rs").1, "another workspace");
        assert!(!named.look_again(&thread));
        assert!(
            named
                .answers(&thread, vec!["é.rs".into()], vec![None])
                .is_empty()
        );
    }
}

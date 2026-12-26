//! What the panel shares with the conversation: comments waiting to be sent, and which
//! file, change or member of the crew to show.
//!
//! The composer shows [`Review::comments`] as chips, puts them in
//! `MessageInput::comments`, and calls [`Review::sent`] once the message was accepted.

use crate::crew::Place;
use leptos::prelude::*;
use rustycrew_proto::{DiffScope, Millis, ReviewComment, ThreadId};
use std::collections::BTreeMap;

/// A file to show in the Files tab. Set by `panel::open`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTarget {
    pub thread_id: ThreadId,
    /// Relative to the thread's workspace.
    pub path: String,
    /// 1-based.
    pub line: Option<u32>,
}

/// A set of changes to show in the Diff tab. Set by `panel::open`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffTarget {
    pub thread_id: ThreadId,
    pub scope: DiffScope,
    /// Scrolls to this file.
    pub path: Option<String>,
}

type Drafts = BTreeMap<ThreadId, Vec<ReviewComment>>;

#[derive(Clone, Copy)]
pub struct Review {
    drafts: RwSignal<Drafts>,
    /// Taken by the Files tab, which sets it back to `None`.
    pub file: RwSignal<Option<FileTarget>>,
    /// Taken by the Changes tab, which sets it back to `None`.
    pub diff: RwSignal<Option<DiffTarget>>,
    /// Who the crew panel shows, in each thread where somebody was chosen.
    crew: RwSignal<BTreeMap<ThreadId, Place>>,
    /// When the crew of a thread was last on screen.
    crew_seen: StoredValue<BTreeMap<ThreadId, Millis>>,
}

fn drop_sent(waiting: &mut Vec<ReviewComment>, sent: &[ReviewComment]) {
    for comment in sent {
        if let Some(at) = waiting.iter().position(|known| known == comment) {
            waiting.remove(at);
        }
    }
}

impl Review {
    pub fn new() -> Self {
        Self {
            drafts: RwSignal::new(Drafts::new()),
            file: RwSignal::new(None),
            diff: RwSignal::new(None),
            crew: RwSignal::default(),
            crew_seen: StoredValue::default(),
        }
    }

    /// Tracked.
    pub fn crew_place(&self, id: &ThreadId) -> Place {
        self.crew
            .with(|places| places.get(id).cloned().unwrap_or_default())
    }

    pub fn go_to_crew(&self, id: &ThreadId, place: Place) {
        self.crew
            .update(|places| drop(places.insert(id.clone(), place)));
    }

    pub fn crew_seen(&self, id: &ThreadId) -> Option<Millis> {
        self.crew_seen.with_value(|seen| seen.get(id).copied())
    }

    pub fn set_crew_seen(&self, id: &ThreadId, at: Millis) {
        self.crew_seen
            .try_update_value(|seen| seen.insert(id.clone(), at));
    }

    /// Comments not sent yet, oldest first. Tracked.
    pub fn comments(&self, id: &ThreadId) -> Vec<ReviewComment> {
        self.drafts
            .with(|drafts| drafts.get(id).cloned().unwrap_or_default())
    }

    pub fn add(&self, id: &ThreadId, comment: ReviewComment) {
        self.drafts
            .update(|drafts| drafts.entry(id.clone()).or_default().push(comment));
    }

    pub fn remove(&self, id: &ThreadId, index: usize) {
        self.drafts.update(|drafts| {
            if let Some(list) = drafts.get_mut(id).filter(|list| index < list.len()) {
                list.remove(index);
            }
        });
    }

    /// Forgets the comments of an accepted message. Those written meanwhile stay.
    pub fn sent(&self, id: &ThreadId, sent: &[ReviewComment]) {
        self.drafts.update(|drafts| {
            if let Some(list) = drafts.get_mut(id) {
                drop_sent(list, sent);
            }
        });
    }
}

impl Default for Review {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_sent_is_forgotten() {
        let comment = |text: &str| ReviewComment {
            path: "a.rs".into(),
            start_line: 1,
            end_line: 1,
            excerpt: String::new(),
            text: text.into(),
        };
        let mut waiting = vec![comment("same"), comment("same"), comment("later")];
        drop_sent(&mut waiting, &[comment("same"), comment("gone")]);
        assert_eq!(waiting, [comment("same"), comment("later")]);
        drop_sent(&mut waiting, &[]);
        assert_eq!(waiting.len(), 2);
    }
}

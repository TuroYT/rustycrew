//! Text typed in the panel and not saved yet. It outlives the tab it was typed in, and
//! the browser asks before closing the page while there is some.

use rustycrew_proto::ThreadId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    CommitMessage,
    PrTitle,
    PrBody,
    /// An edited file.
    File(String),
}

/// An edit of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub text: String,
    /// The version it started from. `None` when the file did not exist, or for a field
    /// that is not a file.
    pub version: Option<String>,
}

type Key = (ThreadId, Field);

#[derive(Default)]
struct Drafts {
    kept: RefCell<HashMap<Key, Draft>>,
    guarded: Cell<bool>,
}

thread_local! {
    static DRAFTS: Drafts = Drafts::default();
}

pub fn get(id: &ThreadId, field: &Field) -> Option<Draft> {
    let key = (id.clone(), field.clone());
    DRAFTS.with(|drafts| drafts.kept.borrow().get(&key).cloned())
}

/// The text of a field that is not a file.
pub fn text(id: &ThreadId, field: &Field) -> String {
    get(id, field).unwrap_or_default().text
}

pub fn set(id: &ThreadId, field: Field, draft: Draft) {
    DRAFTS.with(|drafts| {
        drafts.kept.borrow_mut().insert((id.clone(), field), draft);
        if !drafts.guarded.replace(true) {
            guard();
        }
    });
}

/// Keeps the text of a field that is not a file, or forgets it when it is empty.
pub fn set_text(id: &ThreadId, field: Field, text: String) {
    if text.is_empty() {
        forget(id, &field);
    } else {
        set(
            id,
            field,
            Draft {
                text,
                version: None,
            },
        );
    }
}

pub fn forget(id: &ThreadId, field: &Field) {
    let key = (id.clone(), field.clone());
    DRAFTS.with(|drafts| drafts.kept.borrow_mut().remove(&key));
}

/// Edited files of a thread, for the marks in the tree.
pub fn files(id: &ThreadId) -> Vec<String> {
    DRAFTS.with(|drafts| {
        let kept = drafts.kept.borrow();
        let paths = kept.keys().filter_map(|(thread, field)| match field {
            Field::File(path) if thread == id => Some(path.clone()),
            _ => None,
        });
        paths.collect()
    })
}

/// Closing the page would lose edited files. Messages are cheap to type again.
fn losing_files() -> bool {
    DRAFTS.with(|drafts| {
        let kept = drafts.kept.borrow();
        kept.keys()
            .any(|(_, field)| matches!(field, Field::File(_)))
    })
}

#[cfg(target_arch = "wasm32")]
fn guard() {
    let leaving = leptos::prelude::window_event_listener(leptos::ev::beforeunload, |event| {
        if losing_files() {
            event.prevent_default();
        }
    });
    // For as long as the page lives.
    std::mem::forget(leaving);
}

#[cfg(not(target_arch = "wasm32"))]
fn guard() {
    let _ = losing_files();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_belong_to_a_thread_and_a_field() {
        let (a, b) = (ThreadId::new("a"), ThreadId::new("b"));
        assert_eq!(text(&a, &Field::CommitMessage), "");
        set_text(&a, Field::CommitMessage, "fix: é".into());
        assert!(!losing_files());
        let draft = Draft {
            text: "x".into(),
            version: Some("1".into()),
        };
        set(&b, Field::File("src/a".into()), draft.clone());
        assert!(losing_files());
        assert_eq!(text(&a, &Field::CommitMessage), "fix: é");
        assert_eq!(text(&b, &Field::CommitMessage), "");
        assert_eq!(get(&b, &Field::File("src/a".into())), Some(draft));
        assert_eq!((files(&a).len(), files(&b)), (0, vec!["src/a".to_owned()]));

        set_text(&a, Field::CommitMessage, String::new());
        assert_eq!(get(&a, &Field::CommitMessage), None);
        forget(&b, &Field::File("src/a".into()));
        assert!(!losing_files());
    }
}

//! The message being written in one thread, or in the new thread screen.
//!
//! Drafts outlive the composer: leaving a thread keeps its text, its files keep uploading
//! and a message on its way is still followed to the end. Each one is saved in
//! `localStorage`, so that a reload loses nothing but uploads still running.

use super::files::{FileEntry, FileState};
use super::upload::Job;
use crate::prefs::storage;
use gloo_timers::callback::Timeout;
use leptos::prelude::*;
use rustycrew_proto::rpc::Delivery;
use rustycrew_proto::{Attachment, ErrorCode, MessageInput, Millis, ReviewComment, RpcError};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const PREFIX: &str = "rustycrew.draft.";
/// Drafts nobody came back to are dropped after this long.
const KEEP_MS: Millis = 30 * 24 * 60 * 60 * 1000;
/// Typing is saved once it pauses this long.
const SAVE_AFTER_MS: u32 = 400;

/// A message that was handed to the server, or is about to be. Resending it with the same
/// key is safe: the server sends it once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub key: String,
    pub message: MessageInput,
    pub delivery: Delivery,
}

/// What is kept in `localStorage`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub comments: Vec<ReviewComment>,
    pub pending: Option<Pending>,
    pub saved_at: Millis,
}

impl Saved {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
            && self.attachments.is_empty()
            && self.comments.is_empty()
            && self.pending.is_none()
    }

    /// Reads what was stored, however old or damaged it is.
    pub fn decode(stored: &str) -> Self {
        serde_json::from_str(stored).unwrap_or_default()
    }

    pub fn is_stale(&self, now: Millis) -> bool {
        now.saturating_sub(self.saved_at) > KEEP_MS
    }
}

/// The key a retried message goes out with: the one it already had if it is the same
/// message, else a new one.
pub fn pending_for(
    before: Option<&Pending>,
    message: MessageInput,
    delivery: Delivery,
    new_key: impl FnOnce() -> String,
) -> Pending {
    match before {
        Some(known) if known.message == message && known.delivery == delivery => known.clone(),
        _ => Pending {
            key: new_key(),
            message,
            delivery,
        },
    }
}

/// The text that stays once `sent` went out: all of it when untouched since, else what
/// was written meanwhile.
pub fn text_after_send(current: &str, sent: &str) -> String {
    if current == sent {
        String::new()
    } else {
        current.to_owned()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SendState {
    Idle,
    /// The call is on its way. The field is read-only until it answers.
    Sending,
    Failed {
        message: String,
        /// The reply may have been lost: sending again with the same key is safe, and the
        /// message may even have arrived.
        unsure: bool,
    },
}

struct Inner {
    storage_key: String,
    pending: RefCell<Option<Pending>>,
    pub(super) jobs: RefCell<HashMap<u64, Job>>,
    timer: RefCell<Option<Timeout>>,
    /// Composers showing this draft.
    mounted: Cell<u32>,
    /// A failed send was tried again by itself already.
    retried: Cell<bool>,
}

#[derive(Clone)]
pub struct Draft {
    pub text: ArcRwSignal<String>,
    pub files: ArcRwSignal<Vec<FileEntry>>,
    pub comments: ArcRwSignal<Vec<ReviewComment>>,
    pub send: ArcRwSignal<SendState>,
    inner: Rc<Inner>,
}

thread_local! {
    static DRAFTS: RefCell<HashMap<String, Draft>> = RefCell::new(HashMap::new());
    static PRUNED: Cell<bool> = const { Cell::new(false) };
}

impl Draft {
    /// The draft of a thread.
    pub fn of_thread(id: &str) -> Self {
        Self::open(&format!("thread.{id}"))
    }

    /// The draft of the start screen, one for all projects.
    pub fn of_new_thread() -> Self {
        Self::open("new")
    }

    fn open(key: &str) -> Self {
        if !PRUNED.replace(true) {
            prune(crate::clock::now());
        }
        let known = DRAFTS.with(|all| all.borrow().get(key).cloned());
        known.unwrap_or_else(|| {
            let draft = Self::load(key);
            DRAFTS.with(|all| all.borrow_mut().insert(key.to_owned(), draft.clone()));
            draft
        })
    }

    fn load(key: &str) -> Self {
        let storage_key = format!("{PREFIX}{key}");
        let saved = storage::get(&storage_key)
            .map(|stored| Saved::decode(&stored))
            .unwrap_or_default();
        let files = saved
            .attachments
            .into_iter()
            .map(|attachment| FileEntry {
                id: crate::ui::unique(),
                name: attachment.name.clone(),
                size: attachment.size,
                mime: attachment.mime.clone(),
                preview: None,
                state: FileState::Done(attachment),
            })
            .collect();
        Self {
            text: ArcRwSignal::new(saved.text),
            files: ArcRwSignal::new(files),
            comments: ArcRwSignal::new(saved.comments),
            send: ArcRwSignal::new(SendState::Idle),
            inner: Rc::new(Inner {
                storage_key,
                pending: RefCell::new(saved.pending),
                jobs: RefCell::default(),
                timer: RefCell::default(),
                mounted: Cell::new(0),
                retried: Cell::new(false),
            }),
        }
    }

    pub(super) fn jobs(&self) -> &RefCell<HashMap<u64, Job>> {
        &self.inner.jobs
    }

    /// What is worth keeping now.
    pub fn snapshot(&self, now: Millis) -> Saved {
        let attachments = self.files.with_untracked(|files| {
            files
                .iter()
                .filter_map(|file| file.attachment().cloned())
                .collect()
        });
        Saved {
            text: self.text.get_untracked(),
            attachments,
            comments: self.comments.get_untracked(),
            pending: self.inner.pending.borrow().clone(),
            saved_at: now,
        }
    }

    pub fn save_now(&self) {
        self.inner.timer.borrow_mut().take();
        let saved = self.snapshot(crate::clock::now());
        // A draft with nothing in it is not worth a stored entry.
        if saved.is_empty() {
            storage::remove(&self.inner.storage_key);
        } else {
            storage::set(&self.inner.storage_key, &saved);
        }
    }

    /// Saves once typing pauses.
    pub fn save_soon(&self) {
        let draft = self.clone();
        let timer = Timeout::new(SAVE_AFTER_MS, move || draft.save_now());
        *self.inner.timer.borrow_mut() = Some(timer);
    }

    /// Counts the composers showing this draft. A failure nobody sees becomes a toast.
    pub fn mount(&self) {
        self.inner.mounted.set(self.inner.mounted.get() + 1);
    }

    pub fn unmount(&self) {
        self.inner
            .mounted
            .set(self.inner.mounted.get().saturating_sub(1));
        self.save_now();
    }

    pub fn is_shown(&self) -> bool {
        self.inner.mounted.get() > 0
    }

    /// The message as it would be sent. Files still uploading or failed are not in it.
    pub fn message(&self) -> MessageInput {
        MessageInput {
            text: self.text.get_untracked(),
            attachments: self.files.with_untracked(|files| {
                files
                    .iter()
                    .filter_map(|file| file.attachment().map(|a| a.id.clone()))
                    .collect()
            }),
            comments: self.comments.get_untracked(),
        }
    }

    /// Freezes the message for sending and marks the draft as sending. `None` when there
    /// is nothing to send or a send is already on its way.
    /// `automatic` marks the single retry made when the connection comes back.
    pub fn begin(
        &self,
        delivery: Delivery,
        automatic: bool,
        new_key: impl FnOnce() -> String,
    ) -> Option<Pending> {
        if self
            .send
            .with_untracked(|state| *state == SendState::Sending)
        {
            return None;
        }
        let message = self.message();
        if message.is_empty() {
            return None;
        }
        let pending = pending_for(
            self.inner.pending.borrow().as_ref(),
            message,
            delivery,
            new_key,
        );
        *self.inner.pending.borrow_mut() = Some(pending.clone());
        self.inner.retried.set(automatic);
        self.send.set(SendState::Sending);
        self.save_now();
        Some(pending)
    }

    /// The server recorded the message: what was sent leaves the draft.
    pub fn succeed(&self, sent: &Pending) {
        {
            let mut pending = self.inner.pending.borrow_mut();
            if pending.as_ref().is_some_and(|p| p.key == sent.key) {
                *pending = None;
            }
        }
        self.text
            .update(|text| *text = text_after_send(text, &sent.message.text));
        self.comments.update(|comments| {
            for comment in &sent.message.comments {
                if let Some(at) = comments.iter().position(|c| c == comment) {
                    comments.remove(at);
                }
            }
        });
        let gone = self
            .files
            .try_update(|files| {
                let (gone, kept): (Vec<FileEntry>, Vec<FileEntry>) =
                    std::mem::take(files).into_iter().partition(|file| {
                        file.attachment()
                            .is_some_and(|a| sent.message.attachments.contains(&a.id))
                    });
                *files = kept;
                gone
            })
            .unwrap_or_default();
        gone.iter().for_each(super::upload::release);
        self.send.set(SendState::Idle);
        self.save_now();
    }

    /// The call failed. The message stays in the draft. Only a lost reply keeps the key:
    /// any other error means the server did not take the message.
    pub fn fail(&self, sent: &Pending, error: &RpcError) {
        let unsure = error.code == ErrorCode::External;
        if !unsure {
            let mut pending = self.inner.pending.borrow_mut();
            if pending.as_ref().is_some_and(|p| p.key == sent.key) {
                *pending = None;
            }
        }
        self.send.set(SendState::Failed {
            message: error.message.clone(),
            unsure,
        });
        self.save_now();
    }

    pub fn dismiss_failure(&self) {
        if matches!(self.send.get_untracked(), SendState::Failed { .. }) {
            self.send.set(SendState::Idle);
        }
    }

    /// The message to send again by itself when the connection is back: once, and only
    /// while the draft still holds exactly it.
    pub fn auto_retry(&self) -> Option<Pending> {
        let unsure = matches!(
            self.send.get_untracked(),
            SendState::Failed { unsure: true, .. }
        );
        let pending = self.inner.pending.borrow().clone()?;
        let same = self.message() == pending.message;
        (unsure && same && !self.inner.retried.get()).then_some(pending)
    }

    /// Adds a note on a line range, unless the same one is there already.
    pub fn add_comment(&self, comment: ReviewComment) {
        self.comments.update(|list| {
            if !list.contains(&comment) {
                list.push(comment);
            }
        });
        self.save_now();
    }

    /// Adds text after what is written, on a line of its own.
    pub fn append_text(&self, text: &str) {
        self.text.update(|current| {
            if !current.is_empty() && !current.ends_with('\n') {
                current.push('\n');
            }
            current.push_str(text);
        });
        self.save_now();
    }
}

/// Removes the saved drafts nobody came back to.
fn prune(now: Millis) {
    let Some(store) = window().local_storage().ok().flatten() else {
        return;
    };
    let count = store.length().unwrap_or(0);
    let old: Vec<String> = (0..count)
        .filter_map(|at| store.key(at).ok().flatten())
        .filter(|key| key.starts_with(PREFIX))
        .filter(|key| storage::get(key).is_none_or(|stored| Saved::decode(&stored).is_stale(now)))
        .collect();
    for key in old {
        storage::remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> MessageInput {
        MessageInput {
            text: text.into(),
            ..MessageInput::default()
        }
    }

    fn comment(text: &str) -> ReviewComment {
        ReviewComment {
            path: "a.rs".into(),
            start_line: 1,
            end_line: 2,
            excerpt: "x".into(),
            text: text.into(),
        }
    }

    #[test]
    fn a_draft_with_nothing_in_it_is_empty() {
        let blank = Saved {
            text: " \n".into(),
            ..Saved::default()
        };
        assert!(blank.is_empty());
        let worth = Saved {
            comments: vec![comment("c")],
            ..Saved::default()
        };
        assert!(!worth.is_empty());
        assert!(Saved::default().is_empty());
    }

    #[test]
    fn drafts_round_trip_and_damaged_ones_are_empty() {
        let saved = Saved {
            text: "é🦀".into(),
            comments: vec![comment("c")],
            pending: Some(Pending {
                key: "k".into(),
                message: message("é🦀"),
                delivery: Delivery::Steer,
            }),
            saved_at: 5,
            ..Saved::default()
        };
        let stored = serde_json::to_string(&saved).unwrap();
        assert_eq!(Saved::decode(&stored), saved);
        for broken in ["", "{", "null", "[]", "{\"text\":3}"] {
            assert_eq!(Saved::decode(broken), Saved::default(), "{broken}");
        }
        // Fields from another version are ignored, missing ones are empty.
        assert_eq!(Saved::decode("{\"text\":\"a\",\"x\":1}").text, "a");
    }

    #[test]
    fn old_drafts_go_after_thirty_days_to_the_millisecond() {
        let saved = Saved {
            saved_at: 1000,
            ..Saved::default()
        };
        assert!(!saved.is_stale(1000 + KEEP_MS));
        assert!(saved.is_stale(1001 + KEEP_MS));
        assert!(!saved.is_stale(0));
        // A damaged entry has no date, so it is old.
        assert!(Saved::default().is_stale(KEEP_MS + 1));
    }

    #[test]
    fn the_same_message_keeps_its_key_and_an_edit_gets_a_new_one() {
        let first = pending_for(None, message("a"), Delivery::Queue, || "k1".into());
        assert_eq!(first.key, "k1");
        let again = pending_for(Some(&first), message("a"), Delivery::Queue, || "k2".into());
        assert_eq!(again.key, "k1");
        let edited = pending_for(Some(&first), message("a!"), Delivery::Queue, || "k2".into());
        assert_eq!(edited.key, "k2");
        let other_way = pending_for(Some(&first), message("a"), Delivery::Steer, || "k3".into());
        assert_eq!(other_way.key, "k3");
        let with_file = MessageInput {
            attachments: vec!["f".into()],
            ..message("a")
        };
        let changed = pending_for(Some(&first), with_file, Delivery::Queue, || "k4".into());
        assert_eq!(changed.key, "k4");
    }

    #[test]
    fn text_typed_while_sending_is_kept() {
        assert_eq!(text_after_send("hello", "hello"), "");
        assert_eq!(text_after_send("hello more", "hello"), "hello more");
        assert_eq!(text_after_send("", ""), "");
    }
}

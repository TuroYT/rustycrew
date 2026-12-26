//! The message being written in one thread, or in the new thread screen.
//!
//! Drafts outlive the composer: leaving a thread keeps its text, its files keep uploading
//! and a message on its way is still followed to the end. Each one is saved in
//! `localStorage`, so that a reload loses nothing but uploads still running.

use super::files::{FileEntry, FileState};
use super::upload::Job;
use crate::app::App;
use crate::prefs::storage;
use gloo_timers::callback::Timeout;
use leptos::prelude::*;
use rustycrew_proto::rpc::Delivery;
use rustycrew_proto::{
    Attachment, ErrorCode, MessageInput, Millis, ProjectId, QueuedId, QueuedMessage, ReviewComment,
    RpcError, RunConfig, ThreadId, WorkspaceKind,
};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::rc::Rc;

const PREFIX: &str = "rustycrew.draft.";
/// Follows the prefix in the drafts of threads that do not exist yet.
const NEW: &str = "new.";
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

/// What was chosen for a thread that does not exist yet. The server keeps it for the others.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub config: Option<RunConfig>,
    pub workspace: Option<WorkspaceKind>,
    /// The thread whose worktree is used again, instead of `workspace`.
    pub worktree_of: Option<ThreadId>,
    /// Where a new worktree starts. `None` is the current branch.
    pub base_branch: Option<String>,
    /// Start from the branch as it is on its remote. `None` until the switch is touched.
    pub from_remote: Option<bool>,
}

/// What is kept in `localStorage`. Reading ignores what it does not know, so that a draft of
/// another version keeps its text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub comments: Vec<ReviewComment>,
    pub pending: Option<Pending>,
    pub choices: Choices,
    pub saved_at: Millis,
}

/// A queued message that is being changed in the field.
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedEdit {
    pub id: QueuedId,
    /// The message as it waits in the queue.
    original: MessageInput,
    /// What was being written before. It comes back when the edit ends.
    aside: Saved,
}

/// How an edit of a queued message ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditEnd {
    /// Nothing had changed, so nothing is worth keeping.
    Clean,
    /// The changed text stays in the field.
    Kept,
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
    given: RefCell<Vec<Given>>,
}

/// Text and files from outside the page. The composer checks them against what its agent
/// takes, once it is on screen.
pub struct Given {
    pub text: String,
    pub files: Vec<web_sys::File>,
}

#[derive(Clone)]
pub struct Draft {
    pub text: ArcRwSignal<String>,
    pub files: ArcRwSignal<Vec<FileEntry>>,
    pub comments: ArcRwSignal<Vec<ReviewComment>>,
    pub send: ArcRwSignal<SendState>,
    pub choices: ArcRwSignal<Choices>,
    /// The next message starts a new session of the agent. Not kept when the page closes.
    pub fresh: ArcRwSignal<bool>,
    /// Set while the field holds a queued message instead of the draft.
    pub editing: ArcRwSignal<Option<QueuedEdit>>,
    /// Tells the composer to look at what was given.
    handed: ArcTrigger,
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

    /// The draft of the start screen, one for each project.
    pub fn of_new_thread(project: &ProjectId) -> Self {
        // Earlier versions kept one for all projects: the first to be opened gets it.
        let key = format!("{NEW}{project}");
        let (old, own) = (format!("{PREFIX}new"), format!("{PREFIX}{key}"));
        if let Some(saved) = storage::get(&old) {
            if storage::get(&own).is_none() {
                storage::set(&own, &Saved::decode(&saved));
            }
            storage::remove(&old);
        }
        Self::open(&key)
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
        Self {
            text: ArcRwSignal::new(saved.text),
            files: ArcRwSignal::new(entries(saved.attachments)),
            comments: ArcRwSignal::new(saved.comments),
            send: ArcRwSignal::new(SendState::Idle),
            choices: ArcRwSignal::new(saved.choices),
            fresh: ArcRwSignal::new(false),
            editing: ArcRwSignal::new(None),
            handed: ArcTrigger::new(),
            inner: Rc::new(Inner {
                storage_key,
                pending: RefCell::new(saved.pending),
                jobs: RefCell::default(),
                timer: RefCell::default(),
                mounted: Cell::new(0),
                retried: Cell::new(false),
                given: RefCell::default(),
            }),
        }
    }

    pub(super) fn jobs(&self) -> &RefCell<HashMap<u64, Job>> {
        &self.inner.jobs
    }

    pub fn give(&self, given: Given) {
        self.inner.given.borrow_mut().push(given);
        self.handed.notify();
    }

    /// Tracked: runs again when something else is given.
    pub(super) fn take_given(&self) -> Vec<Given> {
        self.handed.track();
        self.inner.given.take()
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
            choices: self.choices.get_untracked(),
            saved_at: now,
        }
    }

    pub fn save_now(&self) {
        self.inner.timer.borrow_mut().take();
        // A queued message is safe on the server: what is saved is the draft it stands in for.
        let aside = self
            .editing
            .with_untracked(|edit| edit.as_ref().map(|edit| edit.aside.clone()));
        let saved = aside.unwrap_or_else(|| self.snapshot(crate::clock::now()));
        // A draft with nothing in it is not worth a stored entry.
        if saved.is_empty() {
            storage::remove(&self.inner.storage_key);
        } else if !storage::set(&self.inner.storage_key, &saved) {
            unsaved().set(true);
        }
        if let Some(project) = new_thread_of(&self.inner.storage_key) {
            unsent_list().update(|list| remember(list, project, &saved));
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
            fresh: self.fresh.get_untracked(),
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
        if sent.message.fresh {
            self.fresh.set(false);
        }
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

    /// Puts something in the field in place of what it holds.
    fn fill(&self, saved: Saved) {
        self.text.set(saved.text);
        self.comments.set(saved.comments);
        let before = self
            .files
            .try_update(|files| std::mem::replace(files, entries(saved.attachments)));
        before.iter().flatten().for_each(super::upload::release);
        self.inner.jobs.borrow_mut().clear();
        *self.inner.pending.borrow_mut() = saved.pending;
        self.send.set(SendState::Idle);
    }

    /// Puts a queued message in the field, to change it. Does nothing while a message is
    /// on its way.
    pub fn edit_queued(&self, message: &QueuedMessage) {
        if self.send.with_untracked(|s| *s == SendState::Sending) {
            return;
        }
        // Going from one queued message to another keeps the draft that waits behind both.
        let aside = self
            .editing
            .with_untracked(|edit| edit.as_ref().map(|edit| edit.aside.clone()));
        let aside = aside.unwrap_or_else(|| self.snapshot(crate::clock::now()));
        self.editing.set(Some(QueuedEdit {
            id: message.id.clone(),
            original: message.into(),
            aside,
        }));
        self.fill(Saved {
            text: message.text.clone(),
            attachments: message.attachments.clone(),
            comments: message.comments.clone(),
            ..Saved::default()
        });
        self.save_now();
    }

    /// Ends an edit and brings back what was being written before.
    pub fn stop_editing(&self) {
        if let Some(edit) = self.editing.try_update(Option::take).flatten() {
            self.fill(edit.aside);
            self.save_now();
        }
    }

    /// The message being edited left the queue meanwhile. What was changed stays in the
    /// field, after the draft that waited behind it.
    pub fn outlive_edit(&self) -> Option<EditEnd> {
        let edit = self.editing.try_update(Option::take).flatten()?;
        let now = self.message();
        if now == edit.original || now.is_empty() {
            self.fill(edit.aside);
            self.save_now();
            return Some(EditEnd::Clean);
        }
        let mut aside = edit.aside;
        let mine = self.snapshot(crate::clock::now());
        aside.text = join(&aside.text, &mine.text);
        aside.attachments.extend(mine.attachments);
        aside.comments.extend(mine.comments);
        aside.pending = None;
        self.fill(aside);
        self.save_now();
        Some(EditEnd::Kept)
    }

    /// Adds a whole message to what is written: one taken back from the conversation, or
    /// out of the stash.
    pub fn restore(&self, text: &str, attachments: Vec<Attachment>, comments: Vec<ReviewComment>) {
        self.text.update(|current| *current = join(current, text));
        self.files.update(|files| {
            let known: Vec<_> = files
                .iter()
                .filter_map(FileEntry::attachment)
                .cloned()
                .collect();
            let new = attachments.into_iter().filter(|a| !known.contains(a));
            files.extend(entries(new.collect()));
        });
        for comment in comments {
            self.add_comment(comment);
        }
        self.save_now();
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

    /// Adds a mention or a quote after what is written.
    pub fn insert_text(&self, text: &str) {
        self.text.update(|current| {
            if !current.is_empty() && !current.ends_with(char::is_whitespace) {
                current.push(' ');
            }
            current.push_str(text);
            current.push(' ');
        });
        self.save_now();
    }

    /// Takes over what another draft holds, when this one is empty: the user changed the
    /// project of a message they had begun. Files still on their way stay behind.
    pub fn take_from(&self, other: &Self) {
        let busy = |draft: &Self| draft.send.with_untracked(|s| *s == SendState::Sending);
        let now = crate::clock::now();
        if busy(self) || busy(other) || !self.snapshot(now).is_empty() {
            return;
        }
        self.text.set(other.text.get_untracked());
        self.comments.set(other.comments.get_untracked());
        let (ready, waiting): (Vec<_>, Vec<_>) = other
            .files
            .get_untracked()
            .into_iter()
            .partition(|file| file.attachment().is_some());
        self.files.set(ready);
        other.text.set(String::new());
        other.comments.set(Vec::new());
        other.files.set(waiting);
        // The model goes along; branches belong to their project.
        let config = other
            .choices
            .with_untracked(|choices| choices.config.clone());
        self.choices.update(|choices| choices.config = config);
        *other.inner.pending.borrow_mut() = None;
        other.send.set(SendState::Idle);
        self.save_now();
        other.save_now();
    }

    /// Throws away everything in it, unless it is being sent.
    pub fn discard(&self) {
        if self.send.with_untracked(|s| *s == SendState::Sending) {
            return;
        }
        self.text.set(String::new());
        self.comments.set(Vec::new());
        let files = self.files.try_update(std::mem::take).unwrap_or_default();
        files.iter().for_each(super::upload::release);
        self.inner.jobs.borrow_mut().clear();
        *self.inner.pending.borrow_mut() = None;
        self.send.set(SendState::Idle);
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

/// Files the server already has.
fn entries(attachments: Vec<Attachment>) -> Vec<FileEntry> {
    attachments
        .into_iter()
        .map(|attachment| FileEntry {
            id: crate::ui::unique(),
            name: attachment.name.clone(),
            size: attachment.size,
            mime: attachment.mime.clone(),
            preview: None,
            state: FileState::Done(attachment),
        })
        .collect()
}

/// Two texts with a blank line between them, or the one that has something in it.
fn join(first: &str, second: &str) -> String {
    match (first.trim().is_empty(), second.trim().is_empty()) {
        (true, _) => second.to_owned(),
        (_, true) => first.to_owned(),
        _ => format!("{}\n\n{second}", first.trim_end()),
    }
}

/// True once the browser refused to store a draft: storage is full or turned off.
pub fn unsaved() -> ArcRwSignal<bool> {
    thread_local! {
        static UNSAVED: ArcRwSignal<bool> = ArcRwSignal::new(false);
    }
    UNSAVED.with(Clone::clone)
}

/// A message begun for a thread that does not exist yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsentDraft {
    pub project: ProjectId,
    /// The first line with something on it. Empty when there are only attachments.
    pub first_line: String,
    pub attachments: usize,
    pub updated_at: Millis,
}

fn new_thread_of(storage_key: &str) -> Option<ProjectId> {
    let project = storage_key.strip_prefix(PREFIX)?.strip_prefix(NEW)?;
    Some(project.into())
}

/// Puts what a draft holds now in the list, newest first.
fn remember(list: &mut Vec<UnsentDraft>, project: ProjectId, saved: &Saved) {
    let known = list.iter().position(|draft| draft.project == project);
    let known = known.map(|at| list.remove(at));
    if saved.is_empty() {
        return;
    }
    let first = saved
        .text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty());
    let now = UnsentDraft {
        project,
        first_line: first.unwrap_or_default().to_owned(),
        attachments: saved.attachments.len(),
        updated_at: saved.saved_at,
    };
    // Leaving the screen saves it again: that alone does not make it newer.
    let same = |known: &UnsentDraft| {
        known.first_line == now.first_line && known.attachments == now.attachments
    };
    let updated_at = known
        .filter(same)
        .map_or(now.updated_at, |known| known.updated_at);
    list.push(UnsentDraft { updated_at, ..now });
    list.sort_by_key(|draft| Reverse(draft.updated_at));
}

fn unsent_list() -> ArcRwSignal<Vec<UnsentDraft>> {
    thread_local! {
        static LIST: ArcRwSignal<Vec<UnsentDraft>> = {
            let mut list = Vec::new();
            for key in storage::keys(PREFIX) {
                if let (Some(project), Some(saved)) = (new_thread_of(&key), storage::get(&key)) {
                    remember(&mut list, project, &Saved::decode(&saved));
                }
            }
            ArcRwSignal::new(list)
        };
    }
    LIST.with(Clone::clone)
}

/// Messages begun for new threads and not sent, newest first, for the sidebar. Opening
/// `Route::New` with the project shows one again.
pub fn unsent(app: App) -> Signal<Vec<UnsentDraft>> {
    let list = unsent_list();
    Signal::derive(move || {
        app.shell.projects.with(|projects| {
            let mut list = list.get();
            list.retain(|draft| {
                projects.iter().any(|project| project.id == draft.project)
                    || app.shell.is_scratch(&draft.project)
            });
            list
        })
    })
}

/// Removes the saved drafts nobody came back to.
fn prune(now: Millis) {
    let old = storage::keys(PREFIX)
        .into_iter()
        .filter(|key| storage::get(key).is_none_or(|stored| Saved::decode(&stored).is_stale(now)));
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
    fn unsent_messages_are_listed_newest_first_until_they_are_empty() {
        let saved = |text: &str, saved_at| Saved {
            text: text.into(),
            saved_at,
            ..Saved::default()
        };
        let mut list = Vec::new();
        remember(&mut list, "a".into(), &saved("\n  Été\nmore", 1));
        remember(&mut list, "b".into(), &saved("later", 5));
        assert_eq!(list[0].project, "b".into());
        assert_eq!(
            (list[1].first_line.as_str(), list[1].updated_at),
            ("Été", 1)
        );
        // Saved again without a change, it keeps its place.
        remember(&mut list, "a".into(), &saved("Été", 9));
        assert_eq!(
            (list[1].project.clone(), list[1].updated_at),
            ("a".into(), 1)
        );
        remember(&mut list, "a".into(), &saved("Été!", 9));
        assert_eq!(list[0].project, "a".into());
        remember(&mut list, "a".into(), &saved(" ", 10));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn only_new_threads_have_an_unsent_draft() {
        assert_eq!(new_thread_of("rustycrew.draft.new.p-1"), Some("p-1".into()));
        assert_eq!(new_thread_of("rustycrew.draft.thread.new.p"), None);
        assert_eq!(new_thread_of("rustycrew.draft.new"), None);
    }

    #[test]
    fn messages_are_joined_with_a_blank_line_and_blanks_add_nothing() {
        assert_eq!(join("", "b"), "b");
        assert_eq!(join("a", " \n"), "a");
        assert_eq!(join("é\n", "🦀"), "é\n\n🦀");
        assert_eq!(join("", ""), "");
    }

    #[test]
    fn choices_survive_and_old_drafts_have_none() {
        let saved = Saved {
            text: "a".into(),
            choices: Choices {
                workspace: Some(WorkspaceKind::Worktree),
                base_branch: Some("main".into()),
                ..Choices::default()
            },
            ..Saved::default()
        };
        let stored = serde_json::to_string(&saved).unwrap();
        assert_eq!(Saved::decode(&stored), saved);
        assert_eq!(
            Saved::decode("{\"text\":\"a\"}").choices,
            Choices::default()
        );
    }

    #[test]
    fn text_typed_while_sending_is_kept() {
        assert_eq!(text_after_send("hello", "hello"), "");
        assert_eq!(text_after_send("hello more", "hello"), "hello more");
        assert_eq!(text_after_send("", ""), "");
    }
}

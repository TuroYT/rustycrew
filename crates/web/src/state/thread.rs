//! One open conversation.
//!
//! A row keeps its growing text in a signal of its own. While an agent streams,
//! only that signal changes: the list, the other rows and the rest of the same row
//! are left alone. Text is collected and handed over once per animation frame.

use super::put;
use leptos::prelude::*;
use rustycrew_proto::rpc::ItemPage;
use rustycrew_proto::*;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// One item of a conversation.
#[derive(Debug)]
pub struct Row {
    pub id: ItemId,
    pub ordinal: i64,
    pub turn_id: Option<TurnId>,
    /// The subagent tool call this row belongs to.
    pub parent_id: Option<ItemId>,
    pub created_at: Millis,
    /// Everything but the text that grows: for assistant messages and reasoning,
    /// `text` is empty here, and for tools `output` is. Read [`Row::text`] instead.
    pub body: ArcRwSignal<ItemBody>,
    /// Assistant or reasoning text, or tool output. Empty for other rows.
    pub text: ArcRwSignal<String>,
    /// Whether `text` has nothing to read yet. Changes once while it grows, unlike `text`.
    pub blank: ArcRwSignal<bool>,
}

impl Row {
    fn new(mut item: Item) -> Self {
        let text = take_text(&mut item.body);
        Self {
            id: item.id,
            ordinal: item.ordinal,
            turn_id: item.turn_id,
            parent_id: item.parent_id,
            created_at: item.created_at,
            body: ArcRwSignal::new(item.body),
            blank: ArcRwSignal::new(text.trim().is_empty()),
            text: ArcRwSignal::new(text),
        }
    }

    /// Whether `item` can be written into this row, or needs a new one.
    fn can_become(&self, item: &Item) -> bool {
        self.ordinal == item.ordinal
            && self.turn_id == item.turn_id
            && self.parent_id == item.parent_id
    }

    fn replace(&self, mut item: Item) {
        put(&self.text, take_text(&mut item.body));
        self.look();
        put(&self.body, item.body);
    }

    fn append(&self, text: &str) {
        self.text.update(|shown| shown.push_str(text));
        self.look();
    }

    fn look(&self) {
        let blank = self
            .text
            .with_untracked(|text| text.trim_start().is_empty());
        put(&self.blank, blank);
    }
}

/// A tool that ended and may have written files. Commands and tools of other programs do
/// not say which ones.
fn may_change_files(body: &ItemBody) -> bool {
    matches!(body, ItemBody::Tool(call) if !call.is_running()
        && !matches!(call.kind, ToolKind::Read | ToolKind::Search | ToolKind::Web))
}

/// Moves the text that [`ThreadChange::Append`] extends out of the body.
fn take_text(body: &mut ItemBody) -> String {
    body.text_mut().map(std::mem::take).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Waiting for the first snapshot.
    Loading,
    Ready,
    Failed(RpcError),
}

/// What to do after a change was offered to a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Done,
    /// Text is waiting for [`ThreadState::flush`]; call it once, on the next frame.
    Flush,
    /// Already included, or superseded by a snapshot on its way.
    Ignored,
    /// Changes were missed. Subscribe again.
    Resync,
}

#[derive(Debug, PartialEq, Eq)]
enum Order {
    Next,
    Seen,
    Gap,
}

fn order(last: u64, seq: u64) -> Order {
    if seq <= last {
        Order::Seen
    } else if seq == last + 1 {
        Order::Next
    } else {
        Order::Gap
    }
}

#[derive(Default)]
struct Bookkeeping {
    /// Last change applied.
    seq: u64,
    /// A snapshot was asked for and will replace whatever arrives meanwhile.
    syncing: bool,
    index: HashMap<ItemId, Arc<Row>>,
    /// Text not shown yet.
    unflushed: HashMap<ItemId, String>,
}

/// Cheap to clone: every clone is the same conversation.
#[derive(Clone)]
pub struct ThreadState {
    pub id: ThreadId,
    pub phase: ArcRwSignal<Phase>,
    /// Oldest first. Changes when rows come and go, not when their content does.
    pub rows: ArcRwSignal<Vec<Arc<Row>>>,
    /// Oldest first.
    pub turns: ArcRwSignal<Vec<Turn>>,
    pub requests: ArcRwSignal<Vec<Request>>,
    pub queue: ArcRwSignal<Vec<QueuedMessage>>,
    /// The subagents and workflows of the whole conversation, also of rows not loaded.
    pub crew: ArcRwSignal<Crew>,
    /// Goes up each time files of the workspace may have changed: a tool ended, or turns
    /// were taken back.
    pub worked: ArcRwSignal<u64>,
    /// Older rows can be fetched with `OpenThreads::load_older`.
    pub has_older: ArcRwSignal<bool>,
    pub loading_older: ArcRwSignal<bool>,
    /// Why the last try to fetch them failed.
    pub older_problem: ArcRwSignal<Option<String>>,
    book: Arc<Mutex<Bookkeeping>>,
}

impl ThreadState {
    pub fn new(id: ThreadId) -> Self {
        Self {
            id,
            phase: ArcRwSignal::new(Phase::Loading),
            rows: ArcRwSignal::new(Vec::new()),
            turns: ArcRwSignal::new(Vec::new()),
            requests: ArcRwSignal::new(Vec::new()),
            queue: ArcRwSignal::new(Vec::new()),
            crew: ArcRwSignal::new(Crew::default()),
            worked: ArcRwSignal::new(0),
            has_older: ArcRwSignal::new(false),
            loading_older: ArcRwSignal::new(false),
            older_problem: ArcRwSignal::new(None),
            book: Arc::default(),
        }
    }

    fn book(&self) -> MutexGuard<'_, Bookkeeping> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The running turn, if any. Tracks `turns`.
    pub fn running_turn(&self) -> Option<Turn> {
        self.turns.with(|turns| {
            turns
                .iter()
                .rev()
                .find(|turn| turn.status == TurnStatus::Running)
                .cloned()
        })
    }

    /// Looks a row up without tracking anything.
    pub fn row(&self, id: &ItemId) -> Option<Arc<Row>> {
        self.book().index.get(id).cloned()
    }

    /// Ignores changes until the next [`ThreadState::snapshot`]. Returns false when a
    /// snapshot is already on its way.
    pub fn start_sync(&self) -> bool {
        !std::mem::replace(&mut self.book().syncing, true)
    }

    /// The connection dropped before the snapshot came. The next sync starts afresh.
    pub fn cancel_sync(&self) {
        self.book().syncing = false;
    }

    /// Records that the snapshot could not be fetched.
    pub fn fail_sync(&self, error: RpcError) {
        self.book().syncing = false;
        // Keep showing what we have if there is something; the connection banner explains.
        if self.phase.with_untracked(|phase| *phase != Phase::Ready)
            || matches!(error.code, ErrorCode::NotFound | ErrorCode::Forbidden)
        {
            put(&self.phase, Phase::Failed(error));
        }
    }

    /// Replaces the conversation with a snapshot. Rows already on screen keep their
    /// signals, and older pages stay loaded when they still connect to the new one.
    pub fn snapshot(&self, view: ThreadView) {
        let turns: HashSet<&TurnId> = view.turns.iter().map(|turn| &turn.id).collect();
        let first = view.items.first().map(|item| item.ordinal);
        let mut book = self.book();
        let connects = view
            .items
            .iter()
            .any(|item| book.index.contains_key(&item.id));
        let older: Vec<Arc<Row>> = self.rows.with_untracked(|rows| {
            rows.iter()
                .filter(|row| {
                    view.has_older
                        && connects
                        && first.is_some_and(|first| row.ordinal < first)
                        && row.turn_id.as_ref().is_none_or(|id| turns.contains(id))
                })
                .cloned()
                .collect()
        });
        let has_older = if older.is_empty() {
            view.has_older
        } else {
            self.has_older.get_untracked()
        };
        let mut rows = older;
        for item in view.items {
            let kept = book
                .index
                .get(&item.id)
                .filter(|row| row.can_become(&item))
                .cloned();
            rows.push(match kept {
                Some(row) => {
                    row.replace(item);
                    row
                }
                None => Arc::new(Row::new(item)),
            });
        }
        book.index = rows.iter().map(|r| (r.id.clone(), r.clone())).collect();
        book.unflushed.clear();
        book.seq = view.seq;
        book.syncing = false;
        drop(book);

        self.set_rows(rows);
        put(&self.has_older, has_older);
        put(&self.turns, view.turns);
        put(&self.requests, view.requests);
        put(&self.queue, view.queue);
        put(&self.crew, view.crew);
        put(&self.phase, Phase::Ready);
    }

    /// Applies one change, if it is the next one.
    pub fn apply(&self, seq: u64, change: ThreadChange) -> Applied {
        {
            let mut book = self.book();
            if book.syncing || self.phase.with_untracked(|phase| *phase == Phase::Loading) {
                return Applied::Ignored;
            }
            match order(book.seq, seq) {
                Order::Seen => return Applied::Ignored,
                Order::Gap => return Applied::Resync,
                Order::Next => book.seq = seq,
            }
        }
        match change {
            ThreadChange::Turn { turn } => self.turns.update(|turns| {
                match turns.iter_mut().find(|known| known.id == turn.id) {
                    Some(known) => *known = turn,
                    None => {
                        let at = turns.partition_point(|known| known.ordinal < turn.ordinal);
                        turns.insert(at, turn);
                    }
                }
            }),
            ThreadChange::Item { item } => {
                let worked = may_change_files(&item.body) && !self.has_ended(&item.id);
                self.put_item(item);
                if worked {
                    self.has_worked();
                }
            }
            ThreadChange::Append { item_id, text } => return self.append(item_id, &text),
            ThreadChange::ItemsRemoved { ids } => {
                self.remove_rows(&ids);
                self.crew.maybe_update(|crew| crew.forget(&ids));
                // Files are restored before the rows go.
                self.has_worked();
            }
            ThreadChange::TurnsRemoved { ids } => {
                self.turns
                    .update(|turns| turns.retain(|turn| !ids.contains(&turn.id)));
            }
            ThreadChange::Request { request } => self.requests.update(|requests| {
                match requests.iter_mut().find(|known| known.id == request.id) {
                    Some(known) => *known = request,
                    None => requests.push(request),
                }
            }),
            ThreadChange::RequestClosed { id } => {
                if self
                    .requests
                    .with_untracked(|requests| requests.iter().any(|known| known.id == id))
                {
                    self.requests
                        .update(|requests| requests.retain(|known| known.id != id));
                }
            }
            ThreadChange::Queue { queue } => put(&self.queue, queue),
            ThreadChange::Crew { crew } => self.crew.update(|known| known.apply(crew)),
            ThreadChange::Unknown => {}
        }
        Applied::Done
    }

    fn has_worked(&self) {
        self.worked.update(|times| *times += 1);
    }

    /// The row was there already, and said that its tool had ended.
    fn has_ended(&self, id: &ItemId) -> bool {
        self.row(id)
            .is_some_and(|row| row.body.with_untracked(|body| !body.is_open()))
    }

    fn put_item(&self, item: Item) {
        let mut book = self.book();
        // The item carries its full text, which includes anything still unflushed.
        book.unflushed.remove(&item.id);
        let known = book.index.get(&item.id).cloned();
        if let Some(row) = known.as_ref().filter(|row| row.can_become(&item)) {
            let row = row.clone();
            drop(book);
            row.replace(item);
            return;
        }
        let row = Arc::new(Row::new(item));
        book.index.insert(row.id.clone(), row.clone());
        drop(book);
        self.rows.update(|rows| {
            if known.is_some() {
                rows.retain(|other| other.id != row.id);
            }
            let at = rows.partition_point(|other| other.ordinal < row.ordinal);
            rows.insert(at, row);
        });
    }

    fn append(&self, id: ItemId, text: &str) -> Applied {
        let mut book = self.book();
        if !book.index.contains_key(&id) {
            return Applied::Resync;
        }
        let first = book.unflushed.is_empty();
        book.unflushed.entry(id).or_default().push_str(text);
        if first { Applied::Flush } else { Applied::Done }
    }

    /// Shows text received since the last call: all of it, or at an even pace the share that
    /// is due in a frame. Returns whether some is left for the next one.
    pub fn flush(&self, evenly: bool) -> bool {
        let mut book = self.book();
        let mut unflushed = std::mem::take(&mut book.unflushed);
        let mut ready: Vec<(Arc<Row>, String)> = Vec::new();
        unflushed.retain(|id, text| {
            let Some(row) = book.index.get(id) else {
                return false;
            };
            let rest = text.split_off(if evenly { due(text) } else { text.len() });
            ready.push((row.clone(), std::mem::replace(text, rest)));
            !text.is_empty()
        });
        let is_left = !unflushed.is_empty();
        book.unflushed = unflushed;
        drop(book);
        for (row, text) in ready {
            row.append(&text);
        }
        is_left
    }

    fn remove_rows(&self, ids: &[ItemId]) {
        let mut book = self.book();
        for id in ids {
            book.index.remove(id);
            book.unflushed.remove(id);
        }
        drop(book);
        self.rows
            .update(|rows| rows.retain(|row| !ids.contains(&row.id)));
    }

    /// Adds a page fetched with `ItemsBefore`. Rows of turns reverted meanwhile are dropped.
    pub fn prepend(&self, page: ItemPage) {
        let first = self
            .rows
            .with_untracked(|rows| rows.first().map_or(i64::MAX, |row| row.ordinal));
        let mut rows: Vec<Arc<Row>> = self.turns.with_untracked(|turns| {
            page.items
                .into_iter()
                .filter(|item| {
                    item.ordinal < first
                        && item
                            .turn_id
                            .as_ref()
                            .is_none_or(|id| turns.iter().any(|turn| turn.id == *id))
                })
                .map(|item| Arc::new(Row::new(item)))
                .collect()
        });
        let mut book = self.book();
        for row in &rows {
            book.index.insert(row.id.clone(), row.clone());
        }
        drop(book);
        put(&self.has_older, page.has_older);
        if !rows.is_empty() {
            self.rows.update(|shown| {
                rows.append(shown);
                *shown = rows;
            });
        }
    }

    fn set_rows(&self, rows: Vec<Arc<Row>>) {
        let same = self.rows.with_untracked(|shown| {
            shown.len() == rows.len() && shown.iter().zip(&rows).all(|(a, b)| Arc::ptr_eq(a, b))
        });
        if !same {
            self.rows.set(rows);
        }
    }
}

/// Bytes of text to show in the next frame: a part of what waits, so that the pieces an
/// agent sends run together, and never so little that it falls behind.
fn due(text: &str) -> usize {
    const SHARE: usize = 8;
    const LEAST: usize = 12;
    /// What waited while the page was hidden shows at once.
    const MOST: usize = 2_000;
    if text.len() > MOST {
        return text.len();
    }
    let bytes = (text.len() / SHARE).max(LEAST);
    text.ceil_char_boundary(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_shows_at_an_even_pace_and_whole() {
        assert_eq!(due(""), 0);
        assert_eq!(due("short"), 5);
        assert_eq!(due(&"a".repeat(12)), 12);
        assert_eq!(due(&"a".repeat(13)), 12);
        assert_eq!(due(&"a".repeat(800)), 100);
        assert_eq!(due(&"a".repeat(2_000)), 250);
        assert_eq!(due(&"a".repeat(2_001)), 2_001);
        // Never in the middle of a character.
        assert_eq!(due(&format!("{}🦀🦀", "a".repeat(11))), 15);
        let text = "🦀é".repeat(60);
        let state = open(vec![said("a", 1, "")]);
        assert_eq!(state.apply(11, append("a", &text)), Applied::Flush);
        assert!(state.flush(true));
        // More comes meanwhile: the frames that follow show it too.
        assert_eq!(state.apply(12, append("a", "!")), Applied::Done);
        let frames = (0..100).take_while(|_| state.flush(true)).count();
        assert!((5..40).contains(&frames), "{frames}");
        assert_eq!(shown(&state), pairs(&[("a", &format!("{text}!"))]));
        assert!(!state.flush(true));
    }

    #[test]
    fn a_tool_that_ends_counts_once_as_work() {
        let state = open(Vec::new());
        let mut seq = 10;
        let mut apply = |change| {
            seq += 1;
            state.apply(seq, change);
            state.worked.get_untracked()
        };
        let tool = |id: &str, kind, status| {
            let mut call = ToolCall::new("x", kind, "x");
            call.status = status;
            let body = ItemBody::Tool(call);
            let item = Item {
                body,
                ..said(id, 1, "")
            };
            ThreadChange::Item { item }
        };
        assert_eq!(apply(tool("a", ToolKind::Edit, ToolStatus::Running)), 0);
        assert_eq!(apply(tool("a", ToolKind::Edit, ToolStatus::Completed)), 1);
        assert_eq!(apply(tool("a", ToolKind::Edit, ToolStatus::Completed)), 1);
        assert_eq!(apply(tool("b", ToolKind::Read, ToolStatus::Completed)), 1);
        // Seen for the first time when it is over already.
        assert_eq!(apply(tool("c", ToolKind::Command, ToolStatus::Failed)), 2);
        let ids = vec!["a".into()];
        assert_eq!(apply(ThreadChange::ItemsRemoved { ids }), 3);
    }

    fn config() -> RunConfig {
        Settings::default().default_config
    }

    fn turn(id: &str, ordinal: u32) -> Turn {
        Turn {
            id: id.into(),
            thread_id: "t".into(),
            ordinal,
            status: TurnStatus::Running,
            error: None,
            config: config(),
            started_at: 0,
            ended_at: None,
            usage: None,
            checkpoint: Checkpoint::Pending,
            failure: None,
        }
    }

    fn said(id: &str, ordinal: i64, text: &str) -> Item {
        Item {
            id: id.into(),
            turn_id: Some("u1".into()),
            parent_id: None,
            ordinal,
            created_at: 0,
            ended_at: None,
            body: ItemBody::Assistant {
                text: text.into(),
                streaming: true,
            },
        }
    }

    fn view(seq: u64, items: Vec<Item>, has_older: bool) -> ThreadView {
        ThreadView {
            thread: crate::state::sidebar::tests::thread("t", "p"),
            seq,
            turns: vec![turn("u1", 1)],
            items,
            has_older,
            requests: Vec::new(),
            queue: Vec::new(),
            crew: Crew::default(),
        }
    }

    fn open(items: Vec<Item>) -> ThreadState {
        let state = ThreadState::new("t".into());
        state.snapshot(view(10, items, false));
        state
    }

    fn append(id: &str, text: &str) -> ThreadChange {
        ThreadChange::Append {
            item_id: id.into(),
            text: text.into(),
        }
    }

    fn shown(state: &ThreadState) -> Vec<(String, String)> {
        state.rows.with_untracked(|rows| {
            rows.iter()
                .map(|row| (row.id.to_string(), row.text.get_untracked()))
                .collect()
        })
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected
            .iter()
            .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
            .collect()
    }

    #[test]
    fn changes_apply_once_and_in_order() {
        assert_eq!(order(4, 5), Order::Next);
        assert_eq!(order(4, 4), Order::Seen);
        assert_eq!(order(4, 0), Order::Seen);
        assert_eq!(order(4, 6), Order::Gap);

        let state = open(vec![said("a", 1, "")]);
        assert_eq!(state.apply(10, append("a", "no")), Applied::Ignored);
        assert_eq!(state.apply(11, append("a", "yes")), Applied::Flush);
        assert_eq!(state.apply(13, append("a", "no")), Applied::Resync);
        state.flush(false);
        assert_eq!(shown(&state), pairs(&[("a", "yes")]));
    }

    #[test]
    fn nothing_applies_before_the_first_snapshot_or_during_a_sync() {
        let state = ThreadState::new("t".into());
        assert_eq!(state.apply(1, append("a", "x")), Applied::Ignored);
        state.snapshot(view(3, vec![said("a", 1, "x")], false));
        assert!(state.start_sync());
        assert!(!state.start_sync(), "one snapshot at a time");
        assert_eq!(state.apply(4, append("a", "lost")), Applied::Ignored);
        // The snapshot already holds change 4.
        state.snapshot(view(4, vec![said("a", 1, "xy")], false));
        assert_eq!(state.apply(5, append("a", "z")), Applied::Flush);
        state.flush(false);
        assert_eq!(shown(&state), pairs(&[("a", "xyz")]));
    }

    #[test]
    fn appended_text_waits_for_one_flush() {
        let state = open(vec![said("a", 1, "é"), said("b", 2, "")]);
        assert_eq!(state.apply(11, append("a", "🦀")), Applied::Flush);
        assert_eq!(state.apply(12, append("a", "!")), Applied::Done);
        assert_eq!(state.apply(13, append("b", "b")), Applied::Done);
        assert_eq!(shown(&state), pairs(&[("a", "é"), ("b", "")]));
        state.flush(false);
        assert_eq!(shown(&state), pairs(&[("a", "é🦀!"), ("b", "b")]));
        state.flush(false);
        assert_eq!(shown(&state), pairs(&[("a", "é🦀!"), ("b", "b")]));
        assert_eq!(state.apply(14, append("a", "?")), Applied::Flush);
    }

    #[test]
    fn a_whole_item_replaces_unflushed_text() {
        let state = open(vec![said("a", 1, "one")]);
        let _ = state.apply(11, append("a", " two"));
        let mut done = said("a", 1, "one two three");
        done.body = ItemBody::Assistant {
            text: "one two three".into(),
            streaming: false,
        };
        assert_eq!(
            state.apply(12, ThreadChange::Item { item: done }),
            Applied::Done
        );
        state.flush(false);
        assert_eq!(shown(&state), pairs(&[("a", "one two three")]));
        let body = state.row(&"a".into()).unwrap().body.get_untracked();
        assert_eq!(
            body,
            ItemBody::Assistant {
                text: String::new(),
                streaming: false
            }
        );
    }

    #[test]
    fn text_for_an_unknown_row_asks_for_a_snapshot() {
        let state = open(vec![]);
        assert_eq!(state.apply(11, append("ghost", "x")), Applied::Resync);
    }

    #[test]
    fn rows_stay_sorted_and_keep_their_identity() {
        let state = open(vec![said("a", 10, "a"), said("c", 30, "c")]);
        let kept = state.row(&"a".into()).unwrap();
        for (seq, item) in [(11, said("b", 20, "b")), (12, said("a", 10, "A"))] {
            state.apply(seq, ThreadChange::Item { item });
        }
        assert_eq!(shown(&state), pairs(&[("a", "A"), ("b", "b"), ("c", "c")]));
        assert!(Arc::ptr_eq(&kept, &state.row(&"a".into()).unwrap()));
        // A row that moves becomes a new row.
        state.apply(
            13,
            ThreadChange::Item {
                item: said("a", 40, "A"),
            },
        );
        assert_eq!(shown(&state), pairs(&[("b", "b"), ("c", "c"), ("a", "A")]));
    }

    #[test]
    fn removed_rows_and_turns_go_away_with_their_text() {
        let state = open(vec![said("a", 1, "a"), said("b", 2, "b")]);
        let _ = state.apply(11, append("b", "x"));
        state.apply(
            12,
            ThreadChange::ItemsRemoved {
                ids: vec!["b".into()],
            },
        );
        state.apply(
            13,
            ThreadChange::TurnsRemoved {
                ids: vec!["u1".into()],
            },
        );
        state.flush(false);
        assert_eq!(shown(&state), pairs(&[("a", "a")]));
        assert!(state.turns.get_untracked().is_empty());
    }

    #[test]
    fn turns_requests_and_queue_replace_by_id() {
        let state = open(vec![]);
        state.apply(
            11,
            ThreadChange::Turn {
                turn: turn("u3", 3),
            },
        );
        state.apply(
            12,
            ThreadChange::Turn {
                turn: turn("u2", 2),
            },
        );
        let mut done = turn("u3", 3);
        done.status = TurnStatus::Completed;
        state.apply(13, ThreadChange::Turn { turn: done });
        let ids: Vec<_> = state
            .turns
            .with_untracked(|turns| turns.iter().map(|t| (t.id.to_string(), t.status)).collect());
        assert_eq!(
            ids,
            [
                ("u1".to_owned(), TurnStatus::Running),
                ("u2".to_owned(), TurnStatus::Running),
                ("u3".to_owned(), TurnStatus::Completed)
            ]
        );
        let request = Request {
            id: "r".into(),
            thread_id: "t".into(),
            turn_id: "u1".into(),
            item_id: None,
            created_at: 0,
            body: RequestBody::Plan {
                markdown: "x".into(),
            },
        };
        for seq in [14, 15] {
            state.apply(
                seq,
                ThreadChange::Request {
                    request: request.clone(),
                },
            );
        }
        assert_eq!(state.requests.with_untracked(Vec::len), 1);
        for seq in [16, 17] {
            state.apply(seq, ThreadChange::RequestClosed { id: "r".into() });
        }
        assert_eq!(state.requests.with_untracked(Vec::len), 0);
    }

    #[test]
    fn snapshots_keep_older_pages_only_when_they_connect() {
        let state = ThreadState::new("t".into());
        state.snapshot(view(1, vec![said("c", 3, "c"), said("d", 4, "d")], true));
        state.prepend(ItemPage {
            items: vec![said("a", 1, "a"), said("b", 2, "b"), said("c", 3, "dup")],
            has_older: false,
        });
        assert_eq!(
            shown(&state),
            pairs(&[("a", "a"), ("b", "b"), ("c", "c"), ("d", "d")])
        );
        assert!(!state.has_older.get_untracked());

        let kept = state.row(&"d".into()).unwrap();
        state.snapshot(view(9, vec![said("d", 4, "D"), said("e", 5, "e")], true));
        assert_eq!(
            shown(&state),
            pairs(&[("a", "a"), ("b", "b"), ("c", "c"), ("d", "D"), ("e", "e")])
        );
        assert!(Arc::ptr_eq(&kept, &state.row(&"d".into()).unwrap()));
        assert!(!state.has_older.get_untracked());

        // More than a page was missed: what we had no longer connects.
        state.snapshot(view(99, vec![said("y", 80, "y")], true));
        assert_eq!(shown(&state), pairs(&[("y", "y")]));
        assert!(state.has_older.get_untracked());
        assert!(state.row(&"a".into()).is_none());
    }

    #[test]
    fn pages_of_reverted_turns_are_dropped() {
        let state = ThreadState::new("t".into());
        state.snapshot(view(1, vec![said("c", 3, "c")], true));
        let mut gone = said("b", 2, "b");
        gone.turn_id = Some("reverted".into());
        state.prepend(ItemPage {
            items: vec![said("a", 1, "a"), gone],
            has_older: true,
        });
        assert_eq!(shown(&state), pairs(&[("a", "a"), ("c", "c")]));
        assert!(state.has_older.get_untracked());
    }

    #[test]
    fn a_failed_sync_hides_a_conversation_only_when_it_is_gone() {
        let lost = RpcError::new(ErrorCode::External, "offline");
        let state = open(vec![said("a", 1, "a")]);
        state.start_sync();
        state.fail_sync(lost.clone());
        assert_eq!(state.phase.get_untracked(), Phase::Ready);
        let gone = RpcError::new(ErrorCode::NotFound, "deleted");
        state.fail_sync(gone.clone());
        assert_eq!(state.phase.get_untracked(), Phase::Failed(gone));
        let empty = ThreadState::new("t".into());
        empty.fail_sync(lost.clone());
        assert_eq!(empty.phase.get_untracked(), Phase::Failed(lost));
    }
}

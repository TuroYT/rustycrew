//! What every part of an open conversation can reach.

use super::arrange::{Head, Part};
use super::scroll::Scroller;
use crate::app::{App, use_app};
use crate::panel::Surface;
use crate::panel::lazy::Lazy;
use crate::state::open::Memory;
use crate::state::put;
use crate::state::thread::{Row, ThreadState};
use leptos::prelude::*;
use rustycrew_proto::*;
use std::collections::HashMap;
use std::sync::Arc;

type Rows = ArcRwSignal<Vec<Arc<Row>>>;

/// A piece of the conversation as displayed. What changes in it while it is on screen is in
/// signals: the list only changes when pieces come and go.
#[derive(Clone, Debug)]
pub enum Shown {
    Row(Arc<Row>),
    Work {
        rows: Rows,
        live: ArcRwSignal<bool>,
    },
    Agents(Rows),
    Head(ArcRwSignal<Head>),
    Thinking(ArcRwSignal<usize>),
    Failure(TurnId),
    Footer {
        turn: TurnId,
        reply: Option<Arc<Row>>,
        apart: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Block {
    /// Names it for as long as it is there, across openings of the thread too.
    pub key: String,
    /// Never lower than that of the block before.
    pub ordinal: i64,
    pub shown: Shown,
}

/// The name of the block of a row, when it has one of its own.
pub fn row_key(row: &Row) -> String {
    format!("row {} {}", row.id, row.ordinal)
}

impl Block {
    /// The class that tells the space under it.
    pub fn class(&self) -> &'static str {
        match &self.shown {
            Shown::Row(row) => row.body.with_untracked(|body| match body {
                ItemBody::User { .. } => "part part-said",
                ItemBody::Assistant { .. } => "part part-answer",
                ItemBody::Todo { .. } => "part part-work",
                ItemBody::Plan { .. } => "part part-plan",
                _ => "part part-event",
            }),
            Shown::Work { .. } | Shown::Agents(_) => "part part-work",
            Shown::Head(_) => "part part-head",
            Shown::Thinking(_) => "part part-work part-thinking",
            Shown::Failure(_) => "part part-event",
            Shown::Footer { .. } => "part part-footer",
        }
    }
}

/// Turns positions into blocks. Those already on screen keep their signals, so that a new
/// call adds a line instead of drawing the group again.
pub fn blocks(parts: Vec<Part>, rows: &[Arc<Row>], before: &[Block]) -> Vec<Block> {
    let known: HashMap<&str, &Shown> = before
        .iter()
        .map(|block| (block.key.as_str(), &block.shown))
        .collect();
    let group =
        |at: Vec<usize>| -> Vec<Arc<Row>> { at.iter().map(|at| rows[*at].clone()).collect() };
    let mut last = i64::MIN;
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let mut place = |rows: &[Arc<Row>]| {
            let first = rows.first().map_or(last, |row| row.ordinal);
            last = last.max(first);
            last
        };
        let named = |what: &str, rows: &[Arc<Row>]| {
            rows.first().map_or_else(
                || what.to_owned(),
                |row| format!("{what} {} {}", row.id, row.ordinal),
            )
        };
        let (key, ordinal, shown) = match part {
            Part::Row(at) => {
                let row = &rows[at..=at];
                (row_key(&row[0]), place(row), Shown::Row(row[0].clone()))
            }
            Part::Work { rows: at, live } => {
                let rows = group(at);
                let (key, ordinal) = (named("work", &rows), place(&rows));
                let shown = match known.get(key.as_str()) {
                    Some(Shown::Work {
                        rows: shown,
                        live: was,
                    }) => {
                        replace(shown, rows);
                        put(was, live);
                        Shown::Work {
                            rows: shown.clone(),
                            live: was.clone(),
                        }
                    }
                    _ => Shown::Work {
                        rows: ArcRwSignal::new(rows),
                        live: ArcRwSignal::new(live),
                    },
                };
                (key, ordinal, shown)
            }
            Part::Agents(at) => {
                let rows = group(at);
                let (key, ordinal) = (named("agents", &rows), place(&rows));
                let shown = match known.get(key.as_str()) {
                    Some(Shown::Agents(shown)) => {
                        replace(shown, rows);
                        Shown::Agents(shown.clone())
                    }
                    _ => Shown::Agents(ArcRwSignal::new(rows)),
                };
                (key, ordinal, shown)
            }
            Part::Head(head) => {
                let key = head.key.clone();
                let shown = match known.get(key.as_str()) {
                    Some(Shown::Head(shown)) => {
                        put(shown, head);
                        Shown::Head(shown.clone())
                    }
                    _ => Shown::Head(ArcRwSignal::new(head)),
                };
                (key, place(&[]), shown)
            }
            Part::Thinking(agents) => {
                let shown = match known.get("thinking") {
                    Some(Shown::Thinking(shown)) => {
                        put(shown, agents);
                        Shown::Thinking(shown.clone())
                    }
                    _ => Shown::Thinking(ArcRwSignal::new(agents)),
                };
                ("thinking".to_owned(), place(&[]), shown)
            }
            Part::Failure(turn) => (format!("failure {turn}"), place(&[]), Shown::Failure(turn)),
            Part::Footer { turn, reply, apart } => {
                let reply = reply.map(|at| rows[at].clone());
                let of = reply.as_ref().map(|row| row.id.to_string());
                let key = format!("footer {turn} {} {apart}", of.unwrap_or_default());
                (key, place(&[]), Shown::Footer { turn, reply, apart })
            }
        };
        out.push(Block {
            key,
            ordinal,
            shown,
        });
    }
    out
}

/// Writes the rows of a group, unless they are the same.
fn replace(shown: &Rows, rows: Vec<Arc<Row>>) {
    let same = shown.with_untracked(|shown| {
        shown.len() == rows.len() && shown.iter().zip(&rows).all(|(a, b)| Arc::ptr_eq(a, b))
    });
    if !same {
        shown.set(rows);
    }
}

pub fn same_blocks(a: &[Block], b: &[Block]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.key == b.key)
}

#[derive(Clone, Copy)]
pub struct Chat {
    pub app: App,
    state: StoredValue<ThreadState>,
    memory: StoredValue<Memory>,
    pub thread: Memo<Option<Thread>>,
    pub turns: RwSignal<Vec<Turn>>,
    pub scroller: Scroller,
    /// Tells the parts that they are near the visible ones.
    pub lazy: Lazy,
    /// Notified when parts were drawn.
    pub drawn: Trigger,
    children: StoredValue<HashMap<ItemId, ArcRwSignal<Vec<Block>>>>,
    /// Going back to before a message: nothing else may start meanwhile.
    pub rewinding: RwSignal<bool>,
}

impl Chat {
    /// Makes the conversation available to the components below the calling one.
    pub fn provide(state: ThreadState) -> Self {
        let app = use_app();
        let id = state.id.clone();
        let memory = app.open.memory(&id);
        let scroller = Scroller::new(memory.clone());
        let chat = Self {
            app,
            thread: Memo::new(move |_| app.shell.thread(&id)),
            turns: RwSignal::from(state.turns.clone()),
            state: StoredValue::new(state),
            scroller,
            lazy: scroller.lazy,
            drawn: Trigger::new(),
            memory: StoredValue::new(memory),
            children: StoredValue::default(),
            rewinding: RwSignal::new(false),
        };
        provide_context(chat);
        chat
    }

    /// # Panics
    /// Outside of a conversation.
    pub fn expect() -> Self {
        expect_context()
    }

    pub fn state(&self) -> ThreadState {
        self.state.get_value()
    }

    pub fn memory(&self) -> Memory {
        self.memory.get_value()
    }

    pub fn id(&self) -> ThreadId {
        self.state.with_value(|state| state.id.clone())
    }

    pub fn status(&self) -> ThreadStatus {
        self.thread
            .with(|thread| thread.as_ref().map_or(ThreadStatus::Idle, |t| t.status))
    }

    /// Whether this device may act and the thread accepts it. Tracked.
    pub fn can_act(&self) -> bool {
        let open = self
            .thread
            .with(|thread| thread.as_ref().is_some_and(|t| t.archived_at.is_none()));
        open && self.app.shell.full_access()
    }

    /// The name of the agent, as in `Claude Code`. Tracked.
    pub fn agent_name(&self) -> String {
        self.thread
            .get()
            .and_then(|thread| self.app.shell.agent(&thread.config.agent))
            .map_or_else(|| "The agent".to_owned(), |agent| agent.name)
    }

    /// Tracked.
    pub fn turn(&self, id: &TurnId) -> Option<Turn> {
        self.turns
            .with(|turns| turns.iter().find(|turn| turn.id == *id).cloned())
    }

    /// Whether `key` is unfolded, and how to change it. `default` holds until the reader
    /// decides. The decision outlives the row, which may scroll away, and the view.
    pub fn fold(&self, key: &str, default: impl Into<Signal<bool>>) -> FoldState {
        let chosen = self.memory.with_value(|memory| memory.fold(key.to_owned()));
        let (default, chosen) = (default.into(), RwSignal::from(chosen));
        FoldState {
            open: Memo::new(move |_| chosen.get().unwrap_or_else(|| default.get())),
            chosen,
            scroller: self.scroller,
        }
    }

    /// Folds or unfolds the work of a turn.
    pub fn fold_turn(&self, key: &str, open: bool) {
        self.scroller.hold();
        self.memory.with_value(|memory| {
            memory.turns.update(|turns| {
                turns.insert(key.to_owned(), open);
            });
        });
    }

    /// The rows of a subagent, by the call that started it.
    pub fn children(&self, call: &ItemId) -> ArcRwSignal<Vec<Block>> {
        self.children
            .try_update_value(|children| children.entry(call.clone()).or_default().clone())
            .unwrap_or_default()
    }

    /// Lays out the rows of the subagents. Those that lost all theirs become empty.
    pub fn set_children(&self, mut layout: HashMap<ItemId, Vec<Part>>, rows: &[Arc<Row>]) {
        let known: Vec<ItemId> = self
            .children
            .with_value(|children| children.keys().cloned().collect());
        for id in known {
            layout.entry(id).or_default();
        }
        for (id, parts) in layout {
            let shown = self.children(&id);
            let next = shown.with_untracked(|before| blocks(parts, rows, before));
            let same = shown.with_untracked(|before| same_blocks(before, &next));
            if !same {
                shown.set(next);
            }
        }
    }

    /// Opens a file of the workspace in the panel.
    pub fn open_file(&self, path: &str, line: Option<u32>) {
        crate::panel::open(
            self.app,
            Surface::File {
                path: path.into(),
                line,
            },
        );
    }
}

#[derive(Clone, Copy)]
pub struct FoldState {
    pub open: Memo<bool>,
    chosen: RwSignal<Option<bool>>,
    scroller: Scroller,
}

impl FoldState {
    pub fn toggle(self) {
        self.scroller.hold();
        self.chosen.set(Some(!self.open.get_untracked()));
    }

    /// For `aria-expanded`.
    pub fn expanded(self) -> &'static str {
        if self.open.get() { "true" } else { "false" }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::state::thread::ThreadState;

    pub fn rows(count: i64) -> Vec<Arc<Row>> {
        let state = ThreadState::new("t".into());
        let items = (1..=count)
            .map(|ordinal| Item {
                id: format!("i{ordinal}").into(),
                turn_id: None,
                parent_id: None,
                ordinal,
                created_at: 0,
                ended_at: None,
                body: ItemBody::Reasoning {
                    text: String::new(),
                    streaming: false,
                },
            })
            .collect();
        state.snapshot(ThreadView {
            thread: crate::state::sidebar::tests::thread("t", "p"),
            seq: 1,
            turns: Vec::new(),
            items,
            has_older: false,
            requests: Vec::new(),
            queue: Vec::new(),
            crew: Crew::default(),
        });
        state.rows.get_untracked()
    }

    fn work(rows: Vec<usize>, live: bool) -> Vec<Part> {
        vec![Part::Work { rows, live }]
    }

    #[test]
    fn a_growing_group_keeps_its_signals() {
        let rows = rows(3);
        let first = blocks(work(vec![0, 1], true), &rows, &[]);
        let second = blocks(work(vec![0, 1, 2], false), &rows, &first);
        assert!(same_blocks(&first, &second));
        let Shown::Work { rows: shown, live } = &first[0].shown else {
            panic!("a group");
        };
        assert_eq!(shown.with_untracked(Vec::len), 3);
        assert!(!live.get_untracked());
        // Another first row is another group.
        let third = blocks(work(vec![1, 2], false), &rows, &second);
        assert!(!same_blocks(&second, &third));
    }

    #[test]
    fn places_never_go_down() {
        let rows = rows(3);
        let parts = vec![
            Part::Thinking(0),
            Part::Row(1),
            Part::Failure("a".into()),
            // A message not read yet comes after what followed it.
            Part::Row(0),
            Part::Row(2),
        ];
        let ordinals: Vec<i64> = blocks(parts, &rows, &[])
            .iter()
            .map(|block| block.ordinal)
            .collect();
        assert_eq!(ordinals, [i64::MIN, 2, 2, 2, 3]);
    }
}

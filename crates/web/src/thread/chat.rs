//! What every part of an open conversation can reach.

use super::groups::Part;
use super::scroll::Scroller;
use crate::app::{App, use_app};
use crate::panel::Surface;
use crate::state::thread::{Row, ThreadState};
use leptos::prelude::*;
use rustycrew_proto::*;
use std::collections::HashMap;
use std::sync::Arc;

/// A piece of the conversation as displayed.
#[derive(Clone, Debug)]
pub enum Block {
    Row(Arc<Row>),
    Work {
        /// Its first row.
        id: ItemId,
        ordinal: i64,
        rows: ArcRwSignal<Vec<Arc<Row>>>,
    },
    TurnEnd {
        turn: TurnId,
        ordinal: i64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Row(ItemId, i64),
    Work(ItemId, i64),
    TurnEnd(TurnId),
}

impl Block {
    pub fn key(&self) -> Key {
        match self {
            Self::Row(row) => Key::Row(row.id.clone(), row.ordinal),
            Self::Work { id, ordinal, .. } => Key::Work(id.clone(), *ordinal),
            Self::TurnEnd { turn, .. } => Key::TurnEnd(turn.clone()),
        }
    }

    pub fn ordinal(&self) -> i64 {
        match self {
            Self::Row(row) => row.ordinal,
            Self::Work { ordinal, .. } | Self::TurnEnd { ordinal, .. } => *ordinal,
        }
    }
}

/// Turns positions into blocks. Groups already on screen keep their signal, so that a new
/// call adds a line instead of drawing the group again.
pub fn blocks(parts: Vec<Part>, rows: &[Arc<Row>], before: &[Block]) -> Vec<Block> {
    let known: HashMap<Key, &ArcRwSignal<Vec<Arc<Row>>>> = before
        .iter()
        .filter_map(|block| match block {
            Block::Work { rows, .. } => Some((block.key(), rows)),
            _ => None,
        })
        .collect();
    let mut ordinal = i64::MIN;
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let block = match part {
            Part::Row(at) => Block::Row(rows[at].clone()),
            Part::TurnEnd(turn) => Block::TurnEnd { turn, ordinal },
            Part::Work(group) => {
                let group: Vec<Arc<Row>> = group.into_iter().map(|at| rows[at].clone()).collect();
                let Some(first) = group.first() else { continue };
                let (id, ordinal) = (first.id.clone(), first.ordinal);
                let shown = known.get(&Key::Work(id.clone(), ordinal));
                let rows = match shown {
                    Some(&shown) => {
                        let same = shown.with_untracked(|shown| {
                            shown.len() == group.len()
                                && shown.iter().zip(&group).all(|(a, b)| Arc::ptr_eq(a, b))
                        });
                        if !same {
                            shown.set(group);
                        }
                        shown.clone()
                    }
                    None => ArcRwSignal::new(group),
                };
                Block::Work { id, ordinal, rows }
            }
        };
        ordinal = ordinal.max(block.ordinal());
        out.push(block);
    }
    out
}

/// Whether something is unfolded: `None` until the reader decides.
type Fold = ArcRwSignal<Option<bool>>;

#[derive(Clone, Copy)]
pub struct Chat {
    pub app: App,
    state: StoredValue<ThreadState>,
    pub thread: Memo<Option<Thread>>,
    pub turns: RwSignal<Vec<Turn>>,
    pub scroller: Scroller,
    folds: StoredValue<HashMap<String, Fold>>,
    children: StoredValue<HashMap<ItemId, ArcRwSignal<Vec<Block>>>>,
}

impl Chat {
    /// Makes the conversation available to the components below the calling one.
    pub fn provide(state: ThreadState) -> Self {
        let app = use_app();
        let id = state.id.clone();
        let chat = Self {
            app,
            thread: Memo::new(move |_| app.shell.thread(&id)),
            turns: RwSignal::from(state.turns.clone()),
            state: StoredValue::new(state),
            scroller: Scroller::new(),
            folds: StoredValue::default(),
            children: StoredValue::default(),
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

    /// Whether `key` is unfolded, and how to change it. `default` holds until the reader
    /// decides. The decision outlives the row, which may scroll away.
    pub fn fold(&self, key: String, default: impl Into<Signal<bool>>) -> FoldState {
        let chosen = self
            .folds
            .try_update_value(|folds| folds.entry(key).or_default().clone())
            .unwrap_or_default();
        let (default, chosen) = (default.into(), RwSignal::from(chosen));
        FoldState {
            open: Memo::new(move |_| chosen.get().unwrap_or_else(|| default.get())),
            chosen,
            scroller: self.scroller,
        }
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

pub fn same_blocks(a: &[Block], b: &[Block]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.key() == b.key())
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
mod tests {
    use super::*;
    use crate::state::thread::ThreadState;

    fn rows(count: i64) -> Vec<Arc<Row>> {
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
        });
        state.rows.get_untracked()
    }

    #[test]
    fn a_growing_group_keeps_its_signal() {
        let rows = rows(3);
        let first = blocks(vec![Part::Work(vec![0, 1])], &rows, &[]);
        let second = blocks(vec![Part::Work(vec![0, 1, 2])], &rows, &first);
        assert!(same_blocks(&first, &second));
        let Block::Work { rows: shown, .. } = &first[0] else {
            panic!("a group");
        };
        assert_eq!(shown.with_untracked(Vec::len), 3);
        // Another first row is another group.
        let third = blocks(vec![Part::Work(vec![1, 2])], &rows, &second);
        assert!(!same_blocks(&second, &third));
    }

    #[test]
    fn a_turn_ends_where_its_last_row_is() {
        let rows = rows(2);
        let parts = vec![
            Part::TurnEnd("silent".into()),
            Part::Row(0),
            Part::TurnEnd("a".into()),
            Part::Work(vec![1]),
        ];
        let ordinals: Vec<i64> = blocks(parts, &rows, &[])
            .iter()
            .map(Block::ordinal)
            .collect();
        assert_eq!(ordinals, [i64::MIN, 1, 1, 2]);
    }
}

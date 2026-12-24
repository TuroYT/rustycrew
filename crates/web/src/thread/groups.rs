//! How rows are laid out: consecutive tool calls fold together, subagents keep their own
//! rows, and each turn ends with its footer.

use crate::prefs::ToolCalls;
use rustycrew_proto::*;
use std::collections::{HashMap, HashSet};

/// What a row shows, without its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    User,
    Assistant,
    Reasoning,
    Tool(ToolStatus),
    Todo,
    Plan,
    Notice,
    Compacted,
    Answered,
    Setup,
}

impl Kind {
    pub fn of(body: &ItemBody) -> Self {
        match body {
            ItemBody::User { .. } => Self::User,
            ItemBody::Assistant { .. } => Self::Assistant,
            ItemBody::Reasoning { .. } => Self::Reasoning,
            ItemBody::Tool(call) => Self::Tool(call.status),
            ItemBody::Todo { .. } => Self::Todo,
            ItemBody::Plan { .. } => Self::Plan,
            ItemBody::Notice { .. } => Self::Notice,
            ItemBody::Compacted { .. } => Self::Compacted,
            ItemBody::Answered { .. } => Self::Answered,
            ItemBody::Setup { .. } => Self::Setup,
        }
    }

    fn shown(self, display: ToolCalls) -> bool {
        match (self, display) {
            (Self::Tool(_), ToolCalls::Hidden) => false,
            (Self::Tool(status), ToolCalls::Failures) => {
                matches!(status, ToolStatus::Running | ToolStatus::Failed)
            }
            _ => true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub turn: Option<TurnId>,
    pub parent: Option<ItemId>,
    pub kind: Kind,
}

/// A piece of the conversation. Numbers are positions among the rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Row(usize),
    /// Tool calls in a row, and the thoughts between them.
    Work(Vec<usize>),
    /// After the last row of a turn.
    TurnEnd(TurnId),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Arrangement {
    pub parts: Vec<Part>,
    /// Rows of each subagent, by the call that started it.
    pub children: HashMap<ItemId, Vec<Part>>,
}

/// Collects rows, folding what belongs together.
#[derive(Default)]
struct Parts {
    done: Vec<Part>,
    work: Vec<usize>,
    has_tool: bool,
}

impl Parts {
    fn add(&mut self, at: usize, kind: Kind) {
        match kind {
            Kind::Tool(_) => {
                self.work.push(at);
                self.has_tool = true;
            }
            Kind::Reasoning => self.work.push(at),
            _ => {
                self.settle();
                self.done.push(Part::Row(at));
            }
        }
    }

    fn settle(&mut self) {
        let work = std::mem::take(&mut self.work);
        if std::mem::take(&mut self.has_tool) {
            self.done.push(Part::Work(work));
        } else {
            self.done.extend(work.into_iter().map(Part::Row));
        }
    }

    fn finish(mut self) -> Vec<Part> {
        self.settle();
        self.done
    }
}

/// Lays out the rows. `turns` are oldest first. Rows of a subagent whose call is not
/// loaded are left out: they would look like the main agent's.
pub fn arrange(entries: &[Entry], turns: &[TurnId], display: ToolCalls) -> Arrangement {
    let mut last_of: HashMap<&TurnId, usize> = HashMap::new();
    for (at, entry) in entries.iter().enumerate() {
        if let Some(turn) = entry.turn.as_ref().filter(|_| entry.parent.is_none()) {
            last_of.insert(turn, at);
        }
    }
    let mut top = Parts::default();
    let mut children: HashMap<ItemId, Parts> = HashMap::new();
    for (at, entry) in entries.iter().enumerate() {
        if entry.kind.shown(display) {
            match &entry.parent {
                None => top.add(at, entry.kind),
                Some(parent) => children
                    .entry(parent.clone())
                    .or_default()
                    .add(at, entry.kind),
            }
        }
        let ending = entry
            .turn
            .as_ref()
            .filter(|turn| last_of.get(turn) == Some(&at));
        if let Some(turn) = ending {
            top.settle();
            top.done.push(Part::TurnEnd(turn.clone()));
        }
    }
    top.settle();
    // A turn that failed before its first row still has something to say.
    let seen: HashSet<&TurnId> = last_of.into_keys().collect();
    let newest_seen = turns.iter().rposition(|turn| seen.contains(turn));
    let silent = turns.iter().skip(newest_seen.map_or(0, |at| at + 1));
    top.done.extend(silent.cloned().map(Part::TurnEnd));
    Arrangement {
        parts: top.finish(),
        children: children
            .into_iter()
            .map(|(id, parts)| (id, parts.finish()))
            .collect(),
    }
}

/// What the line of a group needs to know of a call, without its input and patches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deed {
    kind: ToolKind,
    status: ToolStatus,
    /// Files edited.
    files: Vec<String>,
}

impl Deed {
    pub fn of(call: &ToolCall) -> Self {
        let files = match call.kind {
            ToolKind::Edit if call.changes.is_empty() => vec![call.title.clone()],
            ToolKind::Edit => call.changes.iter().map(|c| c.path.clone()).collect(),
            _ => Vec::new(),
        };
        Self {
            kind: call.kind,
            status: call.status,
            files,
        }
    }
}

/// What a group did in one line: `Ran 4 commands, edited 2 files`. Calls still running
/// show on lines of their own and only count when there is nothing else.
pub fn summary(deeds: &[Deed]) -> String {
    let mut counts = [0_usize; 7];
    let mut edited: HashSet<&str> = HashSet::new();
    let (mut failed, mut running) = (0, 0);
    for deed in deeds {
        failed += usize::from(deed.status == ToolStatus::Failed);
        if deed.status == ToolStatus::Running {
            running += 1;
            continue;
        }
        let slot = match deed.kind {
            ToolKind::Command => 0,
            ToolKind::Edit => {
                edited.extend(deed.files.iter().map(String::as_str));
                continue;
            }
            ToolKind::Read => 2,
            ToolKind::Search => 3,
            ToolKind::Web => 4,
            ToolKind::Subagent => 5,
            ToolKind::Mcp | ToolKind::Other => 6,
        };
        counts[slot] += 1;
    }
    counts[1] = edited.len();
    if running == deeds.len() && running > 0 {
        return match running {
            1 => "Running 1 tool".to_owned(),
            n => format!("Running {n} tools"),
        };
    }
    let words: [(&str, &str, &str); 7] = [
        ("ran", "command", "commands"),
        ("edited", "file", "files"),
        ("read", "file", "files"),
        ("searched", "time", "times"),
        ("fetched", "page", "pages"),
        ("ran", "subagent", "subagents"),
        ("used", "tool", "tools"),
    ];
    let mut parts: Vec<String> = counts
        .into_iter()
        .zip(words)
        .filter(|(count, _)| *count > 0)
        .map(|(count, (verb, one, many))| match (verb, count) {
            ("searched", 1) => "searched once".to_owned(),
            (verb, 1) => format!("{verb} 1 {one}"),
            (verb, count) => format!("{verb} {count} {many}"),
        })
        .collect();
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    capitalise(&parts.join(", "))
}

pub fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Rows shown when a conversation opens, and added each time the top is reached.
pub const STEP: usize = 60;

/// The ordinal to show from, `STEP` parts before `floor`, or before the end without one.
pub fn lower(ordinals: &[i64], floor: Option<i64>) -> Option<i64> {
    let first_shown = floor.map_or(ordinals.len(), |floor| {
        ordinals.partition_point(|ordinal| *ordinal < floor)
    });
    ordinals.get(first_shown.saturating_sub(STEP)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DONE: Kind = Kind::Tool(ToolStatus::Completed);
    const FAILED: Kind = Kind::Tool(ToolStatus::Failed);
    const RUNNING: Kind = Kind::Tool(ToolStatus::Running);

    fn entries(list: &[(&str, &str, Kind)]) -> Vec<Entry> {
        list.iter()
            .map(|(turn, parent, kind)| Entry {
                turn: (!turn.is_empty()).then(|| (*turn).into()),
                parent: (!parent.is_empty()).then(|| (*parent).into()),
                kind: *kind,
            })
            .collect()
    }

    fn turns(ids: &[&str]) -> Vec<TurnId> {
        ids.iter().map(|id| (*id).into()).collect()
    }

    fn end(turn: &str) -> Part {
        Part::TurnEnd(turn.into())
    }

    #[test]
    fn calls_and_the_thoughts_between_them_fold() {
        let rows = entries(&[
            ("a", "", Kind::User),
            ("a", "", Kind::Reasoning),
            ("a", "", DONE),
            ("a", "", Kind::Reasoning),
            ("a", "", FAILED),
            ("a", "", Kind::Assistant),
            ("a", "", DONE),
            ("b", "", Kind::User),
            ("b", "", Kind::Reasoning),
        ]);
        let layout = arrange(&rows, &turns(&["a", "b"]), ToolCalls::All);
        assert_eq!(
            layout.parts,
            [
                Part::Row(0),
                Part::Work(vec![1, 2, 3, 4]),
                Part::Row(5),
                Part::Work(vec![6]),
                end("a"),
                Part::Row(7),
                Part::Row(8),
                end("b"),
            ]
        );
    }

    #[test]
    fn the_preference_hides_calls_but_never_the_end_of_a_turn() {
        let rows = entries(&[
            ("a", "", Kind::User),
            ("a", "", DONE),
            ("a", "", FAILED),
            ("a", "", RUNNING),
            ("b", "", DONE),
        ]);
        let turns = turns(&["a", "b"]);
        assert_eq!(
            arrange(&rows, &turns, ToolCalls::Failures).parts,
            [Part::Row(0), Part::Work(vec![2, 3]), end("a"), end("b")]
        );
        assert_eq!(
            arrange(&rows, &turns, ToolCalls::Hidden).parts,
            [Part::Row(0), end("a"), end("b")]
        );
    }

    #[test]
    fn subagents_keep_their_rows() {
        let rows = entries(&[
            ("a", "", RUNNING),
            ("a", "i0", Kind::Assistant),
            ("a", "i0", DONE),
            ("a", "", DONE),
            ("a", "i0", DONE),
            ("a", "gone", Kind::Assistant),
        ]);
        let layout = arrange(&rows, &turns(&["a"]), ToolCalls::All);
        assert_eq!(layout.parts, [Part::Work(vec![0, 3]), end("a")]);
        assert_eq!(
            layout.children[&"i0".into()],
            [Part::Row(1), Part::Work(vec![2, 4])]
        );
    }

    #[test]
    fn turns_without_rows_show_only_after_the_loaded_ones() {
        let rows = entries(&[("b", "", Kind::User), ("", "", Kind::Notice)]);
        let all = turns(&["a", "b", "c"]);
        assert_eq!(
            arrange(&rows, &all, ToolCalls::All).parts,
            [Part::Row(0), end("b"), Part::Row(1), end("c")]
        );
        assert_eq!(
            arrange(&[], &turns(&["a"]), ToolCalls::All).parts,
            [end("a")]
        );
        assert_eq!(arrange(&[], &[], ToolCalls::All), Arrangement::default());
    }

    fn call(kind: ToolKind, title: &str, status: ToolStatus) -> ToolCall {
        ToolCall {
            name: "x".into(),
            kind,
            title: title.into(),
            status,
            input: serde_json::Value::Null,
            output: String::new(),
            output_truncated: false,
            exit_code: None,
            changes: Vec::new(),
            ended_at: None,
            background: false,
            agent: None,
        }
    }

    #[test]
    fn groups_say_what_they_did() {
        use {ToolKind as K, ToolStatus as S};
        let mut change = call(K::Edit, "two files", S::Completed);
        change.changes = ["a.rs", "b.rs"]
            .map(|path| FileChange {
                path: path.into(),
                kind: ChangeKind::Modified,
                patch: None,
            })
            .to_vec();
        let calls = [
            call(K::Edit, "a.rs", S::Completed),
            change,
            call(K::Command, "ls", S::Failed),
            call(K::Command, "ls", S::Completed),
            call(K::Search, "x", S::Completed),
        ];
        let mut deeds: Vec<Deed> = calls.iter().map(Deed::of).collect();
        assert_eq!(
            summary(&deeds),
            "Ran 2 commands, edited 2 files, searched once, 1 failed"
        );
        assert_eq!(summary(&deeds[..1]), "Edited 1 file");
        assert_eq!(summary(&[]), "");
        deeds[2].status = S::Running;
        assert_eq!(
            summary(&deeds),
            "Ran 1 command, edited 2 files, searched once"
        );
        assert_eq!(summary(&deeds[2..3]), "Running 1 tool");
        assert_eq!(capitalise("été"), "Été");
    }

    #[test]
    fn older_rows_show_a_step_at_a_time() {
        let ordinals: Vec<i64> = (0..STEP as i64 * 2 + 1).collect();
        let first = lower(&ordinals, None);
        assert_eq!(first, Some(STEP as i64 + 1));
        assert_eq!(lower(&ordinals, first), Some(1));
        assert_eq!(lower(&ordinals, Some(1)), Some(0));
        assert_eq!(lower(&ordinals, Some(0)), Some(0));
        assert_eq!(lower(&[], None), None);
        assert_eq!(lower(&[5], None), Some(5));
        // Rows with the same place stay together.
        assert_eq!(lower(&[1, 2, 2], Some(2)), Some(1));
    }
}

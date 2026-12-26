//! The agents that the agent of a thread started: subagents called one by one, and workflows,
//! which are runs of many.
//!
//! Everything here is small enough to be sent each time it changes. The whole prompt, the
//! messages and the tool calls of one member come with [`crate::rpc::CrewWorkGet`].

use crate::*;
use serde::{Deserialize, Serialize};

/// Most characters of a prompt or a result in a [`CrewMember`] or a [`CrewRun`].
pub const CREW_PREVIEW_CHARS: usize = 400;
/// Most characters of the words for one action, or for what a member does now.
pub const CREW_LINE_CHARS: usize = 160;
/// The last things a member did that are kept.
pub const CREW_ACTIONS: usize = 6;

/// One run, or one member.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CrewId {
    /// The tool call it comes from: the workflow for a run and its members, its own call for a
    /// subagent. Its rows in the conversation carry this one as their parent.
    pub row: ItemId,
    /// Its number in the run. `None` for a run, and for a subagent called by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrewState {
    /// Waits for a free place among those that work at once.
    #[default]
    Queued,
    Running,
    /// Waits for the user to approve or to answer something.
    Waiting,
    Done,
    Failed,
    /// By the user, or with the agent that started it.
    Stopped,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

impl CrewState {
    /// Nothing more will come from it.
    pub fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Stopped)
    }
}

/// Something a member did, in words such as `Read src/main.rs`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrewAction {
    pub kind: ToolKind,
    pub text: String,
    pub at: Millis,
    /// `None` while it goes on, and where the agent does not tell.
    #[serde(default)]
    pub ended_at: Option<Millis>,
    #[serde(default)]
    pub failed: bool,
}

impl CrewAction {
    /// One that has just begun.
    pub fn new(kind: ToolKind, text: String, at: Millis) -> Self {
        Self {
            kind,
            text,
            at,
            ended_at: None,
            failed: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrewPhase {
    pub index: u32,
    pub title: String,
}

/// A workflow. Its members have the same [`CrewId::row`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrewRun {
    pub row: ItemId,
    pub name: String,
    /// What it is for, in the words of the agent that started it.
    #[serde(default)]
    pub about: Option<String>,
    pub state: CrewState,
    /// In order. More can come while it runs.
    #[serde(default)]
    pub phases: Vec<CrewPhase>,
    pub created_at: Millis,
    #[serde(default)]
    pub ended_at: Option<Millis>,
    /// Of all members together.
    #[serde(default)]
    pub tokens: Option<u64>,
    #[serde(default)]
    pub tool_calls: Option<u32>,
    /// Beginning of what it gave back, or why it failed.
    #[serde(default)]
    pub result: Option<String>,
    /// [`crate::rpc::CrewStop`] works now.
    #[serde(default)]
    pub can_stop: bool,
}

/// One agent at work, or that was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrewMember {
    pub id: CrewId,
    /// The member that called it, by its row. `None` when the agent of the thread did.
    #[serde(default)]
    pub parent: Option<ItemId>,
    /// The [`CrewPhase::index`] it belongs to, for a member of a run.
    #[serde(default)]
    pub phase: Option<u32>,
    pub title: String,
    /// The kind of agent, such as `Explore`.
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    pub state: CrewState,
    /// The request it waits for. Set only while it is [`CrewState::Waiting`].
    #[serde(default)]
    pub request: Option<RequestId>,
    /// 1 the first time. It goes up each time the run tries this member again.
    #[serde(default = "first")]
    pub attempt: u32,
    /// Its answer was taken from an earlier run.
    #[serde(default)]
    pub cached: bool,
    pub created_at: Millis,
    /// When this attempt began to work.
    #[serde(default)]
    pub started_at: Option<Millis>,
    #[serde(default)]
    pub ended_at: Option<Millis>,
    /// What it does right now, in one line.
    #[serde(default)]
    pub now: Option<String>,
    #[serde(default)]
    pub tokens: Option<u64>,
    #[serde(default)]
    pub tool_calls: Option<u32>,
    /// Beginning of what it was asked.
    #[serde(default)]
    pub prompt: Option<String>,
    /// Beginning of what it answered, or why it failed.
    #[serde(default)]
    pub result: Option<String>,
    /// The last [`CREW_ACTIONS`] things it did, oldest first.
    #[serde(default)]
    pub actions: Vec<CrewAction>,
    /// [`crate::rpc::CrewStop`] works now.
    #[serde(default)]
    pub can_stop: bool,
    /// [`crate::rpc::CrewWorkGet`] has something to show.
    #[serde(default)]
    pub can_open: bool,
}

fn first() -> u32 {
    1
}

impl CrewMember {
    pub fn new(id: CrewId, title: impl Into<String>, created_at: Millis) -> Self {
        Self {
            id,
            parent: None,
            phase: None,
            title: title.into(),
            role: None,
            model: None,
            state: CrewState::Queued,
            request: None,
            attempt: first(),
            cached: false,
            created_at,
            started_at: None,
            ended_at: None,
            now: None,
            tokens: None,
            tool_calls: None,
            prompt: None,
            result: None,
            actions: Vec::new(),
            can_stop: false,
            can_open: false,
        }
    }

    /// The subagent behind a row, as far as the row tells. For conversations that were not
    /// followed while they ran.
    pub fn of(item: &Item) -> Option<Self> {
        let ItemBody::Tool(call) = &item.body else {
            return None;
        };
        let agent = call.agent.as_ref().filter(|agent| !agent.run)?;
        let id = CrewId {
            row: item.id.clone(),
            index: None,
        };
        let text = |key: &str| call.input.get(key).and_then(serde_json::Value::as_str);
        Some(Self {
            parent: item.parent_id.clone(),
            role: text("subagent_type").map(|role| line(role, CREW_LINE_CHARS)),
            model: agent.model.clone(),
            state: state_of(call.status)?,
            started_at: Some(item.created_at),
            ended_at: item.ended_at,
            now: agent.progress.clone(),
            tokens: agent.tokens,
            tool_calls: agent.tool_calls,
            prompt: text("prompt").and_then(preview),
            result: preview(&call.output),
            can_open: true,
            ..Self::new(id, agent.title.clone(), item.created_at)
        })
    }

    /// Ends what nobody will report on any more.
    pub fn stop(&mut self, now: Millis) {
        if !self.state.is_over() {
            self.state = CrewState::Stopped;
            self.ended_at.get_or_insert(now);
        }
        self.settle(now);
    }

    /// Nothing goes on in a member that is over.
    pub fn settle(&mut self, now: Millis) {
        self.now = None;
        self.request = None;
        self.can_stop = false;
        for action in &mut self.actions {
            action.ended_at.get_or_insert(now);
        }
    }
}

impl CrewRun {
    pub fn new(row: ItemId, name: impl Into<String>, created_at: Millis) -> Self {
        Self {
            row,
            name: name.into(),
            about: None,
            state: CrewState::Running,
            phases: Vec::new(),
            created_at,
            ended_at: None,
            tokens: None,
            tool_calls: None,
            result: None,
            can_stop: false,
        }
    }

    /// The workflow behind a row, as far as the row tells: not who worked in it.
    pub fn of(item: &Item) -> Option<Self> {
        let ItemBody::Tool(call) = &item.body else {
            return None;
        };
        let agent = call.agent.as_ref().filter(|agent| agent.run)?;
        Some(Self {
            state: state_of(call.status)?,
            ended_at: item.ended_at,
            tokens: agent.tokens,
            tool_calls: agent.tool_calls,
            result: preview(&call.output),
            ..Self::new(item.id.clone(), agent.title.clone(), item.created_at)
        })
    }

    pub fn stop(&mut self, now: Millis) {
        if !self.state.is_over() {
            self.state = CrewState::Stopped;
            self.ended_at.get_or_insert(now);
        }
        self.can_stop = false;
    }
}

/// Everybody that worked in a thread, or a change of some of them: each entry then replaces the
/// one with the same id. Oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crew {
    pub runs: Vec<CrewRun>,
    pub members: Vec<CrewMember>,
}

impl Crew {
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty() && self.members.is_empty()
    }

    pub fn run(&self, row: &ItemId) -> Option<&CrewRun> {
        self.runs.iter().find(|run| run.row == *row)
    }

    pub fn member(&self, id: &CrewId) -> Option<&CrewMember> {
        self.members.iter().find(|member| member.id == *id)
    }

    /// The members of one run, in the order of the run.
    pub fn members_of<'a>(&'a self, row: &'a ItemId) -> impl Iterator<Item = &'a CrewMember> {
        self.members
            .iter()
            .filter(move |member| member.id.index.is_some() && member.id.row == *row)
    }

    /// Takes a change in.
    pub fn apply(&mut self, change: Self) {
        for run in change.runs {
            match self.runs.iter_mut().find(|known| known.row == run.row) {
                Some(known) => *known = run,
                None => {
                    let at = self
                        .runs
                        .partition_point(|known| run_key(known) < run_key(&run));
                    self.runs.insert(at, run);
                }
            }
        }
        for member in change.members {
            match self.members.iter_mut().find(|known| known.id == member.id) {
                Some(known) => *known = member,
                None => {
                    let at = self
                        .members
                        .partition_point(|known| member_key(known) < member_key(&member));
                    self.members.insert(at, member);
                }
            }
        }
    }

    /// The rows are gone, and whoever they started goes with them. Returns whether there was
    /// anybody.
    pub fn forget(&mut self, rows: &[ItemId]) -> bool {
        let before = (self.runs.len(), self.members.len());
        self.runs.retain(|run| !rows.contains(&run.row));
        self.members.retain(|member| !rows.contains(&member.id.row));
        before != (self.runs.len(), self.members.len())
    }
}

/// The members of a run stay together, in its order, whatever the clock said.
fn member_key(member: &CrewMember) -> (Millis, &ItemId, Option<u32>) {
    (member.created_at, &member.id.row, member.id.index)
}

fn run_key(run: &CrewRun) -> (Millis, &ItemId) {
    (run.created_at, &run.row)
}

/// What one member wrote and did.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrewWork {
    /// All it was asked.
    pub prompt: Option<String>,
    /// From the row that was asked for on, oldest first. A row keeps its id and its ordinal.
    /// The parent of a row is the member itself, or a subagent among these rows.
    pub items: Vec<Item>,
    /// Rows before the first one were left out, because there are too many.
    pub cut: bool,
    /// More will come: ask again, from the first row that was not complete.
    pub open: bool,
}

fn state_of(status: ToolStatus) -> Option<CrewState> {
    Some(match status {
        ToolStatus::Running => CrewState::Running,
        ToolStatus::Completed => CrewState::Done,
        ToolStatus::Failed => CrewState::Failed,
        ToolStatus::Cancelled => CrewState::Stopped,
        ToolStatus::Unknown => return None,
    })
}

/// A tool call in plain words, from the title of its row.
pub fn doing(kind: ToolKind, title: &str) -> String {
    let verb = match kind {
        ToolKind::Command => "Run ",
        ToolKind::Edit => "Edit ",
        ToolKind::Read => "Read ",
        ToolKind::Search => "Search ",
        ToolKind::Web => "Look up ",
        ToolKind::Subagent => "Ask an agent: ",
        _ => "",
    };
    line(&format!("{verb}{title}"), CREW_LINE_CHARS)
}

/// Adds an action, which ends the one before, and lets the oldest go.
pub fn remember(actions: &mut Vec<CrewAction>, action: CrewAction) {
    if let Some(last) = actions.last_mut() {
        last.ended_at.get_or_insert(action.at);
    }
    actions.push(action);
    let extra = actions.len().saturating_sub(CREW_ACTIONS);
    actions.drain(..extra);
}

/// Text on one line, cut between characters.
pub fn line(text: &str, chars: usize) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    cut(&words, chars)
}

/// The beginning of a long text. `None` when there is nothing to read in it.
pub fn preview(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| cut(text, CREW_PREVIEW_CHARS))
}

fn cut(text: &str, chars: usize) -> String {
    if text.char_indices().nth(chars).is_none() {
        return text.to_owned();
    }
    let head: String = text.chars().take(chars.saturating_sub(1)).collect();
    format!("{}…", head.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(row: &str, index: Option<u32>, created_at: Millis) -> CrewMember {
        let row = row.into();
        CrewMember::new(CrewId { row, index }, "x", created_at)
    }

    fn ids(crew: &Crew) -> Vec<(&str, Option<u32>)> {
        let ids = crew.members.iter().map(|member| &member.id);
        ids.map(|id| (id.row.as_str(), id.index)).collect()
    }

    #[test]
    fn a_change_replaces_by_id_and_keeps_the_order() {
        let mut crew = Crew::default();
        let change = |members| Crew {
            runs: Vec::new(),
            members,
        };
        crew.apply(change(vec![member("b", Some(2), 5), member("c", None, 9)]));
        crew.apply(change(vec![member("b", Some(1), 5), member("a", None, 1)]));
        let expected = [("a", None), ("b", Some(1)), ("b", Some(2)), ("c", None)];
        assert_eq!(ids(&crew), expected);

        let mut done = member("b", Some(2), 5);
        done.state = CrewState::Done;
        for _ in 0..2 {
            crew.apply(change(vec![done.clone()]));
            assert_eq!(ids(&crew), expected);
            assert_eq!(crew.member(&done.id), Some(&done));
        }
        assert_eq!(crew.members_of(&"b".into()).count(), 2);
        assert!(crew.forget(&["b".into()]) && !crew.forget(&["b".into()]));
        assert_eq!(ids(&crew), [("a", None), ("c", None)]);
    }

    #[test]
    fn texts_are_cut_between_characters() {
        assert_eq!(line(" a\n b ", 3), "a b");
        assert_eq!(line("éééé", 4), "éééé");
        assert_eq!(line("ééééé", 4), "ééé…");
        assert_eq!(preview(" \n"), None);
        let long = "é".repeat(CREW_PREVIEW_CHARS + 1);
        assert_eq!(preview(&long).unwrap().chars().count(), CREW_PREVIEW_CHARS);
        assert_eq!(preview(&long[2..]).as_deref(), Some(&long[2..]));
    }

    #[test]
    fn who_is_left_behind_is_stopped_and_who_was_over_is_not() {
        let mut left = member("a", None, 1);
        left.state = CrewState::Waiting;
        left.now = Some("Run ls".into());
        left.request = Some("r".into());
        left.can_stop = true;
        let mut done = left.clone();
        done.state = CrewState::Done;
        done.ended_at = Some(3);
        for who in [&mut left, &mut done] {
            who.stop(7);
            assert!(who.now.is_none() && who.request.is_none() && !who.can_stop);
        }
        assert_eq!((left.state, left.ended_at), (CrewState::Stopped, Some(7)));
        assert_eq!((done.state, done.ended_at), (CrewState::Done, Some(3)));
    }

    #[test]
    fn a_member_of_a_newer_server_still_reads() {
        let json = r#"{"id":{"row":"a"},"title":"x","state":"dreaming","created_at":1,"mood":2}"#;
        let member: CrewMember = serde_json::from_str(json).unwrap();
        assert_eq!((member.state, member.attempt), (CrewState::Unknown, 1));
    }
}

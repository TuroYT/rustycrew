use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceKind {
    /// Work directly in the project folder.
    #[default]
    Local,
    /// Work in a separate git worktree on its own branch.
    Worktree,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// The picture of an action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionIcon {
    #[default]
    Play,
    Test,
    Lint,
    Configure,
    Build,
    Debug,
}

/// A picture that a newer peer knows and this one does not says nothing.
fn known_icon<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<ActionIcon>, D::Error> {
    let name = Option::<String>::deserialize(from)?;
    let named = |name: String| {
        let name = serde::de::value::StringDeserializer::<D::Error>::new(name);
        ActionIcon::deserialize(name).ok()
    };
    Ok(name.and_then(named))
}

impl ActionIcon {
    pub const ALL: [Self; 6] = [
        Self::Play,
        Self::Test,
        Self::Lint,
        Self::Configure,
        Self::Build,
        Self::Debug,
    ];
}

/// A command the user runs in a project terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAction {
    pub name: String,
    pub command: String,
    /// Also run it when a worktree is created for this project.
    #[serde(default)]
    pub on_worktree: bool,
    /// `None` is the usual picture. From a client it also means that it does not know
    /// pictures: what is stored stays.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "known_icon"
    )]
    pub icon: Option<ActionIcon>,
    /// Keys that run it while its project is open, written as in `mod+shift+t`. From a
    /// client, `None` leaves the stored ones and an empty text removes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    /// Absolute path on the server.
    pub path: String,
    pub is_git: bool,
    pub default_branch: Option<String>,
    /// The folder no longer exists.
    pub missing: bool,
    pub position: i64,
    /// Shown first where projects are listed.
    #[serde(default)]
    pub pinned: bool,
    pub created_at: Millis,
    pub default_config: Option<RunConfig>,
    pub default_workspace: Option<WorkspaceKind>,
    pub actions: Vec<ProjectAction>,
    /// `None` from a client that does not know it: what is stored stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_browser: Option<AgentBrowser>,
    /// Holds the threads that have no project, each in a folder of its own. There is one at
    /// most, and it is not listed among the projects.
    #[serde(default)]
    pub scratch: bool,
}

/// Whether agents may use the browser in a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentBrowser {
    /// As the settings say for all projects.
    General,
    On,
    Off,
    /// From a newer peer. Sent back as it is, with the rest of the project: it changes nothing.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub kind: WorkspaceKind,
    /// Absolute path on the server.
    pub path: String,
    pub branch: Option<String>,
    /// Branch the work started from, used for the "all changes" diff.
    pub base_branch: Option<String>,
    /// A worktree that was there before, made by the user or by another program: it is not ours
    /// to remove.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub borrowed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnStatus {
    Running,
    Completed,
    Interrupted,
    Failed,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    /// The account has no allowance left for now.
    UsageLimit,
    /// Signed out, or refused by the provider.
    Auth,
    /// The provider could not be reached or was overloaded.
    Network,
    /// It was asked to plan and has no planning mode, so nothing was sent to it.
    NoPlanMode,
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnFailure {
    pub class: FailureClass,
    /// When trying again can work, if known.
    #[serde(default)]
    pub retry_at: Option<Millis>,
}

/// Files changed by one turn, measured after it ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Checkpoint {
    Pending,
    Ready {
        files: u32,
        additions: u32,
        deletions: u32,
    },
    /// Not a git project, or the snapshot failed.
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub id: TurnId,
    pub thread_id: ThreadId,
    /// 1-based position in the thread.
    pub ordinal: u32,
    pub status: TurnStatus,
    pub error: Option<String>,
    /// What went wrong, for failures the user can act on or wait out.
    #[serde(default)]
    pub failure: Option<TurnFailure>,
    pub config: RunConfig,
    pub started_at: Millis,
    pub ended_at: Option<Millis>,
    pub usage: Option<TokenUsage>,
    pub checkpoint: Checkpoint,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: AttachmentId,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

impl Attachment {
    pub fn is_image(&self) -> bool {
        matches!(
            self.mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        )
    }
}

/// A note left on a line range of a diff or file, sent along with a message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    /// The commented lines, as shown to the user.
    pub excerpt: String,
    pub text: String,
}

/// What the user writes in the composer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageInput {
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentId>,
    #[serde(default)]
    pub comments: Vec<ReviewComment>,
    /// The agent starts a new session for it and is told nothing of what was said before.
    #[serde(default)]
    pub fresh: bool,
}

impl MessageInput {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.attachments.is_empty() && self.comments.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedMessage {
    pub id: QueuedId,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub comments: Vec<ReviewComment>,
    /// See [`MessageInput::fresh`].
    #[serde(default)]
    pub fresh: bool,
    pub created_at: Millis,
}

impl From<&QueuedMessage> for MessageInput {
    fn from(queued: &QueuedMessage) -> Self {
        Self {
            text: queued.text.clone(),
            attachments: queued.attachments.iter().map(|a| a.id.clone()).collect(),
            comments: queued.comments.clone(),
            fresh: queued.fresh,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Running,
    Completed,
    Failed,
    /// Denied by the user or stopped with the turn.
    Cancelled,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Command,
    Edit,
    Read,
    Search,
    Web,
    Mcp,
    Subagent,
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Other,
}

/// A file touched by an edit tool, as unified diff text when known.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub kind: ChangeKind,
    #[serde(default)]
    pub patch: Option<String>,
}

/// What is known of the agent behind a subagent call. Its prompt is in the call's input, and
/// its rows carry the call as their parent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubagentInfo {
    pub title: String,
    pub model: Option<String>,
    /// Tokens used so far.
    pub tokens: Option<u64>,
    /// What it does right now, in one line.
    pub progress: Option<String>,
    /// Tools it used so far, where the agent counts them.
    pub tool_calls: Option<u32>,
    /// A workflow, which is a run of many agents: see [`CrewRun`].
    pub run: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    /// The agent's own tool name, e.g. `Bash`.
    pub name: String,
    pub kind: ToolKind,
    /// One line for the collapsed row: a command, a path, a query.
    pub title: String,
    pub status: ToolStatus,
    #[serde(default)]
    pub input: serde_json::Value,
    /// Truncated in the middle past the server's limit.
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub output_truncated: bool,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub changes: Vec<FileChange>,
    #[serde(default)]
    pub ended_at: Option<Millis>,
    /// Still running, but the agent goes on without waiting for it, even past the turn's end.
    #[serde(default)]
    pub background: bool,
    /// Set for subagents.
    #[serde(default)]
    pub agent: Option<SubagentInfo>,
}

impl ToolCall {
    /// A call that just started.
    pub fn new(name: impl Into<String>, kind: ToolKind, title: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind,
            title: title.into(),
            status: ToolStatus::Running,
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

    pub fn is_running(&self) -> bool {
        self.status == ToolStatus::Running
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Active,
    Done,
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Pending,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    pub text: String,
    pub status: StepStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Warning,
    Error,
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Info,
}

/// How far a message of the user got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageState {
    /// Sent into a running turn, which has not read it yet.
    Pending,
    /// Sent into a running turn, which has read it.
    Read,
    /// Sent into a running turn, which ended without reading it.
    Cancelled,
    /// It started a turn.
    #[default]
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Sent,
}

impl MessageState {
    /// Sent while the turn was already running.
    pub fn is_steer(self) -> bool {
        self != Self::Sent
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactState {
    Running,
    #[default]
    Done,
    Failed,
    /// The user stopped the turn meanwhile.
    Stopped,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupState {
    Pending,
    Running,
    Done,
    Failed,
    Skipped,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// One stage of preparing a worktree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupStep {
    pub label: String,
    pub state: SetupState,
    #[serde(default)]
    pub started_at: Option<Millis>,
    #[serde(default)]
    pub ended_at: Option<Millis>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemBody {
    User {
        text: String,
        attachments: Vec<Attachment>,
        comments: Vec<ReviewComment>,
        #[serde(default)]
        state: MessageState,
        /// See [`MessageInput::fresh`].
        #[serde(default)]
        fresh: bool,
    },
    Assistant {
        text: String,
        streaming: bool,
    },
    Reasoning {
        text: String,
        streaming: bool,
    },
    Tool(ToolCall),
    /// The agent's running to-do list. One item per turn, updated in place.
    Todo {
        steps: Vec<PlanStep>,
    },
    /// A plan submitted for approval.
    Plan {
        markdown: String,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    /// Questions of the agent, with what the user answered.
    Answered {
        questions: Vec<Question>,
        /// Question id to chosen labels or typed text. Empty when the user skipped them.
        answers: BTreeMap<String, Vec<String>>,
    },
    /// The agent summarises earlier messages to free context.
    Compacted {
        #[serde(default)]
        state: CompactState,
        /// Tokens in the context before and after.
        #[serde(default)]
        before: Option<u64>,
        #[serde(default)]
        after: Option<u64>,
        /// Why it failed.
        #[serde(default)]
        reason: Option<String>,
    },
    /// The worktree is being prepared.
    Setup {
        steps: Vec<SetupStep>,
        /// What the project's own commands print, cut in the middle past the server's limit.
        #[serde(default)]
        output: String,
    },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

impl ItemBody {
    /// The row still changes: text streams, a tool runs, a summary is being written.
    pub fn is_open(&self) -> bool {
        match self {
            Self::Assistant { streaming, .. } | Self::Reasoning { streaming, .. } => *streaming,
            Self::Tool(call) => call.is_running(),
            Self::Compacted { state, .. } => *state == CompactState::Running,
            Self::Setup { steps, .. } => steps
                .iter()
                .any(|step| matches!(step.state, SetupState::Pending | SetupState::Running)),
            _ => false,
        }
    }

    /// The text that [`crate::ThreadChange::Append`] extends.
    pub fn text_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Assistant { text, .. } | Self::Reasoning { text, .. } => Some(text),
            Self::Tool(call) => Some(&mut call.output),
            Self::Setup { output, .. } => Some(output),
            _ => None,
        }
    }

    /// When a row with this body was complete. A row that stays complete keeps its date.
    pub fn ended_at(&self, known: Option<Millis>, now: Millis) -> Option<Millis> {
        if self.is_open() {
            return None;
        }
        match self {
            Self::Tool(call) => call.ended_at.or(known),
            _ => known,
        }
        .or(Some(now))
    }

    fn close(&mut self, now: Millis) {
        match self {
            Self::Assistant { streaming, .. } | Self::Reasoning { streaming, .. } => {
                *streaming = false;
            }
            Self::Tool(call) if call.is_running() => {
                call.status = ToolStatus::Cancelled;
                call.ended_at.get_or_insert(now);
            }
            Self::Compacted { state, .. } if *state == CompactState::Running => {
                *state = CompactState::Stopped;
            }
            Self::Setup { steps, .. } => steps.iter_mut().for_each(|step| match step.state {
                SetupState::Pending => step.state = SetupState::Skipped,
                SetupState::Running => {
                    step.state = SetupState::Failed;
                    step.ended_at = Some(now);
                }
                _ => {}
            }),
            _ => {}
        }
    }
}

impl Item {
    /// Ends a row that nobody will finish.
    pub fn close(&mut self, now: Millis) {
        self.body.close(now);
        self.ended_at = self.body.ended_at(self.ended_at, now);
    }

    /// A message its turn never read, to be queued again. The row then says that it was
    /// cancelled. `None` for every other row.
    pub fn take_back(&mut self) -> Option<QueuedMessage> {
        let ItemBody::User {
            text,
            attachments,
            comments,
            state: state @ MessageState::Pending,
            fresh,
        } = &mut self.body
        else {
            return None;
        };
        *state = MessageState::Cancelled;
        Some(QueuedMessage {
            id: self.id.as_str().into(),
            text: text.clone(),
            attachments: attachments.clone(),
            comments: comments.clone(),
            fresh: *fresh,
            created_at: self.created_at,
        })
    }
}

/// One row of a conversation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: ItemId,
    pub turn_id: Option<TurnId>,
    /// The subagent tool call that produced this item.
    pub parent_id: Option<ItemId>,
    /// Strictly increasing within a thread. Items render in this order.
    pub ordinal: i64,
    pub created_at: Millis,
    /// When the row was complete. `None` while it still changes.
    #[serde(default)]
    pub ended_at: Option<Millis>,
    pub body: ItemBody,
}

/// Everything needed to render an open thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadView {
    pub thread: Thread,
    /// Sequence number of the last change included. See [`crate::ThreadChange`].
    pub seq: u64,
    /// Every turn, oldest first.
    pub turns: Vec<Turn>,
    /// The newest page of items, oldest first.
    pub items: Vec<Item>,
    pub has_older: bool,
    pub requests: Vec<Request>,
    pub queue: Vec<QueuedMessage>,
    /// Every subagent and workflow of the thread, also those of turns that are not in `items`.
    #[serde(default)]
    pub crew: Crew,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_written_by_older_versions_still_read() {
        let read = |json| serde_json::from_str::<ItemBody>(json).unwrap();
        assert_eq!(
            read(r#"{"type":"compacted"}"#),
            ItemBody::Compacted {
                state: CompactState::Done,
                before: None,
                after: None,
                reason: None,
            }
        );
        let call = read(
            r#"{"type":"tool","name":"Bash","kind":"command","title":"ls","status":"completed"}"#,
        );
        assert!(matches!(call, ItemBody::Tool(call) if !call.background && call.agent.is_none()));
        let user = read(r#"{"type":"user","text":"hi","attachments":[],"comments":[]}"#);
        assert!(matches!(
            user,
            ItemBody::User {
                state: MessageState::Sent,
                ..
            }
        ));
    }
}

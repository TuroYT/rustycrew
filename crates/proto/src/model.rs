use crate::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceKind {
    /// Work directly in the project folder.
    #[default]
    Local,
    /// Work in a separate git worktree on its own branch.
    Worktree,
}

/// A command the user runs in a project terminal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAction {
    pub name: String,
    pub command: String,
    /// Also run it when a worktree is created for this project.
    #[serde(default)]
    pub on_worktree: bool,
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
    pub created_at: Millis,
    pub default_config: Option<RunConfig>,
    pub default_workspace: Option<WorkspaceKind>,
    pub actions: Vec<ProjectAction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub kind: WorkspaceKind,
    /// Absolute path on the server.
    pub path: String,
    pub branch: Option<String>,
    /// Branch the work started from, used for the "all changes" diff.
    pub base_branch: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    #[default]
    Idle,
    /// Creating the worktree or launching the agent.
    Starting,
    Running,
    NeedsApproval,
    NeedsAnswer,
    /// The last turn failed.
    Failed,
}

impl ThreadStatus {
    pub fn is_busy(self) -> bool {
        !matches!(self, Self::Idle | Self::Failed)
    }
    pub fn needs_user(self) -> bool {
        matches!(self, Self::NeedsApproval | Self::NeedsAnswer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    Fork,
    /// Started by another thread's agent through the MCP server.
    Delegate,
    Schedule,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadOrigin {
    pub kind: OriginKind,
    pub thread_id: Option<ThreadId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUsage {
    pub used: u64,
    pub window: Option<u64>,
}

/// A conversation, as listed in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    pub id: ThreadId,
    pub project_id: ProjectId,
    pub title: String,
    pub config: RunConfig,
    pub workspace: Workspace,
    pub status: ThreadStatus,
    pub origin: Option<ThreadOrigin>,
    pub pinned: bool,
    /// Done for now. Any new message clears it.
    pub settled_at: Option<Millis>,
    /// Hidden, and refuses messages until restored.
    pub archived_at: Option<Millis>,
    pub unread: bool,
    pub created_at: Millis,
    pub last_activity_at: Millis,
    /// Queued messages wait for the user, e.g. after Stop or a restart.
    pub queue_paused: bool,
    pub pull_request: Option<PullRequest>,
    pub context: Option<ContextUsage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnStatus {
    Running,
    Completed,
    Interrupted,
    Failed,
}

/// Files changed by one turn, measured after it ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Checkpoint {
    /// Not a git project, or the snapshot failed.
    Unavailable,
    Pending,
    Ready {
        files: u32,
        additions: u32,
        deletions: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub id: TurnId,
    pub thread_id: ThreadId,
    /// 1-based position in the thread.
    pub ordinal: u32,
    pub status: TurnStatus,
    pub error: Option<String>,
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
    pub created_at: Millis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Running,
    Completed,
    Failed,
    /// Denied by the user or stopped with the turn.
    Cancelled,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Active,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    pub text: String,
    pub status: StepStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemBody {
    User {
        text: String,
        attachments: Vec<Attachment>,
        comments: Vec<ReviewComment>,
        /// Sent while the turn was already running.
        steered: bool,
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
    /// The agent summarised earlier messages to free context.
    Compacted,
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
}

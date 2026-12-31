use crate::*;
use serde::{Deserialize, Serialize};

/// Sent by the client as a JSON text frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClientFrame {
    /// Chosen by the client, echoed in the reply.
    pub id: u64,
    pub call: rpc::Call,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Invalid,
    NotFound,
    /// The device is read-only.
    Forbidden,
    /// The state changed or does not allow this now.
    Conflict,
    /// The time that the client gave for it had passed, so nothing was done.
    TooLate,
    /// An external program (agent, git, gh) failed.
    External,
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Internal,
}

/// An error whose `message` can be shown to the user as is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: ErrorCode,
    pub message: String,
    /// Refused because nobody vouched for this folder. Ask the person, then call again with its
    /// path as `trust`, see [`ProjectAdd`](crate::rpc::ProjectAdd).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untrusted: Option<UntrustedFolder>,
}

/// A folder that could make programs run once it is a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UntrustedFolder {
    /// Absolute, with every link resolved.
    pub path: String,
    /// The repository that git would use there, when it is outside of the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

impl RpcError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            untrusted: None,
        }
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for RpcError {}

/// Sent by the server as a JSON text frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
// A shell change holds a whole thread. Frames are built once and sent at once: boxing it would
// change every sender and receiver for nothing.
#[allow(clippy::large_enum_variant)]
pub enum ServerFrame {
    /// Always the first frame. Sent again after [`Self::Lagged`]: replace the shell state with it.
    Hello(Box<Hello>),
    Reply {
        id: u64,
        #[serde(flatten)]
        outcome: Outcome,
    },
    Shell {
        change: ShellChange,
    },
    Thread {
        thread_id: ThreadId,
        /// Increases by one per change of this thread. On a gap, subscribe again.
        seq: u64,
        change: ThreadChange,
    },
    Terminal {
        terminal_id: TerminalId,
        event: TerminalEvent,
    },
    /// To a client that watches this tab.
    Browser {
        tab_id: BrowserTabId,
        frame: BrowserFrame,
    },
    /// To the client that dictates.
    Dictation {
        id: DictationId,
        event: DictationEvent,
    },
    /// A push, pull, pull request creation or clone moved on or ended. Sent to every client.
    GitProgress {
        progress: GitProgress,
    },
    /// The client fell too far behind and missed frames. Subscribe again to everything.
    Lagged,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok(serde_json::Value),
    Err(RpcError),
}

/// State shared by every screen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    /// The oldest client this server still works with. See [`crate::version`].
    #[serde(default)]
    pub oldest_client: u32,
    pub server_name: String,
    pub server_version: String,
    /// Changes when the server restarts.
    pub boot_id: String,
    pub home: String,
    pub access: Access,
    pub projects: Vec<Project>,
    /// Every thread that is not archived.
    pub threads: Vec<Thread>,
    pub agents: Vec<AgentInfo>,
    /// Always [`Settings::for_client`].
    pub settings: Settings,
    pub schedules: Vec<Schedule>,
    pub terminals: Vec<TerminalInfo>,
    #[serde(default)]
    pub browser_tabs: Vec<BrowserTab>,
    /// The server has a key of OpenRouter.
    #[serde(default)]
    pub dictation_key: bool,
}

/// Replaces or removes whole entities, so applying one twice is harmless.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum ShellChange {
    Project {
        project: Project,
    },
    ProjectRemoved {
        id: ProjectId,
    },
    /// Also sent for archived threads, with `archived_at` set.
    Thread {
        thread: Thread,
    },
    ThreadRemoved {
        id: ThreadId,
    },
    Agents {
        agents: Vec<AgentInfo>,
    },
    Settings {
        settings: Settings,
    },
    Schedules {
        schedules: Vec<Schedule>,
    },
    Terminal {
        terminal: TerminalInfo,
    },
    TerminalRemoved {
        id: TerminalId,
    },
    BrowserTab {
        tab: BrowserTab,
    },
    BrowserTabRemoved {
        id: BrowserTabId,
    },
    /// A key of OpenRouter was saved or forgotten.
    DictationKey {
        set: bool,
    },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// Sent to clients subscribed to a thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ThreadChange {
    Turn {
        turn: Turn,
    },
    /// Insert, or replace by id.
    Item {
        item: Item,
    },
    /// Append to the text of an assistant or reasoning item, or to the output of a tool or setup.
    Append {
        item_id: ItemId,
        text: String,
    },
    ItemsRemoved {
        ids: Vec<ItemId>,
    },
    TurnsRemoved {
        ids: Vec<TurnId>,
    },
    Request {
        request: Request,
    },
    RequestClosed {
        id: RequestId,
    },
    Queue {
        queue: Vec<QueuedMessage>,
    },
    /// Subagents and workflows that began, moved on or ended, and only those. See
    /// [`Crew::apply`]. Those of removed items go with them.
    Crew {
        crew: Crew,
    },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalInfo {
    pub id: TerminalId,
    pub project_id: ProjectId,
    /// `None` for a terminal opened from the project itself.
    pub thread_id: Option<ThreadId>,
    /// The program in front while one runs, else `Terminal 1`, `Terminal 2`, … in opening
    /// order for the thread. A change arrives as [`ShellChange::Terminal`].
    pub title: String,
    /// A program other than the shell is in front.
    #[serde(default)]
    pub busy: bool,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    /// Set once the shell exited.
    pub exit_code: Option<i32>,
    pub created_at: Millis,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalEvent {
    /// Base64 bytes. `offset` counts every byte since the terminal started.
    Output {
        offset: u64,
        data: String,
    },
    Exited {
        code: i32,
    },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

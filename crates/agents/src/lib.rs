//! Drivers that run coding agents as child processes and translate their
//! protocols into one stream of [`AgentEvent`]s.
//!
//! A driver knows nothing about threads, storage or clients. The server owns
//! one [`Session`] per live thread, sends [`AgentCommand`]s and records events.

pub mod acp;
mod changes;
pub mod claude;
pub mod codex;
mod efforts;
#[cfg(unix)]
mod family;
pub mod history;
pub mod models;
#[cfg_attr(windows, path = "orphans_windows.rs")]
mod orphans;
pub mod probe;
mod process;
pub mod rpc;
mod text;
mod tooling;
pub use claude::output_file;
pub use orphans::{end_orphans, mark};
use rustycrew_proto::*;
use std::{collections::BTreeMap, path::PathBuf};
use tokio::sync::mpsc;
pub use tooling::{Reach, ServerSpec, Tooling};

/// Milliseconds since the Unix epoch.
pub(crate) fn now() -> Millis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| Millis::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

/// How to launch an agent.
#[derive(Clone, Debug)]
pub struct Launch {
    pub driver: Driver,
    /// Executable name or path.
    pub command: String,
    /// Added after the driver's own arguments.
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// RustyCrew's own MCP server, offered to the agent over streamable HTTP.
#[derive(Clone, Debug)]
pub struct McpEndpoint {
    pub url: String,
    pub bearer: String,
}

#[derive(Clone, Debug)]
pub struct SessionSpec {
    pub launch: Launch,
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub tuning: Tuning,
    pub mode: PermissionMode,
    pub plan: bool,
    /// Native conversation id to continue.
    pub resume: Option<String>,
    /// With `resume`: branch the conversation instead of continuing it.
    pub fork: bool,
    pub mcp: Option<McpEndpoint>,
    /// Ignored by the other agents.
    pub extras: ClaudeExtras,
    pub tools: Tooling,
}

/// What the settings of a Claude Code entry turn on each time it starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClaudeExtras {
    /// Connect to the browser of this machine, through the extension of Claude.
    pub chrome: bool,
    /// Write scripts that make several tool calls.
    pub code_mode: bool,
}

/// What a model is asked besides an effort. `None` where it has no such choice, or where it is
/// left to the agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tuning {
    pub fast: Option<bool>,
    pub thinking: Option<bool>,
    pub ultracode: Option<bool>,
    pub service_tier: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptImage {
    pub mime: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Prompt {
    pub text: String,
    pub images: Vec<PromptImage>,
}

#[derive(Clone, Debug)]
pub enum AgentCommand {
    /// Starts a turn, or steers the running one when the driver supports it.
    Prompt(Prompt),
    /// Asks the agent to stop. `TurnEnded` follows with `Interrupted`.
    Interrupt,
    Respond {
        request_id: String,
        answer: RequestAnswer,
    },
    /// Stops the background work of a row: a subagent or a workflow. The rest goes on.
    StopTask { key: String },
    /// Applied live when possible, otherwise from the next prompt.
    Configure {
        model: Option<String>,
        effort: Option<String>,
        tuning: Tuning,
        mode: PermissionMode,
        plan: bool,
    },
    /// Ends the process politely, then kills it after a grace period.
    Shutdown,
}

/// `key` is stable for the lifetime of the session and chosen by the driver.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    /// The native conversation id. Sent again whenever it changes.
    SessionReady {
        native_id: String,
    },
    /// The conversation to continue does not exist for the agent, or it can never reopen one.
    /// `Exited` follows. After any other failure to start, trying again may work.
    ConversationLost,
    /// The agent refused to continue the conversation, in words that do not tell whether it still
    /// exists. `Exited` follows.
    ConversationRefused,
    Models {
        models: Vec<ModelInfo>,
        current: Option<String>,
    },
    Commands {
        commands: Vec<SlashCommand>,
    },
    /// Insert or replace a timeline row. The body carries the full text so far.
    Item {
        key: String,
        parent: Option<String>,
        body: ItemBody,
    },
    /// Append to the text of an assistant or reasoning row, or to a tool's output.
    Append {
        key: String,
        text: String,
    },
    Request {
        id: String,
        item_key: Option<String>,
        body: RequestBody,
    },
    /// The agent no longer waits for this answer.
    RequestCancelled {
        id: String,
    },
    /// The agent read the oldest `count` messages sent into the running turn.
    PromptsRead {
        count: usize,
    },
    Context(ContextUsage),
    /// Workflows moved on. Ordinary subagents are told from their rows.
    Crew(CrewChanges),
    Limits {
        limits: Vec<LimitWindow>,
    },
    /// The agent started working on its own, e.g. a background task finished.
    TurnStarted,
    TurnEnded {
        status: TurnStatus,
        error: Option<Failure>,
        usage: Option<TokenUsage>,
        model: Option<String>,
    },
    /// Always the last event. `error` is set unless the shutdown was requested.
    Exited {
        error: Option<String>,
    },
}

/// Runs and members that changed, whole. Rows and requests are named by the driver's own keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CrewChanges {
    pub crew: Crew,
    /// Where the agent writes down what a member does, for [`crew_work`].
    pub files: Vec<(CrewId, PathBuf)>,
}

/// Why a turn failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// For the user, as is.
    pub message: String,
    pub class: FailureClass,
}

impl Failure {
    pub fn new(class: FailureClass, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            class,
        }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::new(FailureClass::Other, message)
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

/// A live agent process. Dropping it kills the process and its children.
pub struct Session {
    pub commands: mpsc::Sender<AgentCommand>,
    pub events: mpsc::Receiver<AgentEvent>,
}

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("{0} is not installed or not on PATH")]
    NotFound(String),
    #[error("could not start {command}: {source}")]
    Spawn {
        command: String,
        source: std::io::Error,
    },
    #[error("{0}")]
    Protocol(String),
}

const UNKNOWN_DRIVER: &str =
    "This version of RustyCrew does not know how to talk to this agent. Update RustyCrew.";

/// Starts the process and its protocol. Returns once the process is spawned;
/// handshake failures arrive as [`AgentEvent::Exited`].
pub async fn start(spec: SessionSpec) -> Result<Session, AgentError> {
    match spec.launch.driver {
        Driver::Claude => claude::start(spec).await,
        Driver::Codex => codex::start(spec).await,
        Driver::Acp => acp::start(spec).await,
        Driver::Unknown => Err(AgentError::Protocol(UNKNOWN_DRIVER.into())),
    }
}

/// What each driver supports.
pub fn capabilities(driver: Driver) -> Capabilities {
    match driver {
        Driver::Claude => claude::capabilities(),
        Driver::Codex => codex::capabilities(),
        Driver::Acp => acp::capabilities(),
        Driver::Unknown => Capabilities::default(),
    }
}

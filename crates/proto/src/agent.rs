use crate::AgentId;
use serde::{Deserialize, Serialize};

/// The protocol used to talk to an agent process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Driver {
    /// Claude Code, `stream-json` with its control protocol.
    Claude,
    /// Codex, `codex app-server`.
    Codex,
    /// Any agent speaking the Agent Client Protocol on stdio.
    Acp,
}

/// How much the agent may do without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Ask before commands and file changes.
    #[default]
    Supervised,
    /// Edit files freely, ask before commands.
    AcceptEdits,
    /// Let the agent's own reviewer approve routine actions.
    Auto,
    /// Never ask.
    FullAccess,
}

impl PermissionMode {
    pub const ALL: [Self; 4] = [
        Self::Supervised,
        Self::AcceptEdits,
        Self::Auto,
        Self::FullAccess,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Supervised => "Supervised",
            Self::AcceptEdits => "Accept edits",
            Self::Auto => "Auto",
            Self::FullAccess => "Full access",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Supervised => "Asks before commands and file changes",
            Self::AcceptEdits => "Edits files freely, asks before commands",
            Self::Auto => "The agent's reviewer approves routine actions",
            Self::FullAccess => "Never asks",
        }
    }
}

/// What a driver can do. The UI reads this instead of testing agent names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    /// Accepts a message while a turn runs.
    pub steer: bool,
    /// Can continue a conversation after its process stopped.
    pub resume: bool,
    /// Can branch a native conversation.
    pub fork: bool,
    /// Accepts images in prompts.
    pub images: bool,
    /// Has a read-only planning mode.
    pub plan: bool,
    /// Can load RustyCrew's MCP server.
    pub mcp: bool,
    pub modes: Vec<PermissionMode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AgentStatus {
    Checking,
    Ready,
    /// The executable was not found.
    Missing {
        hint: String,
    },
    SignedOut {
        hint: String,
    },
    Error {
        message: String,
    },
    Disabled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// Value passed to the agent.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Reasoning levels, weakest first. Empty when the model has none.
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub context_window: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    /// Without the leading slash.
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub argument_hint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub id: AgentId,
    pub name: String,
    pub driver: Driver,
    pub status: AgentStatus,
    pub version: Option<String>,
    pub models: Vec<ModelInfo>,
    /// `None` lets the agent pick.
    pub default_model: Option<String>,
    pub commands: Vec<SlashCommand>,
    pub capabilities: Capabilities,
}

/// Everything that shapes a turn, chosen per thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunConfig {
    pub agent: AgentId,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub mode: PermissionMode,
    /// Plan first, change nothing until the plan is approved.
    #[serde(default)]
    pub plan: bool,
}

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
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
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
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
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
            Self::AcceptEdits => "Auto-accept edits",
            Self::Auto => "Auto",
            Self::FullAccess => "Full access",
            Self::Unknown => "Unknown mode",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Supervised => "Ask before commands and file changes.",
            Self::AcceptEdits => {
                "Auto-approve edits, and with Claude also file commands such as rm and mv in the folder."
            }
            Self::Auto => "Supported providers approve routine actions; others still ask.",
            Self::FullAccess => "Allow commands and edits without prompts.",
            Self::Unknown => "Update RustyCrew to see what this mode does.",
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
    /// Modes the driver has.
    pub modes: Vec<PermissionMode>,
    /// The other ones, with the reason to show.
    pub disabled_modes: Vec<DisabledMode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisabledMode {
    pub mode: PermissionMode,
    pub reason: String,
}

impl Capabilities {
    /// Why this mode cannot be chosen. `None` when it can.
    pub fn disabled_reason(&self, mode: PermissionMode) -> Option<&str> {
        if self.modes.contains(&mode) {
            return None;
        }
        if mode == PermissionMode::Unknown {
            return Some(mode.hint());
        }
        let known = self.disabled_modes.iter().find(|off| off.mode == mode);
        Some(known.map_or("This agent does not have this mode.", |off| &off.reason))
    }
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
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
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
    pub efforts: Vec<EffortInfo>,
    #[serde(default)]
    pub context_window: Option<u64>,
}

/// A reasoning level of a model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffortInfo {
    /// Value passed to the agent.
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Used when the user picks none.
    #[serde(default)]
    pub default: bool,
}

impl EffortInfo {
    /// A level known only by its id.
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            label: effort_label(&id),
            id,
            description: None,
            default: false,
        }
    }
}

/// `xhigh` reads "Extra High", and `very_high` "Very High".
pub fn effort_label(id: &str) -> String {
    if id == "xhigh" {
        return "Extra High".to_owned();
    }
    let words = id.split(['_', '-', ' ']).filter(|word| !word.is_empty());
    let titled = words.map(|word| {
        let mut chars = word.chars();
        let first = chars.next().into_iter().flat_map(char::to_uppercase);
        first.chain(chars).collect::<String>()
    });
    titled.collect::<Vec<_>>().join(" ")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effort_levels_read_as_titles() {
        for (id, label) in [
            ("low", "Low"),
            ("xhigh", "Extra High"),
            ("very_high", "Very High"),
            ("émile", "Émile"),
            ("", ""),
        ] {
            assert_eq!(effort_label(id), label);
        }
    }

    #[test]
    fn a_mode_is_offered_or_says_why_not() {
        let capabilities = Capabilities {
            modes: vec![PermissionMode::Supervised],
            disabled_modes: vec![DisabledMode {
                mode: PermissionMode::Auto,
                reason: "No reviewer.".into(),
            }],
            ..Default::default()
        };
        let reason = |mode| capabilities.disabled_reason(mode);
        assert_eq!(reason(PermissionMode::Supervised), None);
        assert_eq!(reason(PermissionMode::Auto), Some("No reviewer."));
        assert!(reason(PermissionMode::FullAccess).is_some());
        assert_eq!(
            reason(PermissionMode::Unknown),
            Some(PermissionMode::Unknown.hint())
        );
    }
}

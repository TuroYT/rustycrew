//! What an agent needs before it works, and what it works with: its program and its account, the
//! MCP servers and the skills.

use crate::Skill;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// An MCP server of the settings, which RustyCrew gives to the agents it starts. Its name is its
/// key there. With a `url` it is reached over HTTP, otherwise it is a program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServer {
    pub enabled: bool,
    pub command: String,
    pub args: Vec<String>,
    /// Write-only, as in [`crate::AgentSettings::env`].
    pub env: BTreeMap<String, String>,
    pub url: String,
    /// Write-only.
    pub headers: BTreeMap<String, String>,
}

impl Default for McpServer {
    fn default() -> Self {
        Self {
            enabled: true,
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: String::new(),
            headers: BTreeMap::new(),
        }
    }
}

/// Whether a name can be an MCP server of the settings. Names become part of the names of tools
/// and of dotted keys, and those of RustyCrew itself stay free.
pub fn valid_mcp_name(name: &str) -> bool {
    name.len() <= 48
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
        && !name.contains("__")
        && !name.starts_with("rustycrew")
}

/// Whether a server of the agent's own files can be told apart by its name, whatever the agent.
pub fn plain_mcp_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Where an MCP server of an agent is set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolOrigin {
    /// In the settings of RustyCrew.
    Here,
    /// In the agent's own files of the user.
    Personal,
    Project,
    #[serde(other, skip_serializing)]
    Unknown,
}

/// An MCP server that an agent starts with. Its command and address are left out, since keys
/// are often written in them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolServer {
    pub name: String,
    pub origin: ToolOrigin,
    /// Reached over the network. Otherwise a program on the computer of the server.
    pub remote: bool,
    /// Listed in [`crate::AgentSettings::mcp_off`].
    pub off: bool,
    /// Whether it can be turned off from here.
    pub can_switch: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSkill {
    pub skill: Skill,
    /// Its name in [`crate::AgentSettings::skills_off`]. `None` when it cannot be turned off.
    pub key: Option<String>,
    pub off: bool,
}

/// What an agent works with, in one project or in any.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentTools {
    pub servers: Vec<ToolServer>,
    pub skills: Vec<ToolSkill>,
    /// Files of the agent that could not be read, and why.
    pub problems: Vec<String>,
}

/// Something the server can do to get an agent going.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupAction {
    /// Runs the installer of the company behind the agent.
    Install,
    SignIn,
    Update,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStep {
    pub action: SetupAction,
    /// What it runs, to show to the person who decides.
    pub command: String,
}

/// What can be done for an agent of the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSetup {
    /// The folder of its account, for agents that can have several.
    pub folder: Option<String>,
    /// Empty when the server does not know how: see the hint of its status.
    pub steps: Vec<AgentStep>,
}

impl AgentSetup {
    pub fn step(&self, action: SetupAction) -> Option<&AgentStep> {
        self.steps.iter().find(|step| step.action == action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_servers_are_plain_words() {
        for good in ["docs", "my-server_2", "a", &"a".repeat(48)] {
            assert!(valid_mcp_name(good), "{good}");
        }
        for bad in [
            "",
            "Docs",
            "2a",
            "-a",
            "a.b",
            "a b",
            "é",
            "a__b",
            "rustycrew",
            "rustycrew2",
            &"a".repeat(49),
        ] {
            assert!(!valid_mcp_name(bad), "{bad}");
        }
        assert!(plain_mcp_name("My_Server-2") && plain_mcp_name("2"));
        for bad in ["", "a.b", "a b", "a\"", "é", &"a".repeat(65)] {
            assert!(!plain_mcp_name(bad), "{bad}");
        }
    }
}

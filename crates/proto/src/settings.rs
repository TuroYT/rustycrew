use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Settings stored on the server and shared by every client.
/// Per-device preferences (theme, panel sizes) live in the browser.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub default_config: RunConfig,
    pub default_workspace: WorkspaceKind,
    /// Prefix of generated branch names, e.g. `crew/`.
    pub branch_prefix: String,
    /// Where worktrees go. Empty means the RustyCrew data folder.
    pub worktree_root: String,
    /// Name new threads and draft commit messages with this agent. `None` uses plain heuristics.
    pub writer: Option<WriterConfig>,
    /// Extra instructions for commit messages and pull requests.
    pub commit_instructions: String,
    /// Settle threads idle for this many days. 0 disables it.
    pub settle_after_days: u32,
    /// Give agents the RustyCrew tools (list threads, delegate work, schedule).
    pub agent_tools: bool,
    /// Shell for terminals. Empty uses the login shell.
    pub shell: String,
    /// Agents besides the built-in ones, and overrides of the built-in ones.
    pub agents: BTreeMap<AgentId, AgentSettings>,
    /// Command name to shortcut, e.g. `palette.open` to `mod+k`. Empty string unbinds.
    pub keybindings: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_config: RunConfig {
                agent: AgentId::new("claude"),
                model: None,
                effort: None,
                mode: PermissionMode::Supervised,
                plan: false,
            },
            default_workspace: WorkspaceKind::Local,
            branch_prefix: "crew/".into(),
            worktree_root: String::new(),
            writer: None,
            commit_instructions: String::new(),
            settle_after_days: 7,
            agent_tools: true,
            shell: String::new(),
            agents: BTreeMap::new(),
            keybindings: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriterConfig {
    pub agent: AgentId,
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    pub enabled: bool,
    /// Display name. Empty keeps the built-in one.
    pub name: String,
    /// Required for custom agents, ignored for built-in ones.
    pub driver: Option<Driver>,
    /// Executable name or path. Empty keeps the built-in one.
    pub command: String,
    /// Arguments added to the driver's own.
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Model ids offered besides those the agent lists.
    pub extra_models: Vec<String>,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            name: String::new(),
            driver: None,
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            extra_models: Vec::new(),
        }
    }
}

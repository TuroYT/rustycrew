use crate::AgentId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    /// Other ids that mean this model, such as `opus`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Replaced by a newer one: listed apart.
    #[serde(default, skip_serializing_if = "is_false")]
    pub legacy: bool,
    /// What it can be asked besides an effort.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ModelOption>,
}

fn is_false(value: &bool) -> bool {
    !value
}

impl ModelInfo {
    /// A model known only by its id.
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            description: None,
            efforts: Vec::new(),
            context_window: None,
            aliases: Vec::new(),
            legacy: false,
            options: Vec::new(),
        }
    }

    /// Whether `id` means this model.
    pub fn is(&self, id: &str) -> bool {
        self.id == id || self.aliases.iter().any(|own| own.eq_ignore_ascii_case(id))
    }
}

/// Something a model can be asked besides an effort, chosen in [`RunConfig::options`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Empty for a switch, whose values are [`ModelOption::ON`] and [`ModelOption::OFF`].
    #[serde(default)]
    pub choices: Vec<EffortInfo>,
    /// The value when none is chosen.
    pub default: String,
}

impl ModelOption {
    pub const ON: &str = "on";
    pub const OFF: &str = "off";

    pub fn is_switch(&self) -> bool {
        self.choices.is_empty()
    }

    /// Whether it has this value.
    pub fn accepts(&self, value: &str) -> bool {
        if self.is_switch() {
            return value == Self::ON || value == Self::OFF;
        }
        self.choices.iter().any(|choice| choice.id == value)
    }

    /// The value in force: the one chosen if it is one of this option, else the default.
    pub fn value<'a>(&'a self, chosen: &'a BTreeMap<String, String>) -> &'a str {
        let chosen = chosen.get(&self.id).filter(|value| self.accepts(value));
        chosen.unwrap_or(&self.default)
    }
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
    /// What a newer version of the program would bring. `None` when it is up to date, or
    /// when nobody knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<AgentUpdate>,
}

impl AgentInfo {
    /// The model `id` means, by its own id first.
    pub fn model(&self, id: &str) -> Option<&ModelInfo> {
        let exact = self.models.iter().find(|model| model.id == id);
        exact.or_else(|| self.models.iter().find(|model| model.is(id)))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentUpdate {
    /// The version published, when it is newer than the one installed.
    pub latest: Option<String>,
    /// The command that updates the program the way it was installed.
    pub command: Option<String>,
    /// Models the installed version is too old for.
    #[serde(default)]
    pub waiting: Vec<WaitingModel>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingModel {
    pub id: String,
    pub name: String,
    pub min_version: String,
}

impl AgentUpdate {
    /// "Update Claude Code to v2.1.321 or newer to use Claude Fable 5.2." for the models that
    /// `query` finds, all of them when it is empty.
    pub fn notice(&self, program: &str, query: &str) -> Option<String> {
        let query = query.trim().to_lowercase();
        let mut waiting: Vec<_> = self.waiting.iter().collect();
        waiting.retain(|model| {
            model.name.to_lowercase().contains(&query) || model.id.to_lowercase().contains(&query)
        });
        let version = waiting
            .iter()
            .map(|model| model.min_version.as_str())
            .max_by_key(|version| version_numbers(version))?;
        let names: Vec<_> = waiting.iter().map(|model| model.name.as_str()).collect();
        let names = match names.as_slice() {
            [rest @ .., before, last] if !rest.is_empty() => {
                format!("{}, {before} and {last}", rest.join(", "))
            }
            names => names.join(" and "),
        };
        Some(format!(
            "Update {program} to v{version} or newer to use {names}."
        ))
    }
}

/// The numbers of a version such as `v2.1.352` or `0.46.0-alpha.1`, to compare two of them.
/// Whatever is no number counts as 0.
pub fn version_numbers(version: &str) -> [u64; 3] {
    let version = version.trim().trim_start_matches('v');
    let release = version.split(['-', '+', ' ']).next().unwrap_or_default();
    let mut numbers = release.split('.').map(|part| part.parse().unwrap_or(0));
    std::array::from_fn(|_| numbers.next().unwrap_or(0))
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
    /// Values of the options of the model, see [`ModelOption`]. One the model does not have
    /// is ignored.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_answers_to_its_aliases_and_an_exact_id_wins() {
        let model = |id: &str, aliases: &[&str]| ModelInfo {
            aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
            ..ModelInfo::new(id)
        };
        let agent = AgentInfo {
            id: "a".into(),
            name: "A".into(),
            driver: Driver::Claude,
            status: AgentStatus::Ready,
            version: None,
            models: vec![
                model("claude-opus-9", &["opus", "small"]),
                model("small", &[]),
            ],
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities::default(),
            update: None,
        };
        let id = |asked: &str| agent.model(asked).map(|model| model.id.as_str());
        assert_eq!(id("Opus"), Some("claude-opus-9"));
        assert_eq!(id("small"), Some("small"));
        assert_eq!(id(""), None);
    }

    #[test]
    fn an_option_falls_back_to_its_default() {
        let switch = ModelOption {
            id: "fast".into(),
            label: "Fast mode".into(),
            description: None,
            choices: Vec::new(),
            default: ModelOption::OFF.into(),
        };
        let window = ModelOption {
            id: "context".into(),
            choices: vec![EffortInfo::new("200k"), EffortInfo::new("1m")],
            default: "1m".into(),
            ..switch.clone()
        };
        let chosen = |value: &str| {
            BTreeMap::from([
                ("fast".to_owned(), value.to_owned()),
                ("context".to_owned(), value.to_owned()),
            ])
        };
        assert_eq!(switch.value(&chosen("on")), "on");
        assert_eq!(switch.value(&chosen("200k")), "off");
        assert_eq!(window.value(&chosen("200k")), "200k");
        assert_eq!(window.value(&chosen("on")), "1m");
        assert_eq!(window.value(&BTreeMap::new()), "1m");
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert!(version_numbers("2.1.352") > version_numbers("2.1.99"));
        assert!(version_numbers("v0.177.3") > version_numbers("0.46.0-alpha.1"));
        assert_eq!(version_numbers("2.1"), [2, 1, 0]);
        assert_eq!(version_numbers("1.2.3.4"), [1, 2, 3]);
        assert_eq!(version_numbers(""), [0, 0, 0]);
    }

    #[test]
    fn the_notice_names_the_models_and_the_highest_version() {
        let model = |name: &str, min_version: &str| WaitingModel {
            id: name.to_lowercase(),
            name: name.into(),
            min_version: min_version.into(),
        };
        let mut update = AgentUpdate::default();
        assert_eq!(update.notice("Codex", ""), None);
        update.waiting.push(model("Uno", "1.9.0"));
        assert_eq!(
            update.notice("Codex", " ").as_deref(),
            Some("Update Codex to v1.9.0 or newer to use Uno.")
        );
        update.waiting.push(model("Due", "1.10.0"));
        assert_eq!(
            update.notice("Codex", "").as_deref(),
            Some("Update Codex to v1.10.0 or newer to use Uno and Due.")
        );
        update.waiting.push(model("Tre", "1.2.0"));
        let all = update.notice("Codex", "").unwrap();
        assert!(all.ends_with("to use Uno, Due and Tre."), "{all}");
        assert!(update.notice("Codex", "tre").unwrap().contains("v1.2.0"));
        assert_eq!(update.notice("Codex", "zzz"), None);
    }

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

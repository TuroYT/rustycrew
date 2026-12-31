use crate::AgentId;
use rustycrew_i18n::{Text, t, text};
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

    /// The name of the mode in every language: agents and logs read the English one.
    pub const fn name(self) -> Text {
        match self {
            Self::Supervised => text!("Supervised", "Supervisé"),
            Self::AcceptEdits => text!("Auto-accept edits", "Modifications automatiques"),
            Self::Auto => text!("Auto", "Auto"),
            Self::FullAccess => text!("Full access", "Accès complet"),
            Self::Unknown => text!("Unknown mode", "Mode inconnu"),
        }
    }

    pub fn label(self) -> &'static str {
        self.name().get()
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Supervised => t!(
                "Ask before commands and file changes.",
                "Demande avant les commandes et les changements de fichiers."
            ),
            Self::AcceptEdits => t!(
                "Auto-approve edits, and with Claude also file commands such as rm and mv in the folder.",
                "Accepte les modifications, et avec Claude aussi les commandes de fichiers comme rm et mv dans le dossier."
            ),
            Self::Auto => t!(
                "Supported providers approve routine actions; others still ask.",
                "Les fournisseurs compatibles autorisent les actions courantes ; les autres demandent toujours."
            ),
            Self::FullAccess => t!(
                "Allow commands and edits without prompts.",
                "Autorise les commandes et les modifications sans rien demander."
            ),
            Self::Unknown => t!(
                "Update RustyCrew to see what this mode does.",
                "Mettez RustyCrew à jour pour voir ce que fait ce mode."
            ),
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
    /// Can stop one subagent or workflow in the background and go on with the rest.
    pub stop_tasks: bool,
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
        Some(known.map_or(
            t!(
                "This agent does not have this mode.",
                "Cet agent n’a pas ce mode."
            ),
            |off| &off.reason,
        ))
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
    /// Other ids that mean this model, such as `opus`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// The agent has newer ones: listed apart.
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
            aliases: Vec::new(),
            legacy: false,
            options: Vec::new(),
        }
    }

    /// Whether `id` means this model.
    pub fn is(&self, id: &str) -> bool {
        self.id == id || self.aliases.iter().any(|own| own.eq_ignore_ascii_case(id))
    }

    /// The model `id` means, by its own id first.
    pub fn find<'a>(models: &'a [Self], id: &str) -> Option<&'a Self> {
        let exact = models.iter().find(|model| model.id == id);
        exact.or_else(|| models.iter().find(|model| model.is(id)))
    }
}

/// Every level that one of these models has, for a model that is not one of them.
pub fn every_effort(models: &[ModelInfo]) -> Vec<EffortInfo> {
    // The longest list first, since it has the others in their right order.
    let mut models: Vec<_> = models.iter().collect();
    models.sort_by_key(|model| std::cmp::Reverse(model.efforts.len()));
    let mut all: Vec<EffortInfo> = Vec::new();
    for effort in models.into_iter().flat_map(|model| &model.efforts) {
        if all.iter().all(|known| known.id != effort.id) {
            all.push(EffortInfo {
                default: false,
                ..effort.clone()
            });
        }
    }
    all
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
    /// Has Claude Code split its work between many agents by itself. It is turned on for one
    /// thread and never follows into another.
    pub const ULTRACODE: &str = "ultracode";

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
        // not translated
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
    /// What the agent runs when no model is chosen. It may be one that `models` does not have,
    /// and `None` when the agent does not say.
    pub default_model: Option<String>,
    pub commands: Vec<SlashCommand>,
    pub capabilities: Capabilities,
}

impl AgentInfo {
    /// The model `id` means, see [`ModelInfo::find`].
    pub fn model(&self, id: &str) -> Option<&ModelInfo> {
        ModelInfo::find(&self.models, id)
    }

    /// The levels to choose from with this model, or with the agent's own. One it does not list
    /// or does not name may take any of those the others have.
    pub fn efforts(&self, chosen: Option<&str>) -> Vec<EffortInfo> {
        let id = chosen.or(self.default_model.as_deref());
        let known = id.and_then(|id| self.model(id));
        let known = known.map(|model| model.efforts.clone());
        known.unwrap_or_else(|| every_effort(&self.models))
    }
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

impl RunConfig {
    /// The same choices to start another thread with, without what was turned on for this one.
    pub fn for_another_thread(mut self) -> Self {
        self.options.remove(ModelOption::ULTRACODE);
        self
    }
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
    fn ultracode_stays_in_its_thread() {
        let options = [("fast", "on"), (ModelOption::ULTRACODE, "on")];
        let own = RunConfig {
            agent: "a".into(),
            model: Some("m".into()),
            effort: Some("low".into()),
            mode: PermissionMode::Auto,
            plan: true,
            options: options.map(|(id, on)| (id.into(), on.into())).into(),
        };
        let other = own.clone().for_another_thread();
        assert_eq!(other.options, [("fast".into(), "on".into())].into());
        assert_eq!(other.clone().for_another_thread(), other);
        let options = own.options.clone();
        assert_eq!(RunConfig { options, ..other }, own, "the rest is the same");
    }

    #[test]
    fn a_model_that_is_not_listed_may_take_any_level() {
        let model = |id: &str, levels: &[&str]| ModelInfo {
            efforts: levels
                .iter()
                .map(|id| EffortInfo {
                    default: true,
                    ..EffortInfo::new(*id)
                })
                .collect(),
            ..ModelInfo::new(id)
        };
        let models = [
            model("none", &[]),
            model("some", &["low", "ultra"]),
            model("most", &["low", "medium", "high"]),
        ];
        let all = every_effort(&models);
        let ids: Vec<_> = all.iter().map(|effort| effort.id.as_str()).collect();
        assert_eq!(ids, ["low", "medium", "high", "ultra"]);
        assert!(all.iter().all(|effort| !effort.default));
        assert!(every_effort(&[]).is_empty());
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

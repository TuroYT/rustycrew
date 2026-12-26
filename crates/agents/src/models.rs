//! The models RustyCrew knows, merged with those an agent lists.
//!
//! Claude Code only lists the newest model of each family it was built with, and it runs
//! models it does not list. `models.json` names them, says what each accepts and from which
//! version of the program on. The server may replace it by a newer copy of the same file.

use crate::Tuning;
use rustycrew_proto::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

const BUNDLED: &str = include_str!("models.json");
/// Names Claude Code gives to the newest model of a family.
const FAMILIES: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];
const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// A level asked for in the message itself.
const ULTRATHINK: &str = "ultrathink";

const FAST: &str = "fast";
const ULTRACODE: &str = "ultracode";
const THINKING: &str = "thinking";
const CONTEXT: &str = "context";
pub(crate) const SERVICE_TIER: &str = "service_tier";

/// The content of `models.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    version: u32,
    /// In UTC, always written the same way, so that two of them compare as text.
    updated: String,
    claude: Family,
    codex: Family,
}

/// The models of one program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Family {
    default: String,
    #[serde(default)]
    profiles: BTreeMap<String, Profile>,
    /// Newest first.
    models: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    id: String,
    name: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    legacy: bool,
    /// The oldest version of the program that runs it.
    #[serde(default)]
    min_version: Option<String>,
    #[serde(default)]
    profile: Option<String>,
}

/// What a model accepts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Profile {
    efforts: Vec<String>,
    default_effort: Option<String>,
    /// Levels Claude Code knows by another name for this model.
    sent_as: BTreeMap<String, String>,
    fast: bool,
    ultracode: bool,
    /// Whether thinking can be turned off.
    thinking: bool,
    contexts: Vec<Context>,
    window: Option<u64>,
}

/// A size of the context window to choose from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Context {
    id: String,
    label: String,
    tokens: u64,
    /// Added to the id of the model.
    #[serde(default)]
    suffix: String,
    #[serde(default)]
    default: bool,
}

/// What an agent said about its models.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reported<'a> {
    pub version: Option<&'a str>,
    pub models: &'a [ModelInfo],
    pub default: Option<&'a str>,
}

/// What the user can choose from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    pub models: Vec<ModelInfo>,
    pub default: Option<String>,
    pub waiting: Vec<WaitingModel>,
}

/// A [`RunConfig`] in the words of the agent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Native {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub tuning: Tuning,
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("it is not readable: {0}")]
    Json(#[from] serde_json::Error),
    #[error("it has the version {0}, which this RustyCrew does not know")]
    Version(u32),
    #[error("it names {0} twice")]
    Twice(String),
    #[error("it says nothing about {0}")]
    Unknown(String),
}

impl Manifest {
    /// The one of this version of RustyCrew.
    pub fn bundled() -> Self {
        Self::parse(BUNDLED.as_bytes()).expect("a test reads the bundled list")
    }

    pub fn parse(json: &[u8]) -> Result<Self, ManifestError> {
        let manifest: Self = serde_json::from_slice(json)?;
        if manifest.version != 1 {
            return Err(ManifestError::Version(manifest.version));
        }
        manifest.claude.check()?;
        manifest.codex.check()?;
        Ok(manifest)
    }

    pub fn is_newer_than(&self, other: &Self) -> bool {
        self.updated > other.updated
    }

    pub fn offer(&self, driver: Driver, reported: Reported) -> Offer {
        match driver {
            Driver::Claude => self.claude.claude_offer(reported),
            Driver::Codex => self.codex.codex_offer(reported),
            Driver::Acp | Driver::Unknown => Offer {
                models: reported.models.to_vec(),
                default: reported.default.map(str::to_owned),
                waiting: Vec::new(),
            },
        }
    }

    /// What to ask the agent for. `offer` is what [`Manifest::offer`] made of `reported`.
    pub fn native(
        &self,
        driver: Driver,
        reported: Reported,
        offer: &Offer,
        config: &RunConfig,
    ) -> Native {
        let model = config.model.as_deref().or(offer.default.as_deref());
        match driver {
            Driver::Claude => self.claude.claude_native(reported, model, config),
            Driver::Codex => {
                let known = offer
                    .models
                    .iter()
                    .find(|known| Some(known.id.as_str()) == model);
                let tier = known.and_then(|known| chosen(&known.options, SERVICE_TIER, config));
                Native {
                    model: model.map(str::to_owned),
                    effort: config.effort.clone(),
                    tuning: Tuning {
                        service_tier: tier.map(str::to_owned),
                        ..Tuning::default()
                    },
                }
            }
            Driver::Acp | Driver::Unknown => Native {
                model: config.model.clone(),
                effort: config.effort.clone(),
                tuning: Tuning::default(),
            },
        }
    }
}

fn chosen<'a>(options: &'a [ModelOption], id: &str, config: &'a RunConfig) -> Option<&'a str> {
    let option = options.iter().find(|option| option.id == id)?;
    Some(option.value(&config.options))
}

/// `claude-opus-4-6[1m]` without its window.
fn bare(id: &str) -> &str {
    let id = id.trim();
    match id.strip_suffix(']').and_then(|open| open.rfind('[')) {
        Some(at) => id[..at].trim_end(),
        None => id,
    }
}

/// The name a cloud gives to a model without what it adds: Bedrock says
/// `us.anthropic.claude-opus-4-6-v1:0`, Vertex `claude-opus-4-6@20251117`.
fn undecorated(id: &str) -> &str {
    let id = match id.split_once("anthropic.") {
        Some((region, rest)) if region.is_empty() || region.ends_with('.') => rest,
        _ => id,
    };
    let id = id.split_once('@').map_or(id, |(id, _)| id);
    let is_version = |tail: &str| {
        tail.split(':')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    };
    match id.rsplit_once("-v") {
        Some((id, tail)) if is_version(tail) => id,
        _ => id,
    }
}

/// `claude-opus-4-5-20251101` without its date.
fn undated(id: &str) -> &str {
    match id.rsplit_once('-') {
        Some((id, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => id,
        _ => id,
    }
}

impl Entry {
    fn runs_on(&self, version: Option<&str>) -> bool {
        match (&self.min_version, version) {
            (Some(least), Some(version)) => version_numbers(version) >= version_numbers(least),
            _ => true,
        }
    }

    fn waiting(&self) -> Option<WaitingModel> {
        Some(WaitingModel {
            id: self.id.clone(),
            name: self.name.clone(),
            min_version: self.min_version.clone()?,
        })
    }
}

impl Family {
    fn check(&self) -> Result<(), ManifestError> {
        let mut seen = HashSet::new();
        for entry in &self.models {
            if !seen.insert(&entry.id) {
                return Err(ManifestError::Twice(entry.id.clone()));
            }
            let profile = entry.profile.as_ref();
            if let Some(name) = profile.filter(|name| !self.profiles.contains_key(*name)) {
                return Err(ManifestError::Unknown(name.clone()));
            }
        }
        if !seen.contains(&self.default) {
            return Err(ManifestError::Unknown(self.default.clone()));
        }
        Ok(())
    }

    /// The entry `id` means, whatever a cloud, a date or a window add to it.
    fn find(&self, id: &str) -> Option<&Entry> {
        let id = bare(id);
        [id, undecorated(id), undated(undecorated(id))]
            .into_iter()
            .find_map(|id| self.find_exact(id))
    }

    fn find_exact(&self, id: &str) -> Option<&Entry> {
        let by_id = self.models.iter().find(|entry| entry.id == id);
        by_id.or_else(|| {
            let means = |entry: &&Entry| entry.aliases.iter().any(|a| a.eq_ignore_ascii_case(id));
            self.models.iter().find(means)
        })
    }

    fn profile(&self, entry: &Entry) -> Option<&Profile> {
        self.profiles.get(entry.profile.as_ref()?)
    }

    fn info(&self, entry: &Entry) -> ModelInfo {
        let fallback = Profile::default();
        let profile = self.profile(entry).unwrap_or(&fallback);
        ModelInfo {
            name: entry.name.clone(),
            efforts: profile.effort_levels(),
            context_window: profile.default_window(),
            aliases: entry.aliases.clone(),
            legacy: entry.legacy,
            options: profile.options(),
            ..ModelInfo::new(entry.id.clone())
        }
    }

    fn claude_offer(&self, reported: Reported) -> Offer {
        let runs = |entry: &&Entry| entry.runs_on(reported.version);
        let mut models: Vec<_> = self
            .models
            .iter()
            .filter(runs)
            .map(|e| self.info(e))
            .collect();
        for model in reported.models {
            if let Some(own) = self.not_listed(model, reported.models)
                && models.iter().all(|known| !known.is(&own.id))
            {
                models.push(own);
            }
        }
        let current = self.models.iter().filter(|entry| !entry.legacy);
        Offer {
            default: self.claude_default(reported, &models),
            models,
            waiting: current
                .filter(|entry| !entry.runs_on(reported.version))
                .filter_map(Entry::waiting)
                .collect(),
        }
    }

    /// The row of a model that only Claude Code knows of, such as one behind a gateway.
    fn not_listed(&self, model: &ModelInfo, all: &[ModelInfo]) -> Option<ModelInfo> {
        let resolved = model.aliases.first().map(|id| bare(id));
        if !FAMILIES.contains(&bare(&model.id)) {
            let is_known = self
                .find(&model.id)
                .or_else(|| self.find(resolved?))
                .is_some();
            return (!is_known).then(|| model.clone());
        }
        // The user's environment gives this name to another model.
        let target = resolved.filter(|id| !id.is_empty() && self.find(id).is_none())?;
        let label = all.iter().find(|other| bare(&other.id) == target);
        Some(ModelInfo {
            id: target.to_owned(),
            name: label.map_or(target, |other| &other.name).to_owned(),
            aliases: Vec::new(),
            ..model.clone()
        })
    }

    /// Unknown until the program has answered. One that runs a model of its own by default
    /// keeps it: ours may not exist where it is connected to.
    fn claude_default(&self, reported: Reported, offered: &[ModelInfo]) -> Option<String> {
        if let Some(id) = reported.default {
            let row = reported.models.iter().find(|model| model.id == id);
            let target = row
                .and_then(|row| row.aliases.first())
                .map_or(id, |id| bare(id));
            if self.find(target).is_none() {
                let own = offered
                    .iter()
                    .find(|model| model.is(target) || model.id == id);
                return own.map(|model| model.id.clone());
            }
        } else {
            reported.version?;
        }
        let ours = offered.iter().find(|model| model.id == self.default);
        ours.or(offered.first()).map(|model| model.id.clone())
    }

    fn claude_native(&self, reported: Reported, model: Option<&str>, config: &RunConfig) -> Native {
        let Some(entry) = model.and_then(|model| self.find_exact(bare(model))) else {
            let effort = config.effort.clone();
            return Native {
                model: model.map(str::to_owned),
                effort: effort.filter(|effort| CLAUDE_EFFORTS.contains(&effort.as_str())),
                tuning: Tuning::default(),
            };
        };
        let fallback = Profile::default();
        let profile = self.profile(entry).unwrap_or(&fallback);
        let options = profile.options();
        let is_on = |id: &str| Some(chosen(&options, id, config)? == ModelOption::ON);
        let window = chosen(&options, CONTEXT, config);
        let window = profile
            .contexts
            .iter()
            .find(|size| Some(size.id.as_str()) == window);
        let suffix = window.map_or("", |window| &window.suffix);
        let route = self.route(entry, reported.models).unwrap_or(&entry.id);
        let wanted = config
            .effort
            .as_ref()
            .filter(|e| profile.efforts.contains(e));
        let ultrathink = wanted.is_some_and(|effort| effort == ULTRATHINK);
        let effort = wanted
            .filter(|_| !ultrathink)
            .or(profile.default_effort.as_ref());
        Native {
            model: Some(format!("{route}{suffix}")),
            effort: effort.map(|effort| profile.sent_as.get(effort).unwrap_or(effort).clone()),
            tuning: Tuning {
                fast: is_on(FAST),
                // Off unless asked for, and then not worth a word.
                ultracode: is_on(ULTRACODE).filter(|_| config.options.contains_key(ULTRACODE)),
                thinking: is_on(THINKING),
                ultrathink,
                service_tier: None,
            },
        }
    }

    /// Bedrock, Vertex and the like refuse the usual id, or silently run another model. The
    /// list of Claude Code names the one that works there.
    fn route<'a>(&self, entry: &Entry, reported: &'a [ModelInfo]) -> Option<&'a str> {
        let row = reported.iter().find(|model| {
            let wire = bare(model.aliases.first().unwrap_or(&model.id));
            let first = undecorated(wire);
            first != wire && self.find(first).is_some_and(|known| known.id == entry.id)
        })?;
        Some(bare(&row.id))
    }

    /// Codex lists what the account can run. This adds what is old, and what a newer version
    /// would list.
    fn codex_offer(&self, reported: Reported) -> Offer {
        let models: Vec<_> = reported
            .models
            .iter()
            .map(|model| ModelInfo {
                legacy: self.find_exact(&model.id).is_some_and(|entry| entry.legacy),
                ..model.clone()
            })
            .collect();
        let is_listed = |id: &str| models.iter().any(|model| model.id == id);
        let missing = |entry: &&Entry| {
            !entry.legacy && !is_listed(&entry.id) && !entry.runs_on(reported.version)
        };
        let waiting = self.models.iter().filter(missing);
        Offer {
            waiting: waiting.filter_map(Entry::waiting).collect(),
            default: is_listed(&self.default)
                .then_some(self.default.as_str())
                .or(reported.default)
                .map(str::to_owned),
            models,
        }
    }
}

impl Profile {
    fn effort_levels(&self) -> Vec<EffortInfo> {
        let level = |id: &String| EffortInfo {
            default: self.default_effort.as_ref() == Some(id),
            ..EffortInfo::new(id.clone())
        };
        self.efforts.iter().map(level).collect()
    }

    fn default_window(&self) -> Option<u64> {
        let chosen = self.contexts.iter().find(|size| size.default);
        self.window.or(chosen.map(|size| size.tokens))
    }

    fn options(&self) -> Vec<ModelOption> {
        let switch = |id: &str, label: &str, description: Option<&str>, on: bool| ModelOption {
            id: id.to_owned(),
            label: label.to_owned(),
            description: description.map(str::to_owned),
            choices: Vec::new(),
            default: if on {
                ModelOption::ON
            } else {
                ModelOption::OFF
            }
            .to_owned(),
        };
        let mut options = Vec::new();
        if self.ultracode {
            let words = "The agent plans the work and shares it between several agents";
            options.push(switch(ULTRACODE, "Ultracode", Some(words), false));
        }
        if self.fast {
            options.push(switch(FAST, "Fast Mode", None, false));
        }
        if self.thinking {
            options.push(switch(THINKING, "Thinking", None, true));
        }
        if let Some(first) = self.contexts.first() {
            let default = self.contexts.iter().find(|size| size.default);
            let choice = |size: &Context| EffortInfo {
                label: size.label.clone(),
                default: size.default,
                ..EffortInfo::new(size.id.clone())
            };
            options.push(ModelOption {
                id: CONTEXT.to_owned(),
                label: "Context Window".to_owned(),
                description: None,
                choices: self.contexts.iter().map(choice).collect(),
                default: default.unwrap_or(first).id.clone(),
            });
        }
        options
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, resolved: &str) -> ModelInfo {
        ModelInfo {
            aliases: vec![resolved.to_owned()],
            ..ModelInfo::new(id)
        }
    }

    /// What 2.1.352 answers.
    fn own_rows() -> Vec<ModelInfo> {
        vec![
            row("opus", "claude-opus-5-5"),
            row("fable", "claude-fable-5-2"),
            row("sonnet", "claude-sonnet-5-5"),
            row("haiku", "claude-haiku-5-5"),
        ]
    }

    fn reported<'a>(version: &'a str, models: &'a [ModelInfo]) -> Reported<'a> {
        Reported {
            version: Some(version),
            models,
            default: models.first().map(|model| model.id.as_str()),
        }
    }

    fn config(model: Option<&str>, effort: Option<&str>, options: &[(&str, &str)]) -> RunConfig {
        RunConfig {
            agent: "claude".into(),
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
            mode: PermissionMode::Supervised,
            plan: false,
            options: options
                .iter()
                .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    fn native(driver: Driver, reported: Reported, config: &RunConfig) -> Native {
        let manifest = Manifest::bundled();
        let offer = manifest.offer(driver, reported);
        manifest.native(driver, reported, &offer, config)
    }

    fn ids(models: &[ModelInfo]) -> Vec<&str> {
        models.iter().map(|model| model.id.as_str()).collect()
    }

    #[test]
    fn an_alias_and_its_model_are_one_and_the_newest_comes_first() {
        let rows = own_rows();
        let offer = Manifest::bundled().offer(Driver::Claude, reported("2.1.352", &rows));
        let current: Vec<_> = offer
            .models
            .iter()
            .filter(|model| !model.legacy)
            .cloned()
            .collect();
        assert_eq!(
            ids(&current),
            [
                "claude-opus-5-6",
                "claude-sonnet-5-6",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5"
            ]
        );
        assert_eq!(offer.models[0].name, "Claude Opus 5.6");
        assert_eq!(offer.default.as_deref(), Some("claude-opus-5-6"));
        assert!(offer.waiting.is_empty());
        assert!(
            offer
                .models
                .iter()
                .any(|m| m.id == "claude-opus-4-5" && m.legacy)
        );
        let mut seen = HashSet::new();
        assert!(offer.models.iter().all(|model| seen.insert(&model.id)));
    }

    #[test]
    fn an_old_program_is_told_what_an_update_brings() {
        let rows = own_rows();
        let at = |version| Manifest::bundled().offer(Driver::Claude, reported(version, &rows));
        let before = at("2.1.320");
        assert_eq!(before.waiting.len(), 1);
        assert_eq!(before.waiting[0].id, "claude-fable-5-2");
        assert!(!ids(&before.models).contains(&"claude-fable-5-2"));
        assert!(at("2.1.321").waiting.is_empty());
        // Legacy models are no reason to update.
        assert!(
            at("2.0.0")
                .waiting
                .iter()
                .all(|model| !model.id.contains("4-8"))
        );
    }

    #[test]
    fn nothing_is_chosen_for_a_program_that_has_not_answered() {
        let manifest = Manifest::bundled();
        let offer = manifest.offer(Driver::Claude, Reported::default());
        assert_eq!(offer.default, None);
        assert!(!offer.models.is_empty() && offer.waiting.is_empty());
        let native = native(
            Driver::Claude,
            Reported::default(),
            &config(None, None, &[]),
        );
        assert_eq!(native, Native::default());
    }

    #[test]
    fn a_gateway_keeps_its_own_models_and_default() {
        let rows = vec![
            row("large", "house-large"),
            row("sonnet", "house-sonnet"),
            ModelInfo {
                name: "House Sonnet".into(),
                ..ModelInfo::new("house-sonnet")
            },
            row("proxy-opus", "claude-opus-5-5"),
        ];
        let offer = Manifest::bundled().offer(Driver::Claude, reported("2.1.352", &rows));
        let own: Vec<_> = ids(&offer.models)
            .into_iter()
            .filter(|id| !id.starts_with("claude-"))
            .collect();
        assert_eq!(own, ["large", "house-sonnet"]);
        assert_eq!(offer.default.as_deref(), Some("large"));
        let sonnet = offer.models.iter().find(|model| model.id == "house-sonnet");
        assert_eq!(sonnet.unwrap().name, "House Sonnet");
        let native = native(
            Driver::Claude,
            reported("2.1.352", &rows),
            &config(None, Some("odd"), &[]),
        );
        assert_eq!(native.model.as_deref(), Some("large"));
        assert_eq!(native.effort, None);
    }

    #[test]
    fn a_cloud_gets_the_id_it_knows() {
        let rows = vec![row("opus", "us.anthropic.claude-opus-4-6-v1:0")];
        let native = native(
            Driver::Claude,
            reported("2.1.352", &rows),
            &config(Some("claude-opus-4-6"), None, &[]),
        );
        assert_eq!(native.model.as_deref(), Some("opus[1m]"));
    }

    #[test]
    fn options_reach_claude_code_in_its_own_words() {
        let rows = own_rows();
        let ask = |model: &str, effort: Option<&str>, options: &[(&str, &str)]| {
            native(
                Driver::Claude,
                reported("2.1.352", &rows),
                &config(Some(model), effort, options),
            )
        };
        let old = ask("claude-opus-4-6", Some("max"), &[("fast", "on")]);
        assert_eq!(old.model.as_deref(), Some("claude-opus-4-6[1m]"));
        assert_eq!(old.effort.as_deref(), Some("max"));
        assert_eq!(old.tuning.fast, Some(true));
        let small = ask("claude-opus-4-6", None, &[("context", "200k")]);
        assert_eq!(small.model.as_deref(), Some("claude-opus-4-6"));
        assert_eq!(small.effort.as_deref(), Some("high"));

        let alias = ask("Opus", None, &[]);
        assert_eq!(alias.model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(alias.effort.as_deref(), Some("medium"));
        assert_eq!(alias.tuning, Tuning::default());

        let deep = ask("claude-opus-5-5", Some("high"), &[("ultracode", "on")]);
        assert_eq!(deep.effort.as_deref(), Some("high"));
        assert_eq!(deep.tuning.ultracode, Some(true));
        // What a model does not have is not asked for.
        let haiku = ask(
            "haiku-4.5",
            Some("max"),
            &[("fast", "on"), ("thinking", "off")],
        );
        assert_eq!(haiku.effort, None);
        assert_eq!(
            (haiku.tuning.fast, haiku.tuning.thinking),
            (None, Some(false))
        );

        // Levels with another name, and the one that is said in the message.
        assert_eq!(
            ask("claude-opus-4-7", Some("xhigh"), &[]).effort.as_deref(),
            Some("max")
        );
        assert_eq!(
            ask("claude-sonnet-4-6", Some("max"), &[]).effort.as_deref(),
            Some("high")
        );
        let said = ask("claude-sonnet-4-6", Some("ultrathink"), &[]);
        assert_eq!(said.effort.as_deref(), Some("high"));
        assert!(said.tuning.ultrathink);
    }

    #[test]
    fn a_model_typed_by_hand_goes_as_it_is() {
        let rows = own_rows();
        let typed = native(
            Driver::Claude,
            reported("2.1.352", &rows),
            &config(Some("claude-next[1m]"), Some("max"), &[("fast", "on")]),
        );
        assert_eq!(typed.model.as_deref(), Some("claude-next[1m]"));
        assert_eq!(typed.effort.as_deref(), Some("max"));
        assert_eq!(typed.tuning, Tuning::default());
    }

    #[test]
    fn codex_keeps_its_list_and_learns_what_is_old() {
        let tier = ModelOption {
            id: SERVICE_TIER.into(),
            label: "Service Tier".into(),
            description: None,
            choices: vec![EffortInfo::new("default"), EffortInfo::new("fast")],
            default: "default".into(),
        };
        let rows = vec![
            ModelInfo {
                options: vec![tier],
                ..ModelInfo::new("gpt-6.2-sol")
            },
            ModelInfo::new("gpt-5.5"),
        ];
        let manifest = Manifest::bundled();
        let old = manifest.offer(Driver::Codex, reported("0.160.0", &rows));
        assert_eq!(ids(&old.models), ["gpt-6.2-sol", "gpt-5.5"]);
        assert_eq!((old.models[0].legacy, old.models[1].legacy), (false, true));
        assert_eq!(old.default.as_deref(), Some("gpt-6.2-sol"));
        let waiting: Vec<_> = old.waiting.iter().map(|model| model.id.as_str()).collect();
        // Luna runs on this version: if it is not listed, the account does not have it.
        assert_eq!(waiting, ["gpt-6.3-astra"]);
        assert!(
            manifest
                .offer(Driver::Codex, reported("0.177.3", &rows))
                .waiting
                .is_empty()
        );

        let mut newer = rows.clone();
        newer.push(ModelInfo::new("gpt-6.3-astra"));
        let offer = manifest.offer(Driver::Codex, reported("0.177.3", &newer));
        assert_eq!(offer.default.as_deref(), Some("gpt-6.3-astra"));

        let fast = config(Some("gpt-6.2-sol"), None, &[("service_tier", "fast")]);
        let native = native(Driver::Codex, reported("0.177.3", &rows), &fast);
        assert_eq!(native.tuning.service_tier.as_deref(), Some("fast"));
    }

    #[test]
    fn other_agents_are_left_alone() {
        let rows = vec![ModelInfo::new("a/b")];
        let offer = Manifest::bundled().offer(Driver::Acp, reported("1", &rows));
        assert_eq!(
            (offer.models, offer.default.as_deref()),
            (rows, Some("a/b"))
        );
        let asked = native(
            Driver::Acp,
            Reported::default(),
            &config(None, Some("x"), &[]),
        );
        assert_eq!((asked.model, asked.effort.as_deref()), (None, Some("x")));
    }

    #[test]
    fn a_list_that_contradicts_itself_is_refused() {
        let with = |from: &str, to: &str| Manifest::parse(BUNDLED.replacen(from, to, 1).as_bytes());
        assert!(matches!(
            with("\"version\": 1", "\"version\": 2"),
            Err(ManifestError::Version(2))
        ));
        assert!(
            matches!(with("\"default\": \"claude-opus-5-6\"", "\"default\": \"x\""), Err(ManifestError::Unknown(id)) if id == "x")
        );
        assert!(matches!(
            with(
                "{\"id\": \"claude-sonnet-5-6\"",
                "{\"id\": \"claude-opus-5-6\""
            ),
            Err(ManifestError::Twice(_))
        ));
        assert!(matches!(
            with("\"profile\": \"opus-5-6\"", "\"profile\": \"x\""),
            Err(ManifestError::Unknown(_))
        ));
        assert!(matches!(Manifest::parse(b""), Err(ManifestError::Json(_))));
        let (old, new) = (
            Manifest::bundled(),
            with("2026-12-21", "2027-01-02").unwrap(),
        );
        assert!(new.is_newer_than(&old) && !old.is_newer_than(&new) && !old.is_newer_than(&old));
    }

    #[test]
    fn what_clouds_and_windows_add_to_an_id_is_taken_off() {
        for (id, expected) in [
            ("claude-opus-4-6[1m]", "claude-opus-4-6"),
            ("claude-opus-4-6", "claude-opus-4-6"),
            ("[]", ""),
            ("]", "]"),
            ("é[1m]", "é"),
        ] {
            assert_eq!(bare(id), expected, "{id}");
        }
        for (id, expected) in [
            ("us.anthropic.claude-opus-4-6-v1", "claude-opus-4-6"),
            ("anthropic.claude-opus-4-6-v1:0", "claude-opus-4-6"),
            ("claude-opus-4-6@20251117", "claude-opus-4-6"),
            ("claude-vision", "claude-vision"),
            ("notanthropic.x", "notanthropic.x"),
            ("m-v1:", "m-v1:"),
        ] {
            assert_eq!(undecorated(id), expected, "{id}");
        }
        assert_eq!(undated("claude-opus-4-5-20251101"), "claude-opus-4-5");
        assert_eq!(
            undated("claude-opus-4-5-2025110"),
            "claude-opus-4-5-2025110"
        );
    }
}

//! The model, reasoning effort and mode an agent lets the client choose.
//!
//! Agents advertise them as config options with a category, or, older ones, as `models`
//! and `modes`. Which options exist can change when one is set: a model without
//! reasoning has no effort option.

use crate::text::{cut, plain};
use rustycrew_proto::{EffortInfo, ModelInfo};
use serde_json::Value;

const NAME_CHARS: usize = 200;
const DESCRIPTION_CHARS: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Model,
    Effort,
    Mode,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Model, Self::Effort, Self::Mode];

    fn category(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Effort => "thought_level",
            Self::Mode => "mode",
        }
    }

    /// For sentences shown to the user.
    pub fn what(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Effort => "reasoning effort",
            Self::Mode => "planning mode",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Choice {
    pub value: String,
    pub name: String,
    pub description: Option<String>,
}

/// How a setting is changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// `session/set_config_option` with this option id.
    Option(String),
    /// `session/set_model` or `session/set_mode`: the method, and the field that holds the value.
    Legacy {
        method: &'static str,
        field: &'static str,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Setting {
    pub source: Source,
    pub choices: Vec<Choice>,
    pub current: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Settings {
    model: Option<Setting>,
    effort: Option<Setting>,
    mode: Option<Setting>,
    /// The levels the effort option had when it last existed.
    efforts: Vec<EffortInfo>,
    /// The model the agent reports may not be the one it runs, so a chosen one is sent even
    /// when both read the same.
    pub confirm_model: bool,
}

/// What the agent started with: what "no choice" means.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Initial {
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
}

/// What the user chose. `None` means whatever the agent started with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Wanted {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub plan: bool,
}

impl Wanted {
    pub fn new(model: Option<String>, effort: Option<String>, plan: bool) -> Self {
        // `default` is how agents list "no choice". It is not a value to send.
        let chosen = |value: Option<String>| value.filter(|v| !v.is_empty() && v != "default");
        Self {
            model: chosen(model),
            effort: chosen(effort),
            plan,
        }
    }
}

/// One call to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Change {
    pub kind: Kind,
    pub value: String,
    pub source: Source,
}

impl Settings {
    pub fn from_session(result: &Value) -> Self {
        let mut settings = Self::default();
        settings.replace_options(&result["configOptions"]);
        if settings.model.is_none() {
            let source = Source::Legacy {
                method: "session/set_model",
                field: "modelId",
            };
            settings.model = legacy(
                &result["models"],
                "currentModelId",
                "availableModels",
                "modelId",
                source,
            );
        }
        if settings.mode.is_none() {
            let source = Source::Legacy {
                method: "session/set_mode",
                field: "modeId",
            };
            settings.mode = legacy(
                &result["modes"],
                "currentModeId",
                "availableModes",
                "id",
                source,
            );
        }
        settings
    }

    pub fn initial(&self) -> Initial {
        let current = |setting: &Option<Setting>| setting.as_ref().map(|s| s.current.clone());
        Initial {
            model: current(&self.model),
            effort: current(&self.effort),
            mode: current(&self.mode),
        }
    }

    fn get(&self, kind: Kind) -> Option<&Setting> {
        match kind {
            Kind::Model => &self.model,
            Kind::Effort => &self.effort,
            Kind::Mode => &self.mode,
        }
        .as_ref()
    }

    fn slot(&mut self, kind: Kind) -> &mut Option<Setting> {
        match kind {
            Kind::Model => &mut self.model,
            Kind::Effort => &mut self.effort,
            Kind::Mode => &mut self.mode,
        }
    }

    /// Takes the full list of config options an agent sent. Returns whether it was one.
    pub fn replace_options(&mut self, list: &Value) -> bool {
        let Some(list) = list.as_array() else {
            return false;
        };
        for kind in Kind::ALL {
            let found = list
                .iter()
                .filter(|option| option["category"] == kind.category())
                .find_map(option_setting);
            match found {
                Some(found) => *self.slot(kind) = Some(found),
                // Gone with the option, unless the setting never came from one.
                None if matches!(self.get(kind), Some(s) if matches!(s.source, Source::Option(_))) =>
                {
                    *self.slot(kind) = None;
                }
                None => {}
            }
        }
        if let Some(effort) = &self.effort {
            self.efforts = effort_levels(effort);
        }
        true
    }

    /// Records a change the agent accepted without sending the new options.
    pub fn set_current(&mut self, kind: Kind, value: &str) {
        if let Some(setting) = self.slot(kind) {
            setting.current = value.to_owned();
        }
    }

    /// The models to list and the one in use. `None` when the agent has no choice.
    pub fn models(&self) -> Option<(Vec<ModelInfo>, Option<String>)> {
        let setting = self.model.as_ref()?;
        let own = self.effort.as_ref().map(effort_levels);
        let models = setting
            .choices
            .iter()
            .map(|choice| ModelInfo {
                id: choice.value.clone(),
                name: choice.name.clone(),
                description: choice.description.clone(),
                // Only the model in use shows its own levels.
                efforts: match (&own, choice.value == setting.current) {
                    (Some(own), true) => own.clone(),
                    (None, true) => Vec::new(),
                    (_, false) => self.efforts.clone(),
                },
                aliases: Vec::new(),
                legacy: false,
                options: Vec::new(),
            })
            .collect();
        Some((models, Some(setting.current.clone())))
    }

    /// The next call that brings the agent closer to what is wanted, if any. Each value is
    /// tried once, so an agent that ignores a change cannot make this loop. Things that
    /// cannot be done are explained in `notes`.
    pub fn next_change(
        &self,
        wanted: &Wanted,
        initial: &Initial,
        tried: &mut Vec<(Kind, String)>,
        notes: &mut Vec<String>,
    ) -> Option<Change> {
        for kind in Kind::ALL {
            let (explicit, target) = match kind {
                Kind::Model => (
                    wanted.model.is_some(),
                    wanted.model.clone().or(initial.model.clone()),
                ),
                Kind::Effort => (
                    wanted.effort.is_some(),
                    wanted.effort.clone().or(initial.effort.clone()),
                ),
                Kind::Mode if wanted.plan => (true, self.plan_value()),
                Kind::Mode => (false, initial.mode.clone()),
            };
            let Some(target) = target else {
                // Without its planning mode the agent gets no prompt, which says why.
                if explicit && kind != Kind::Mode {
                    note_once(tried, notes, kind, "", || {
                        format!("This agent has no {}.", kind.what())
                    });
                }
                continue;
            };
            let Some(setting) = self.get(kind) else {
                if explicit {
                    note_once(tried, notes, kind, &target, || {
                        format!(
                            "This agent does not let RustyCrew choose its {}.",
                            kind.what()
                        )
                    });
                }
                continue;
            };
            let unsure = explicit && kind == Kind::Model && self.confirm_model;
            if setting.current == target && !unsure {
                continue;
            }
            if !setting.choices.iter().any(|choice| choice.value == target) {
                if explicit {
                    note_once(tried, notes, kind, &target, || {
                        format!(
                            "{} is not a {} this agent offers: it keeps using {}.",
                            cut(&target, NAME_CHARS),
                            kind.what(),
                            cut(&setting.current, NAME_CHARS)
                        )
                    });
                }
                continue;
            }
            let attempt = (kind, target.clone());
            if tried.contains(&attempt) {
                continue;
            }
            tried.push(attempt);
            return Some(Change {
                kind,
                value: target,
                source: setting.source.clone(),
            });
        }
        None
    }

    pub fn can_plan(&self) -> bool {
        self.plan_value().is_some()
    }

    /// The agent says that it is in its planning mode.
    pub fn is_planning(&self) -> bool {
        let current = self.mode.as_ref().map(|mode| &mode.current);
        current.is_some() && current == self.plan_value().as_ref()
    }

    /// The mode that makes the agent plan before it acts.
    fn plan_value(&self) -> Option<String> {
        let mode = self.mode.as_ref()?;
        let plan = mode
            .choices
            .iter()
            // GitHub Copilot names its modes by URL: `…/session-modes#plan`.
            .find(|choice| {
                let name = choice.value.rsplit('#').next().unwrap_or_default();
                name.eq_ignore_ascii_case("plan")
            })?;
        Some(plan.value.clone())
    }
}

fn note_once(
    tried: &mut Vec<(Kind, String)>,
    notes: &mut Vec<String>,
    kind: Kind,
    value: &str,
    note: impl FnOnce() -> String,
) {
    let key = (kind, value.to_owned());
    if !tried.contains(&key) {
        tried.push(key);
        notes.push(note());
    }
}

/// The levels to offer: the agent's "default" is the absence of a choice.
fn effort_levels(setting: &Setting) -> Vec<EffortInfo> {
    setting
        .choices
        .iter()
        .filter(|choice| !choice.value.eq_ignore_ascii_case("default"))
        .map(|choice| EffortInfo {
            label: choice.name.clone(),
            description: choice.description.clone(),
            ..EffortInfo::new(choice.value.clone())
        })
        .collect()
}

/// A selection among values. Other types of option are not for the client to set.
fn option_setting(option: &Value) -> Option<Setting> {
    let id = option["id"].as_str().filter(|id| !id.is_empty())?;
    if option["type"].as_str().is_some_and(|kind| kind != "select") {
        return None;
    }
    let current = option["currentValue"].as_str()?.to_owned();
    let mut choices = Vec::new();
    collect(&option["options"], "value", &mut choices);
    Some(Setting {
        source: Source::Option(id.to_owned()),
        choices,
        current,
    })
}

fn legacy(state: &Value, current: &str, list: &str, id: &str, source: Source) -> Option<Setting> {
    let current = state[current].as_str()?.to_owned();
    let mut choices = Vec::new();
    collect(&state[list], id, &mut choices);
    Some(Setting {
        source,
        choices,
        current,
    })
}

/// Choices, which may be grouped. `id` names the field holding the value.
fn collect(list: &Value, id: &str, into: &mut Vec<Choice>) {
    for entry in list.as_array().into_iter().flatten() {
        if entry["options"].is_array() {
            collect(&entry["options"], id, into);
            continue;
        }
        let text = |value: &Value, max| {
            let text = cut(&plain(value.as_str().unwrap_or_default()), max)
                .trim()
                .to_owned();
            Some(text).filter(|text| !text.is_empty())
        };
        let Some(value) = entry[id].as_str().filter(|value| !value.is_empty()) else {
            continue;
        };
        if into.iter().any(|known| known.value == value) {
            continue;
        }
        into.push(Choice {
            value: value.to_owned(),
            name: text(&entry["name"], NAME_CHARS).unwrap_or_else(|| value.to_owned()),
            description: text(&entry["description"], DESCRIPTION_CHARS),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::efforts;
    use serde_json::json;

    fn options(model: &str, with_effort: bool) -> Value {
        let mut list = vec![json!({
            "id": "model", "name": "Model", "category": "model", "type": "select",
            "currentValue": model,
            "options": [
                { "value": "large", "name": "Large" },
                { "group": "cheap", "name": "Cheap", "options": [{ "value": "small", "name": "Small", "description": "Fast" }] },
            ],
        })];
        if with_effort {
            list.push(json!({
                "id": "effort", "category": "thought_level", "type": "select", "currentValue": "default",
                "options": [{ "value": "low" }, { "value": "high" }, { "value": "default", "name": "Default" }],
            }));
        }
        list.push(json!({
            "id": "mode", "category": "mode", "type": "select", "currentValue": "build",
            "options": [{ "value": "build" }, { "value": "Plan", "name": "Plan" }],
        }));
        list.push(json!({ "id": "verbose", "type": "boolean", "currentValue": false }));
        list.into()
    }

    fn settings(model: &str, with_effort: bool) -> Settings {
        Settings::from_session(
            &json!({ "sessionId": "s", "configOptions": options(model, with_effort) }),
        )
    }

    fn change(
        settings: &Settings,
        wanted: &Wanted,
        initial: &Initial,
    ) -> (Option<Change>, Vec<String>, usize) {
        let (mut tried, mut notes) = (Vec::new(), Vec::new());
        let found = settings.next_change(wanted, initial, &mut tried, &mut notes);
        (found, notes, tried.len())
    }

    #[test]
    fn options_are_read_flat_and_grouped() {
        let settings = settings("large", true);
        let (models, current) = settings.models().unwrap();
        assert_eq!(current.as_deref(), Some("large"));
        let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["large", "small"]);
        assert_eq!(models[1].description.as_deref(), Some("Fast"));
        assert_eq!(
            efforts::ids(&models[0].efforts),
            ["low", "high"],
            "the default level is no level"
        );
        assert_eq!(
            efforts::ids(&models[1].efforts),
            ["low", "high"],
            "others show the same levels"
        );
        assert_eq!(settings.initial().mode.as_deref(), Some("build"));
    }

    #[test]
    fn a_model_without_effort_removes_the_option_and_remembers_it() {
        let mut settings = settings("large", true);
        assert!(settings.replace_options(&options("small", false)));
        let (models, current) = settings.models().unwrap();
        assert_eq!(current.as_deref(), Some("small"));
        assert!(models[1].efforts.is_empty(), "the model in use has none");
        assert_eq!(
            efforts::ids(&models[0].efforts),
            ["low", "high"],
            "the others keep theirs"
        );
        assert!(
            !settings.replace_options(&json!(null)),
            "not a list: nothing changes"
        );
        assert_eq!(settings.models().unwrap().1.as_deref(), Some("small"));
    }

    #[test]
    fn legacy_models_and_modes() {
        let settings = Settings::from_session(&json!({
            "models": { "currentModelId": "a", "availableModels": [{ "modelId": "a", "name": "A" }, { "modelId": "b" }] },
            "modes": { "currentModeId": "code", "availableModes": [{ "id": "code", "name": "Code" }, { "id": "plan" }] },
        }));
        let (models, _) = settings.models().unwrap();
        assert_eq!((models[1].id.as_str(), models[1].name.as_str()), ("b", "b"));
        assert_eq!(
            settings.mode.as_ref().unwrap().source,
            Source::Legacy {
                method: "session/set_mode",
                field: "modeId"
            }
        );
        assert_eq!(settings.plan_value().as_deref(), Some("plan"));
        let mut legacy = settings.clone();
        assert!(legacy.replace_options(&options("large", true)));
        assert_eq!(
            legacy.mode.as_ref().unwrap().source,
            Source::Option("mode".to_owned())
        );
    }

    #[test]
    fn malformed_options_are_skipped() {
        let settings = Settings::from_session(&json!({
            "configOptions": [
                { "id": "model", "category": "model", "type": "select", "currentValue": 3, "options": [] },
                { "category": "mode", "type": "select", "currentValue": "a", "options": [] },
                { "id": "m", "category": "mode", "type": "select", "currentValue": "a",
                  "options": [{ "name": "no value" }, { "value": "" }, { "value": "a" }, { "value": "a" }, 7] },
            ],
        }));
        assert!(settings.models().is_none());
        assert_eq!(settings.mode.as_ref().unwrap().choices.len(), 1);
        assert!(Settings::from_session(&json!({})).models().is_none());
        assert!(
            Settings::from_session(&json!({ "configOptions": "no" }))
                .models()
                .is_none()
        );
    }

    #[test]
    fn long_names_are_cut_between_characters() {
        let long = "é".repeat(NAME_CHARS + 5);
        let settings = Settings::from_session(&json!({ "models": {
            "currentModelId": "a", "availableModels": [{ "modelId": "a", "name": long }] } }));
        let name = &settings.models().unwrap().0[0].name;
        assert_eq!(name.chars().count(), NAME_CHARS);
    }

    #[test]
    fn changes_follow_the_wish_one_at_a_time() {
        let settings = settings("large", true);
        let initial = settings.initial();
        let wanted = Wanted::new(Some("small".into()), Some("high".into()), false);
        let (found, notes, _) = change(&settings, &wanted, &initial);
        let found = found.unwrap();
        assert_eq!((found.kind, found.value.as_str()), (Kind::Model, "small"));
        assert_eq!(found.source, Source::Option("model".to_owned()));
        assert!(notes.is_empty());

        let (mut tried, mut notes) = (Vec::new(), Vec::new());
        let first = settings
            .next_change(&wanted, &initial, &mut tried, &mut notes)
            .unwrap();
        // The agent answered but still reports the old model: it is not asked again.
        let second = settings
            .next_change(&wanted, &initial, &mut tried, &mut notes)
            .unwrap();
        assert_eq!((first.kind, second.kind), (Kind::Model, Kind::Effort));
        assert!(
            settings
                .next_change(&wanted, &initial, &mut tried, &mut notes)
                .is_none()
        );
    }

    #[test]
    fn nothing_wanted_changes_nothing_and_undoing_restores_the_start() {
        let mut current = settings("large", true);
        let initial = current.initial();
        assert!(change(&current, &Wanted::default(), &initial).0.is_none());
        current.set_current(Kind::Model, "small");
        let (found, _, _) = change(&current, &Wanted::default(), &initial);
        assert_eq!(found.unwrap().value, "large");
        current.set_current(Kind::Model, "large");
        current.set_current(Kind::Mode, "Plan");
        let (found, _, _) = change(&current, &Wanted::default(), &initial);
        assert_eq!(
            found.unwrap().value,
            "build",
            "plan mode ends with the plan wish"
        );
    }

    #[test]
    fn the_default_sentinel_is_no_choice() {
        let wanted = Wanted::new(Some("default".into()), Some(String::new()), false);
        assert_eq!(wanted, Wanted::default());
    }

    #[test]
    fn plan_selects_the_plan_mode_whatever_its_case() {
        let settings = settings("large", true);
        let wanted = Wanted::new(None, None, true);
        let (found, _, _) = change(&settings, &wanted, &settings.initial());
        let found = found.unwrap();
        assert_eq!((found.kind, found.value.as_str()), (Kind::Mode, "Plan"));
    }

    #[test]
    fn a_plan_mode_named_by_url_is_found() {
        let plan_of = |value: &str| {
            Settings::from_session(&json!({ "modes": {
                "currentModeId": "a",
                "availableModes": [{ "id": "a" }, { "id": value }],
            } }))
            .plan_value()
        };
        let url = "https://agentclientprotocol.com/protocol/session-modes#plan";
        assert_eq!(plan_of(url).as_deref(), Some(url));
        assert_eq!(plan_of("x#PLAN").as_deref(), Some("x#PLAN"));
        assert_eq!(plan_of("x#planner"), None);
        assert_eq!(plan_of("plan#"), None);
        assert_eq!(plan_of("#"), None);
    }

    #[test]
    fn an_unconfirmed_model_is_sent_once_even_when_reported() {
        let mut settings = settings("large", false);
        settings.confirm_model = true;
        let initial = settings.initial();
        assert!(change(&settings, &Wanted::default(), &initial).0.is_none());
        let wanted = Wanted::new(Some("large".into()), None, false);
        let (mut tried, mut notes) = (Vec::new(), Vec::new());
        let sent = settings.next_change(&wanted, &initial, &mut tried, &mut notes);
        assert_eq!(sent.unwrap().value, "large");
        let again = settings.next_change(&wanted, &initial, &mut tried, &mut notes);
        assert!(again.is_none());
    }

    #[test]
    fn what_cannot_be_done_is_said_once() {
        let settings = settings("large", true);
        let initial = settings.initial();
        let wanted = Wanted::new(Some("huge".into()), None, false);
        let (mut tried, mut notes) = (Vec::new(), Vec::new());
        for _ in 0..3 {
            assert!(
                settings
                    .next_change(&wanted, &initial, &mut tried, &mut notes)
                    .is_none()
            );
        }
        assert_eq!(
            notes,
            ["huge is not a model this agent offers: it keeps using large."]
        );

        let bare = Settings::default();
        let wanted = Wanted::new(Some("x".into()), Some("high".into()), true);
        let (mut tried, mut notes) = (Vec::new(), Vec::new());
        bare.next_change(&wanted, &Initial::default(), &mut tried, &mut notes);
        assert_eq!(
            notes,
            [
                "This agent does not let RustyCrew choose its model.",
                "This agent does not let RustyCrew choose its reasoning effort.",
            ],
            "the missing planning mode is told by the turn that is refused"
        );
        assert!(!bare.can_plan() && !bare.is_planning());
        let mut settings = settings;
        assert!(settings.can_plan() && !settings.is_planning());
        settings.set_current(Kind::Mode, "Plan");
        assert!(settings.is_planning());
    }
}

//! The models of an agent, all from what it reports, and a [`RunConfig`] in its words.

use crate::{Tuning, efforts, probe::text};
use rustycrew_proto::*;
use serde_json::Value;
use std::collections::HashSet;

const FAST: &str = "fast";
const THINKING: &str = "thinking";
const ULTRACODE: &str = ModelOption::ULTRACODE;
pub(crate) const SERVICE_TIER: &str = "service_tier";
/// The row of Claude Code that stands for no choice.
const DEFAULT: &str = "default";
const CLAUDE: &str = "claude-";

/// A [`RunConfig`] in the words of the agent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Native {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub tuning: Tuning,
}

/// What to ask the agent for. `models` and `default` are what it reported. A model it does not
/// list goes as it is, and a choice that the model does not have is left out. Without a chosen
/// model none is named: the user may have set another one in the program itself.
pub fn native(
    driver: Driver,
    models: &[ModelInfo],
    default: Option<&str>,
    config: &RunConfig,
) -> Native {
    if matches!(driver, Driver::Acp | Driver::Unknown) {
        return Native {
            model: config.model.clone(),
            effort: config.effort.clone(),
            tuning: Tuning::default(),
        };
    }
    let wanted = config.model.as_deref().or(default);
    let known = wanted.and_then(|id| ModelInfo::find(models, id));
    let efforts = known.map_or_else(|| every_effort(models), |model| model.efforts.clone());
    let has = |effort: &String| models.is_empty() || efforts.iter().any(|own| own.id == *effort);
    let option = |id: &str| {
        let option = known?.options.iter().find(|option| option.id == id)?;
        Some(option.value(&config.options))
    };
    let is_on = |id: &str| option(id).map(|value| value == ModelOption::ON);
    Native {
        model: config
            .model
            .as_ref()
            .map(|own| known.map_or(own, |model| &model.id).clone()),
        effort: config.effort.clone().filter(has),
        tuning: Tuning {
            fast: is_on(FAST),
            // On is what the program does by itself, unless the user's own settings say no.
            thinking: is_on(THINKING).filter(|on| !on),
            ultracode: is_on(ULTRACODE).or_else(|| {
                // Not asked yet which models have it. The session tells if this one does not.
                let chosen = config
                    .options
                    .get(ULTRACODE)
                    .filter(|_| models.is_empty())?;
                Some(chosen == ModelOption::ON)
            }),
            service_tier: option(SERVICE_TIER).map(str::to_owned),
        },
    }
}

/// A model added by hand. Nobody knows what it takes, so it has every level of the agent.
pub fn typed(driver: Driver, models: &[ModelInfo], id: &str) -> ModelInfo {
    let has_levels = matches!(driver, Driver::Claude | Driver::Codex);
    ModelInfo {
        efforts: if has_levels {
            every_effort(models)
        } else {
            Vec::new()
        },
        ..ModelInfo::new(id)
    }
}

/// One row of the list of Claude Code.
struct Row<'a> {
    value: String,
    /// The model it runs, `value` itself when the program does not say.
    resolved: String,
    json: &'a Value,
}

fn claude_rows(list: &Value) -> Vec<Row<'_>> {
    let rows = list.as_array().into_iter().flatten();
    rows.filter_map(|json| {
        let value = text(&json["value"])?;
        let resolved = text(&json["resolvedModel"]).unwrap_or_else(|| value.clone());
        Some(Row {
            value,
            resolved,
            json,
        })
    })
    .collect()
}

/// `opus` and the model it stands for are one model.
pub(crate) fn claude_models(list: &Value) -> Vec<ModelInfo> {
    let rows = claude_rows(list);
    let mut models: Vec<ModelInfo> = Vec::new();
    for row in rows.iter().filter(|row| row.value != DEFAULT) {
        let model = row.model(&rows);
        let Some(known) = models.iter_mut().find(|known| known.id == model.id) else {
            models.push(model);
            continue;
        };
        if row.value == model.id {
            known.name = model.name;
        }
        known.legacy &= model.legacy;
        for alias in model.aliases {
            if !known.is(&alias) {
                known.aliases.push(alias);
            }
        }
    }
    one_meaning_each(&mut models);
    models
}

/// `opusplan` runs Sonnet, but the id of Sonnet means Sonnet: a name belongs to the model that
/// has it as its id, else to the first one.
fn one_meaning_each(models: &mut [ModelInfo]) {
    let mut taken: HashSet<String> = models.iter().map(|model| model.id.clone()).collect();
    for model in models {
        model.aliases.retain(|alias| taken.insert(alias.clone()));
    }
}

/// The model of the row that stands for no choice, if it is one of the list. The settings of
/// the user can say otherwise: only for versions that do not answer `get_settings`.
pub(crate) fn claude_default(list: &Value) -> Option<String> {
    let rows = claude_rows(list);
    let default = rows.iter().find(|row| row.value == DEFAULT)?;
    let same = |row: &&Row| row.value != DEFAULT && row.resolved == default.resolved;
    Some(rows.iter().find(same)?.id(&rows).to_owned())
}

impl Row<'_> {
    /// What to ask for: the model itself where the row is only a name for the newest one of a
    /// family, so that a thread keeps it after an update. Anywhere else the value of the row,
    /// since clouds and gateways may refuse the other one.
    fn id(&self, all: &[Row]) -> &str {
        let (value, resolved) = (split(&self.value), split(&self.resolved));
        let is_family = is_plain(resolved.0)
            && resolved
                .0
                .strip_prefix(CLAUDE)
                .is_some_and(|rest| rest.split('-').any(|word| word == value.0));
        let is_named =
            !resolved.0.starts_with(CLAUDE) && all.iter().any(|other| other.value == self.resolved);
        if value.1 == resolved.1 && (is_family || is_named) {
            &self.resolved
        } else {
            &self.value
        }
    }

    fn model(&self, all: &[Row]) -> ModelInfo {
        let id = self.id(all);
        let (resolved, window) = split(&self.resolved);
        let plain = undated(undecorated(resolved));
        let mut aliases = Vec::new();
        if split(&self.value).1 == window {
            for name in [
                self.value.clone(),
                self.resolved.clone(),
                format!("{plain}{window}"),
            ] {
                if name != id && !aliases.contains(&name) {
                    aliases.push(name);
                }
            }
        }
        let has = |field: &str| self.json[field] == true;
        let mut options = Vec::new();
        if has("supportsFastMode") {
            options.push(switch(FAST, "Fast Mode", ModelOption::OFF));
        }
        if has("supportsThinkingOff") {
            options.push(switch(THINKING, "Thinking", ModelOption::ON));
        }
        ModelInfo {
            name: self.name(plain),
            description: text(&self.json["description"]),
            efforts: efforts::read(&self.json["supportedEffortLevels"], &Value::Null),
            aliases,
            legacy: has("overflow"),
            options,
            ..ModelInfo::new(id)
        }
    }

    /// `Opus 5.6` reads "Claude Opus 5.6" when the id says so. Older versions only say `Opus`.
    fn name(&self, plain: &str) -> String {
        let shown = text(&self.json["displayName"]);
        let Some(model) = plain.strip_prefix(CLAUDE) else {
            return shown.unwrap_or_else(|| self.value.clone());
        };
        let Some(shown) = shown else {
            return format!("Claude {}", title(model));
        };
        let slug = shown.to_lowercase().replace([' ', '.'], "-");
        let is_family = model
            .strip_prefix(&slug)
            .is_some_and(|rest| rest.starts_with('-'));
        if is_family {
            format!("Claude {}", title(model))
        } else if slug.starts_with(model) {
            format!("Claude {shown}")
        } else {
            shown
        }
    }
}

/// `is_own` when the user turned it on in the program itself, for every session.
pub(crate) fn ultracode(is_own: bool) -> ModelOption {
    let default = if is_own {
        ModelOption::ON
    } else {
        ModelOption::OFF
    };
    ModelOption {
        description: Some(
            "Claude plans the work and shares it between many agents. Uses more tokens.".to_owned(),
        ),
        ..switch(ULTRACODE, "Ultracode", default)
    }
}

fn switch(id: &str, label: &str, default: &str) -> ModelOption {
    ModelOption {
        id: id.to_owned(),
        label: label.to_owned(),
        description: None,
        choices: Vec::new(),
        default: default.to_owned(),
    }
}

/// `opus-5-6` is "Opus 5.6".
fn title(model: &str) -> String {
    let is_number = |word: &str| word.bytes().all(|byte| byte.is_ascii_digit());
    let mut out = String::new();
    let mut after_number = false;
    for word in model.split('-').filter(|word| !word.is_empty()) {
        if !out.is_empty() {
            out.push(if after_number && is_number(word) {
                '.'
            } else {
                ' '
            });
        }
        after_number = is_number(word);
        let mut letters = word.chars();
        out.extend(letters.next().into_iter().flat_map(char::to_uppercase));
        out.push_str(letters.as_str());
    }
    out
}

/// `claude-opus-4-6[1m]` is the model and its window.
fn split(id: &str) -> (&str, &str) {
    match id.strip_suffix(']').and_then(|open| open.rfind('[')) {
        Some(at) => id.split_at(at),
        None => (id, ""),
    }
}

fn is_plain(id: &str) -> bool {
    undecorated(id) == id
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(value: &str, resolved: &str, name: &str) -> Value {
        json!({
            "value": value, "resolvedModel": resolved, "displayName": name,
            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
        })
    }

    /// Part of what 2.1.358 answers.
    fn own_rows() -> Value {
        let with = |mut row: Value, fields: &[&str]| {
            fields.iter().for_each(|field| row[*field] = true.into());
            row
        };
        let mut haiku = with(
            row(
                "claude-haiku-4-5-20251001",
                "claude-haiku-4-5-20251001",
                "Haiku 4.5",
            ),
            &["overflow", "supportsThinkingOff"],
        );
        haiku["supportedEffortLevels"].take();
        json!([
            row("default", "claude-opus-5-6", "Default (recommended)"),
            row("opus", "claude-opus-5-6", "Opus 5.6"),
            with(
                row("fable", "claude-fable-5-2", "Fable 5.2"),
                &["supportsFastMode"]
            ),
            with(
                row("claude-opus-5", "claude-opus-5", "Opus 5"),
                &["overflow", "supportsFastMode", "supportsThinkingOff"]
            ),
            haiku,
        ])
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

    fn ask(list: &Value, config: &RunConfig) -> Native {
        let default = claude_default(list);
        let models = claude_models(list);
        native(Driver::Claude, &models, default.as_deref(), config)
    }

    fn sent(list: &Value, model: &str) -> String {
        ask(list, &config(Some(model), None, &[])).model.unwrap()
    }

    fn named(list: &Value) -> Vec<(String, String)> {
        let models = claude_models(list).into_iter();
        models.map(|model| (model.id, model.name)).collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        let own = |(id, name): &(&str, &str)| ((*id).to_owned(), (*name).to_owned());
        expected.iter().map(own).collect()
    }

    #[test]
    fn an_alias_and_its_model_are_one_with_the_real_name() {
        let rows = own_rows();
        assert_eq!(
            named(&rows),
            pairs(&[
                ("claude-opus-5-6", "Claude Opus 5.6"),
                ("claude-fable-5-2", "Claude Fable 5.2"),
                ("claude-opus-5", "Claude Opus 5"),
                ("claude-haiku-4-5-20251001", "Claude Haiku 4.5"),
            ])
        );
        let models = claude_models(&rows);
        assert_eq!(models[0].aliases, ["opus"]);
        assert_eq!(models[3].aliases, ["claude-haiku-4-5"]);
        let legacy: Vec<_> = models.iter().map(|model| model.legacy).collect();
        assert_eq!(legacy, [false, false, true, true]);
        assert_eq!(claude_default(&rows).as_deref(), Some("claude-opus-5-6"));
    }

    #[test]
    fn a_model_has_the_options_it_reports_and_no_other() {
        let models = claude_models(&own_rows());
        let options = |at: usize| -> Vec<(&str, &str)> {
            let options = models[at].options.iter();
            options
                .map(|o| (o.id.as_str(), o.default.as_str()))
                .collect()
        };
        assert!(options(0).is_empty());
        assert_eq!(options(1), [("fast", "off")]);
        assert_eq!(options(2), [("fast", "off"), ("thinking", "on")]);
        assert_eq!(options(3), [("thinking", "on")]);
        assert_eq!(efforts::ids(&models[0].efforts).len(), 5);
        assert!(models[3].efforts.is_empty());
        let vague =
            json!([{ "value": "m", "supportsFastMode": "yes", "supportsThinkingOff": null }]);
        assert!(claude_models(&vague)[0].options.is_empty());
    }

    #[test]
    fn names_come_from_what_is_reported() {
        let name = |value: &str, resolved: &str, shown: Value| {
            let list = json!([{ "value": value, "resolvedModel": resolved, "displayName": shown }]);
            claude_models(&list).remove(0).name
        };
        for (value, resolved, shown, expected) in [
            ("opus", "claude-opus-5-6", json!("Opus"), "Claude Opus 5.6"),
            ("opus", "claude-opus-5-6", Value::Null, "Claude Opus 5.6"),
            (
                "opus",
                "claude-opus-5-6",
                json!("Claude Opus 5.6"),
                "Claude Opus 5.6",
            ),
            ("opus", "claude-opus-5-6", json!("My Opus"), "My Opus"),
            (
                "opusplan",
                "claude-opus-5-6",
                json!("Opus Plan"),
                "Opus Plan",
            ),
            (
                "opus[1m]",
                "claude-opus-4-6[1m]",
                json!("Opus 4.6 (1M context)"),
                "Claude Opus 4.6 (1M context)",
            ),
            (
                "opus",
                "us.anthropic.claude-opus-4-6-v1:0",
                json!("Opus 4.6"),
                "Claude Opus 4.6",
            ),
            (
                "x",
                "claude-3-5-sonnet-20241022",
                Value::Null,
                "Claude 3.5 Sonnet",
            ),
            ("house", "house-1", json!("House"), "House"),
            ("house", "house-1", Value::Null, "house"),
        ] {
            assert_eq!(name(value, resolved, shown), expected, "{value} {resolved}");
        }
    }

    #[test]
    fn the_same_family_with_another_window_is_another_model() {
        let list = json!([
            row("opus", "claude-opus-4-6", "Opus 4.6"),
            row("opus[1m]", "claude-opus-4-6[1m]", "Opus 4.6 (1M context)"),
            row("sonnet[1m]", "claude-sonnet-4-6", "Sonnet 4.6"),
        ]);
        let ids: Vec<_> = named(&list).into_iter().map(|(id, _)| id).collect();
        assert_eq!(
            ids,
            ["claude-opus-4-6", "claude-opus-4-6[1m]", "sonnet[1m]"]
        );
        assert_eq!(sent(&list, "opus[1m]"), "claude-opus-4-6[1m]");
        assert_eq!(sent(&list, "claude-sonnet-4-6"), "claude-sonnet-4-6");
    }

    #[test]
    fn a_gateway_keeps_its_own_models_and_default() {
        let list = json!([
            row("default", "house-large", "Default"),
            row("large", "house-large", "Large"),
            row("sonnet", "house-sonnet", "Sonnet"),
            row("house-sonnet", "house-sonnet", "House Sonnet"),
            row("proxy-opus", "claude-opus-5-5", "Proxy Opus"),
        ]);
        assert_eq!(
            named(&list),
            pairs(&[
                ("large", "Large"),
                ("house-sonnet", "House Sonnet"),
                ("proxy-opus", "Proxy Opus"),
            ])
        );
        assert_eq!(claude_default(&list).as_deref(), Some("large"));
        // The id of a row is no other name of another row.
        let sonnet_plan = json!([
            row("sonnet", "claude-sonnet-5-6", "Sonnet 5.6"),
            row("opusplan", "claude-sonnet-5-6", "Opus Plan"),
        ]);
        let models = claude_models(&sonnet_plan);
        assert_eq!(models[0].aliases, ["sonnet"]);
        assert!(models[1].aliases.is_empty());
        assert_eq!(sent(&sonnet_plan, "opusplan"), "opusplan");
        assert_eq!(sent(&list, "sonnet"), "house-sonnet");
        assert_eq!(sent(&list, "claude-opus-5-5"), "proxy-opus");
        let none = ask(&list, &config(None, Some("odd"), &[]));
        assert_eq!((none.model, none.effort), (None, None));
    }

    #[test]
    fn a_cloud_gets_the_id_the_program_gave() {
        for resolved in [
            "us.anthropic.claude-opus-4-6-v1:0",
            "claude-opus-4-6@20251117",
        ] {
            let list = json!([row("opus", resolved, "Opus 4.6")]);
            for asked in ["opus", "claude-opus-4-6", resolved] {
                assert_eq!(sent(&list, asked), "opus", "{resolved} {asked}");
            }
        }
    }

    #[test]
    fn a_choice_that_is_gone_is_not_sent() {
        let rows = own_rows();
        let old = [("fast", "on"), ("context", "1m"), ("ultracode", "on")];
        for effort in ["ultrathink", "", "gone"] {
            let asked = ask(&rows, &config(None, Some(effort), &old));
            assert_eq!(asked.model, None, "none was chosen");
            assert_eq!(asked.effort, None, "{effort}");
            assert_eq!(asked.tuning, Tuning::default());
        }
        let haiku = config(
            Some("claude-haiku-4-5"),
            Some("max"),
            &[("thinking", "off")],
        );
        let haiku = ask(&rows, &haiku);
        assert_eq!(haiku.effort, None);
        assert_eq!(
            (haiku.tuning.fast, haiku.tuning.thinking),
            (None, Some(false))
        );
        let on = config(Some("claude-haiku-4-5"), None, &[("thinking", "on")]);
        assert_eq!(ask(&rows, &on).tuning.thinking, None, "as without a choice");
        let fable = config(Some("fable"), Some("max"), &[("fast", "maybe")]);
        let fable = ask(&rows, &fable);
        assert_eq!(fable.model.as_deref(), Some("claude-fable-5-2"));
        assert_eq!(fable.effort.as_deref(), Some("max"));
        assert_eq!(fable.tuning.fast, Some(false));
    }

    #[test]
    fn ultracode_is_asked_of_the_models_that_have_it_and_is_off_in_so_many_words() {
        let rows = own_rows();
        let mut models = claude_models(&rows);
        models[0].options.push(ultracode(false));
        let ask = |models: &[ModelInfo], model: &str, value: Option<&str>| {
            let chosen: Vec<_> = value.map(|value| (ULTRACODE, value)).into_iter().collect();
            let config = config(Some(model), Some("low"), &chosen);
            native(Driver::Claude, models, None, &config)
                .tuning
                .ultracode
        };
        assert_eq!(ask(&models, "opus", Some("on")), Some(true));
        // Said even so: the settings of a project can turn it on.
        for off in [Some("off"), Some("maybe"), None] {
            assert_eq!(ask(&models, "opus", off), Some(false), "{off:?}");
        }
        assert_eq!(ask(&models, "claude-haiku-4-5", Some("on")), None);
        assert_eq!(ask(&models, "claude-typed", Some("on")), None);
        // Right after a start of the server.
        assert_eq!(ask(&[], "opus", Some("on")), Some(true));
        assert_eq!(ask(&[], "opus", Some("off")), Some(false));
        assert_eq!(ask(&[], "opus", None), None);

        models[0].options = vec![ultracode(true)];
        assert_eq!(ask(&models, "opus", None), Some(true), "the user's own way");
        assert_eq!(ask(&models, "opus", Some("off")), Some(false));
    }

    #[test]
    fn a_model_typed_by_hand_goes_as_it_is_with_its_effort() {
        let rows = own_rows();
        let typed_one = config(Some("claude-next[1m]"), Some("max"), &[("fast", "on")]);
        let asked = ask(&rows, &typed_one);
        assert_eq!(asked.model.as_deref(), Some("claude-next[1m]"));
        assert_eq!(asked.effort.as_deref(), Some("max"));
        assert_eq!(asked.tuning, Tuning::default());
        let gone = ask(&rows, &config(Some("claude-next"), Some("gone"), &[]));
        assert_eq!(gone.effort, None);

        let models = claude_models(&rows);
        let levels = typed(Driver::Claude, &models, "claude-next").efforts;
        assert_eq!(
            efforts::ids(&levels),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert!(typed(Driver::Acp, &models, "x").efforts.is_empty());
        assert!(typed(Driver::Codex, &[], "x").efforts.is_empty());
    }

    #[test]
    fn nothing_is_chosen_for_a_program_that_has_not_answered() {
        let none = native(Driver::Claude, &[], None, &config(None, None, &[]));
        assert_eq!(none, Native::default());
        for empty in [
            Value::Null,
            json!([]),
            json!({}),
            json!([{ "value": "" }, 3]),
        ] {
            assert!(claude_models(&empty).is_empty());
            assert_eq!(claude_default(&empty), None);
        }
        // Nobody can say yet that it is wrong.
        let early = config(Some("m"), Some("max"), &[]);
        let early = native(Driver::Claude, &[], None, &early);
        assert_eq!(early.effort.as_deref(), Some("max"));
    }

    #[test]
    fn a_default_that_is_not_listed_is_left_to_the_program() {
        let list = json!([
            row("default", "secret", "Default"),
            row("opus", "claude-opus-5-6", "Opus 5.6")
        ]);
        assert_eq!(claude_default(&list), None);
        // Nobody knows its levels, so any of those the others have may be asked for.
        let high = ask(&list, &config(None, Some("high"), &[]));
        assert_eq!((high.model, high.effort.as_deref()), (None, Some("high")));
    }

    #[test]
    fn codex_gets_the_speed_its_model_has() {
        let tier = ModelOption {
            choices: vec![EffortInfo::new("default"), EffortInfo::new("fast")],
            ..switch(SERVICE_TIER, "Service Tier", "default")
        };
        let models = [
            ModelInfo {
                options: vec![tier],
                efforts: vec![EffortInfo::new("low")],
                ..ModelInfo::new("a")
            },
            ModelInfo::new("b"),
        ];
        let ask = |model: Option<&str>, effort: &str| {
            let config = config(model, Some(effort), &[("service_tier", "fast")]);
            native(Driver::Codex, &models, Some("a"), &config)
        };
        let own = ask(None, "low");
        assert_eq!(own.model, None, "Codex may be set to another one");
        assert_eq!(own.effort.as_deref(), Some("low"));
        assert_eq!(own.tuning.service_tier.as_deref(), Some("fast"));
        assert_eq!(ask(Some("a"), "ultra").effort, None);
        assert_eq!(ask(Some("b"), "low").tuning.service_tier, None);
    }

    #[test]
    fn other_agents_are_left_alone() {
        let models = [ModelInfo::new("a/b")];
        let asked = config(None, Some("x"), &[]);
        let asked = native(Driver::Acp, &models, Some("a/b"), &asked);
        assert_eq!((asked.model, asked.effort.as_deref()), (None, Some("x")));
    }

    #[test]
    fn what_clouds_and_windows_add_to_an_id_is_taken_off() {
        for (id, expected) in [
            ("claude-opus-4-6[1m]", ("claude-opus-4-6", "[1m]")),
            ("claude-opus-4-6", ("claude-opus-4-6", "")),
            ("[]", ("", "[]")),
            ("]", ("]", "")),
            ("é[1m]", ("é", "[1m]")),
        ] {
            assert_eq!(split(id), expected, "{id}");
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

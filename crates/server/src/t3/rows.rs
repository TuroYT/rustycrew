//! The settings that both programs keep on the server, one row each.

use super::{
    Pick, Profile,
    agents::{Found, id_of},
    blocked, change, line,
    read::expand,
    text,
};
use crate::{
    api::settings::{MAX_SETTLE_DAYS, MAX_TEXT_CHARS, check_path, check_prefix},
    catalog,
};
use rustycrew_proto::*;
use serde_json::Value;
use std::collections::BTreeMap;

/// Changes the settings to the value T3 Code has, or says why it cannot.
type Set = fn(&mut Settings, &Value, &Context) -> Result<(), String>;

struct Row {
    id: &'static str,
    title: &'static str,
    /// What T3 Code has for it, if anything.
    find: fn(&Profile) -> Option<Value>,
    set: Set,
    show: fn(&Settings) -> String,
}

pub struct Context<'a> {
    profile: &'a Profile,
    found: &'a [Found],
}

/// What each setting of T3 Code becomes. Those that a browser keeps are in `prefs.rs`.
const ROWS: &[Row] = &[
    Row {
        id: "model",
        title: "Default agent and model",
        find: |profile| profile.get("defaultModelSelection").cloned(),
        set: |settings, value, context| {
            let config = &mut settings.default_config;
            *config = chosen_model(value, config.mode, context.found)?.for_another_thread();
            can_run(settings, &settings.default_config.agent)
        },
        show: |settings| model_words(&settings.default_config),
    },
    Row {
        id: "mode",
        title: "Permissions of new threads",
        find: |profile| profile.get("defaultRuntimeMode").cloned(),
        set: |settings, value, _| {
            settings.default_config.mode = mode(value)?;
            Ok(())
        },
        show: |settings| settings.default_config.mode.name().en.into(),
    },
    Row {
        id: "workspace",
        title: "Where new threads work",
        find: |profile| profile.get("defaultThreadEnvMode").cloned(),
        set: |settings, value, _| {
            settings.default_workspace = workspace(value)?;
            Ok(())
        },
        show: |settings| workspace_words(settings.default_workspace).into(),
    },
    Row {
        id: "branch-prefix",
        title: "Branch prefix",
        find: |profile| {
            // The other ways to name a branch do not use it.
            let mode = profile.get("branchNamingMode").and_then(text);
            let is_used = mode.is_none_or(|mode| mode == "static");
            profile.get("branchNamePrefix").filter(|_| is_used).cloned()
        },
        set: |settings, value, _| {
            // T3 Code writes the slash itself.
            let name = value.as_str().ok_or(NOT_READ)?.trim().trim_end_matches('/');
            settings.branch_prefix = match name {
                "" => String::new(),
                name => format!("{name}/"),
            };
            check_prefix(&settings.branch_prefix).map_err(|error| error.message)
        },
        show: |settings| or_empty(&settings.branch_prefix),
    },
    Row {
        id: "worktree-folder",
        title: "Worktree folder",
        find: |profile| profile.get("worktreesDirectory").cloned(),
        set: |settings, value, context| {
            let folder = value.as_str().ok_or(NOT_READ)?.trim();
            settings.worktree_root = expand(folder, &context.profile.home);
            check_path("The worktree folder", &settings.worktree_root, true)
                .map_err(|error| error.message)
        },
        show: |settings| match settings.worktree_root.as_str() {
            "" => "In the RustyCrew data folder".into(),
            folder => folder.into(),
        },
    },
    Row {
        id: "settle-after",
        title: "Settle idle threads",
        find: |profile| {
            // `null` is a choice of its own: never.
            let days = profile.settings.get("sidebarAutoSettleAfterDays")?;
            Some(if days.is_null() {
                0.into()
            } else {
                days.clone()
            })
        },
        set: |settings, value, _| {
            let days = value.as_u64().and_then(|days| u32::try_from(days).ok());
            let days = days.filter(|days| *days <= MAX_SETTLE_DAYS);
            settings.settle_after_days = days.ok_or(NOT_READ)?;
            Ok(())
        },
        show: |settings| match settings.settle_after_days {
            0 => "Never".into(),
            1 => "After 1 day".into(),
            days => format!("After {days} days"),
        },
    },
    Row {
        id: "settle-merged",
        title: "Settle when the pull request ends",
        find: |profile| profile.get("sidebarAutoSettleOnMerge").cloned(),
        set: |settings, value, _| {
            settings.settle_on_merge = value.as_bool().ok_or(NOT_READ)?;
            Ok(())
        },
        show: |settings| {
            if settings.settle_on_merge {
                "On"
            } else {
                "Off"
            }
            .into()
        },
    },
    Row {
        id: "writer",
        title: "Who writes commit messages, pull requests and titles",
        find: |profile| {
            let writer = profile.get("sourceControlWriterModelSelection");
            writer
                .or_else(|| profile.get("textGenerationModelSelection"))
                .cloned()
        },
        set: |settings, value, context| {
            let config = chosen_model(value, PermissionMode::default(), context.found)?;
            settings.writer = Some(WriterConfig {
                agent: config.agent.clone(),
                model: config.model,
            });
            can_run(settings, &config.agent)
        },
        show: |settings| match &settings.writer {
            None => "No agent".into(),
            Some(writer) => named(&writer.agent, writer.model.as_deref()),
        },
    },
    Row {
        id: "commit-instructions",
        title: "Commit and pull request instructions",
        find: |profile| {
            let style = profile.get("sourceControlWritingStyle")?;
            let mode = style.get("mode").and_then(text);
            let is_set =
                text(style).is_some() || mode.is_some_and(|mode| mode != "repo_conventions");
            is_set.then(|| style.clone())
        },
        set: |settings, value, _| {
            settings.commit_instructions = instructions(value).ok_or(
                "T3 Code uses a ready-made style here. Write it in your own words in Settings > Source control.",
            )?;
            let length = settings.commit_instructions.chars().count();
            if length > MAX_TEXT_CHARS {
                return Err(format!("They are longer than {MAX_TEXT_CHARS} characters."));
            }
            Ok(())
        },
        show: |settings| or_empty(&settings.commit_instructions),
    },
    Row {
        id: "favorites",
        title: "Starred models",
        find: |profile| profile.get("favorites").cloned(),
        set: |settings, value, context| {
            for favorite in value.as_array().ok_or(NOT_READ)? {
                let part = |key: &str| favorite.get(key).and_then(text);
                let (Some(instance), Some(model)) = (part("provider"), part("model")) else {
                    continue;
                };
                let Some(agent) = id_of(context.found, instance) else {
                    continue;
                };
                let favorite = FavoriteModel {
                    agent: agent.clone(),
                    model: model.to_owned(),
                };
                if !settings.favorite_models.contains(&favorite) {
                    settings.favorite_models.push(favorite);
                }
            }
            Ok(())
        },
        show: |settings| {
            let all = settings.favorite_models.iter();
            let all: Vec<&str> = all.map(|favorite| favorite.model.as_str()).collect();
            or_empty(&all.join(", "))
        },
    },
];

const NOT_READ: &str = "T3 Code has a value here that RustyCrew does not understand.";

fn or_empty(text: &str) -> String {
    if text.is_empty() { "None" } else { text }.to_owned()
}

fn named(agent: &AgentId, model: Option<&str>) -> String {
    match model {
        Some(model) => format!("{agent}, {model}"),
        None => agent.to_string(),
    }
}

/// `claude, opus, high effort, fast on`
pub(super) fn model_words(config: &RunConfig) -> String {
    let mut words = named(&config.agent, config.model.as_deref());
    if let Some(effort) = &config.effort {
        words.push_str(&format!(", {effort} effort"));
    }
    for (name, value) in &config.options {
        words.push_str(&format!(", {} {value}", name.replace('_', " ")));
    }
    words
}

pub(super) fn can_run(settings: &Settings, agent: &AgentId) -> Result<(), String> {
    if catalog::can_start(agent, settings) {
        return Ok(());
    }
    Err(format!(
        "It uses the agent {agent}, which is not turned on in RustyCrew. Import that agent too."
    ))
}

/// The options of models in T3 Code, and what they are called here.
const OPTIONS: [(&str, &str); 3] = [
    ("fastMode", "fast"),
    ("thinking", "thinking"),
    ("serviceTier", "service_tier"),
];

/// A model of T3 Code with its options. The id of the model is taken as it is.
pub(super) fn chosen_model(
    value: &Value,
    mode: PermissionMode,
    found: &[Found],
) -> Result<RunConfig, String> {
    let part = |key: &str| value.get(key).and_then(text);
    let instance = part("instanceId")
        .or_else(|| part("provider"))
        .ok_or(NOT_READ)?;
    let model = part("model").ok_or(NOT_READ)?;
    let agent = id_of(found, instance)
        .ok_or_else(|| format!("It uses {instance}, an agent that cannot be imported."))?;
    let mut config = RunConfig {
        agent: agent.clone(),
        model: Some(model.to_owned()),
        effort: None,
        mode,
        plan: false,
        options: BTreeMap::new(),
    };
    for (name, value) in options(value.get("options")) {
        if matches!(name, "effort" | "reasoningEffort") {
            // A level there, which stands for this one.
            let is_ultracode = value == ModelOption::ULTRACODE;
            config.effort = Some(if is_ultracode { "xhigh".into() } else { value });
            if is_ultracode {
                let on = ModelOption::ON.to_owned();
                config.options.insert(ModelOption::ULTRACODE.into(), on);
            }
        } else if let Some((_, known)) = OPTIONS.iter().find(|(id, _)| *id == name) {
            config.options.insert((*known).to_owned(), value);
        }
    }
    Ok(config)
}

/// A list of `{id, value}`, or an object in older versions.
fn options(value: Option<&Value>) -> Vec<(&str, String)> {
    let word = |value: &Value| match value {
        Value::Bool(on) => Some(
            if *on {
                ModelOption::ON
            } else {
                ModelOption::OFF
            }
            .to_owned(),
        ),
        value => text(value).map(str::to_owned),
    };
    match value {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|option| Some((text(option.get("id")?)?, word(option.get("value")?)?)))
            .collect(),
        Some(Value::Object(fields)) => fields
            .iter()
            .filter_map(|(name, value)| Some((name.as_str(), word(value)?)))
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn mode(value: &Value) -> Result<PermissionMode, String> {
    Ok(match text(value) {
        Some("approval-required") => PermissionMode::Supervised,
        Some("auto-accept-edits") => PermissionMode::AcceptEdits,
        Some("auto") => PermissionMode::Auto,
        Some("full-access") => PermissionMode::FullAccess,
        _ => return Err(NOT_READ.into()),
    })
}

pub(super) fn workspace(value: &Value) -> Result<WorkspaceKind, String> {
    match text(value) {
        Some("local") => Ok(WorkspaceKind::Local),
        Some("worktree") => Ok(WorkspaceKind::Worktree),
        _ => Err(NOT_READ.into()),
    }
}

pub(super) fn workspace_words(kind: WorkspaceKind) -> &'static str {
    match kind {
        WorkspaceKind::Worktree => "In a new worktree",
        _ => "In the project folder",
    }
}

/// The user's own words: the whole value in older versions, else those of the custom style.
fn instructions(value: &Value) -> Option<String> {
    let is_custom = value.get("mode").and_then(text) == Some("custom");
    let own = value.get("customInstructions").filter(|_| is_custom);
    text(value)
        .or_else(|| own.and_then(text))
        .map(str::to_owned)
}

pub fn apply(
    stored: &Settings,
    next: &mut Settings,
    profile: &Profile,
    found: &[Found],
    pick: Pick<'_>,
) -> Vec<ImportLine> {
    let context = Context { profile, found };
    let mut lines = Vec::new();
    for row in ROWS {
        let Some(value) = (row.find)(profile) else {
            continue;
        };
        let id = format!("setting:{}", row.id);
        let mut changed = next.clone();
        if let Err(why) = (row.set)(&mut changed, &value, &context) {
            lines.push(blocked(id, row.title, why));
            continue;
        }
        let (from, to) = ((row.show)(stored), (row.show)(&changed));
        let is_same = changed == *next;
        if !is_same && pick.has(&id) {
            *next = changed;
        }
        lines.push(ImportLine {
            state: if is_same {
                ImportState::Same
            } else {
                ImportState::Change
            },
            wanted: !is_same,
            changes: vec![change("", (!is_same).then_some(from), to)],
            ..line(id, row.title)
        });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rows_have_names_of_their_own() {
        let mut ids: Vec<_> = ROWS.iter().map(|row| row.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ROWS.len());
    }

    #[test]
    fn options_are_read_in_both_forms() {
        let list = json!([{"id": "effort", "value": "high"}, {"id": "fastMode", "value": true}, {"id": 1}, 2]);
        let object = json!({"effort": "high", "fastMode": true, "x": null});
        let read = [("effort", "high".to_owned()), ("fastMode", "on".to_owned())];
        assert_eq!(options(Some(&list)), read);
        assert_eq!(options(Some(&object)), read);
        assert!(options(Some(&json!("high"))).is_empty() && options(None).is_empty());
    }

    #[test]
    fn only_instructions_in_the_users_words_are_taken() {
        let custom = json!({"mode": "custom", "customInstructions": " Écris en français. "});
        assert_eq!(instructions(&custom).as_deref(), Some("Écris en français."));
        assert_eq!(
            instructions(&json!("Use the present tense.")).as_deref(),
            Some("Use the present tense.")
        );
        for other in [
            json!({"mode": "conventional_commits", "customInstructions": "Old words of mine"}),
            json!({"customInstructions": "Not in use"}),
            json!({"mode": "custom", "customInstructions": ""}),
            json!(3),
        ] {
            assert_eq!(instructions(&other), None, "{other}");
        }
    }
}

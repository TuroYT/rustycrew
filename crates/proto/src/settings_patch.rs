//! What a client changed in the settings, and nothing else.
//!
//! A client that sent the whole struct would reset every setting it does not know to its
//! default. So it sends a JSON merge patch (RFC 7386): objects are merged, `null` removes,
//! anything else replaces.

use crate::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Stands for a value this version does not know while two settings are compared. No server
/// knows it either, so it is refused if it is ever sent.
const NOT_KNOWN: &str = "\0unknown";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SettingsPatch(Map<String, Value>);

impl SettingsPatch {
    /// What turns `old`, the settings as the server sent them, into `new`.
    pub fn between(old: &Settings, new: &Settings) -> Result<Self, RpcError> {
        let changes = diff(&to_json(old)?, &to_json(new)?);
        Ok(match changes {
            Some(Value::Object(changes)) => Self(changes),
            _ => Self::default(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Applies the patch to the settings as the client sees them. Refuses what this version
    /// would silently drop.
    pub fn apply(&self, seen: &Settings) -> Result<Settings, RpcError> {
        let mut json = to_json(seen)?;
        merge_all(&mut json, &self.0);
        let settings: Settings = serde_json::from_value(json)
            .map_err(|error| invalid(format!("These settings are not valid: {error}")))?;
        let taken = to_json(&settings)?;
        match self
            .0
            .iter()
            .find_map(|(key, value)| lost(&taken, key, value))
        {
            None => Ok(settings),
            Some(path) => Err(invalid(format!(
                "This server does not know the setting “{path}” or its value. Update RustyCrew on the server's machine, then try again."
            ))),
        }
    }
}

fn invalid(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::Invalid, message)
}

/// Settings with a value this version does not know can still be compared: changing one
/// setting must not require knowing all the others.
fn to_json(settings: &Settings) -> Result<Value, RpcError> {
    let mut known = settings.clone();
    let mode = &mut known.default_config.mode;
    let unknown_mode = *mode == PermissionMode::Unknown;
    if unknown_mode {
        *mode = PermissionMode::default();
    }
    let unknown_workspace = known.default_workspace == WorkspaceKind::Unknown;
    if unknown_workspace {
        known.default_workspace = WorkspaceKind::default();
    }
    let mut unknown_drivers = Vec::new();
    for (id, agent) in &mut known.agents {
        if agent.driver == Some(Driver::Unknown) {
            agent.driver = None;
            unknown_drivers.push(id.as_str().to_owned());
        }
    }
    let mut json = serde_json::to_value(&known)
        .map_err(|error| invalid(format!("These settings cannot be sent: {error}")))?;
    if unknown_mode {
        json["default_config"]["mode"] = NOT_KNOWN.into();
    }
    if unknown_workspace {
        json["default_workspace"] = NOT_KNOWN.into();
    }
    for id in unknown_drivers {
        json["agents"][id]["driver"] = NOT_KNOWN.into();
    }
    Ok(json)
}

/// `None` when nothing changed.
fn diff(old: &Value, new: &Value) -> Option<Value> {
    if old == new {
        return None;
    }
    let (Value::Object(old), Value::Object(new)) = (old, new) else {
        return Some(new.clone());
    };
    let removed = old.keys().filter(|key| !new.contains_key(*key));
    let removed = removed.map(|key| (key.clone(), Value::Null));
    let changed = new.iter().filter_map(|(key, value)| {
        let change = match old.get(key) {
            Some(before) => diff(before, value)?,
            None => value.clone(),
        };
        Some((key.clone(), change))
    });
    Some(Value::Object(removed.chain(changed).collect()))
}

fn merge(target: &mut Value, patch: &Value) {
    match patch {
        Value::Object(changes) => merge_all(target, changes),
        other => *target = other.clone(),
    }
}

fn merge_all(target: &mut Value, changes: &Map<String, Value>) {
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let Value::Object(fields) = target else {
        return;
    };
    for (key, change) in changes {
        if change.is_null() {
            fields.remove(key);
        } else {
            merge(fields.entry(key.clone()).or_insert(Value::Null), change);
        }
    }
}

/// The path of the first part of a patch that is not in the settings it gave.
fn lost(taken: &Value, key: &str, change: &Value) -> Option<String> {
    let found = taken.get(key).unwrap_or(&Value::Null);
    match change {
        // Removed, or back to its default.
        Value::Null => None,
        Value::Object(changes) if found.is_object() => changes
            .iter()
            .find_map(|(inner, change)| lost(found, inner, change))
            .map(|path| format!("{key}.{path}")),
        change => (!covers(found, change)).then(|| key.to_owned()),
    }
}

/// Whether a list or value was taken as sent. Fields added by default do not matter.
fn covers(taken: &Value, sent: &Value) -> bool {
    match (taken, sent) {
        (Value::Array(taken), Value::Array(sent)) => {
            taken.len() == sent.len() && taken.iter().zip(sent).all(|(a, b)| covers(a, b))
        }
        (Value::Object(taken), Value::Object(sent)) => sent
            .iter()
            .all(|(key, value)| covers(taken.get(key).unwrap_or(&Value::Null), value)),
        (taken, sent) => taken == sent && taken != NOT_KNOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn agent(id: &str, change: impl FnOnce(&mut AgentSettings)) -> (AgentId, AgentSettings) {
        let mut agent = AgentSettings::default();
        change(&mut agent);
        (AgentId::new(id), agent)
    }

    fn stored() -> Settings {
        Settings {
            writer: Some(WriterConfig {
                agent: "claude".into(),
                model: Some("small".into()),
            }),
            agents: [
                agent("claude", |a| {
                    a.env.insert("API_KEY".into(), "s3cret".into());
                    a.env.insert("OTHER".into(), "x".into());
                }),
                agent("mine", |a| a.driver = Some(Driver::Acp)),
            ]
            .into(),
            ..Default::default()
        }
    }

    fn patch(value: Value) -> SettingsPatch {
        serde_json::from_value(value).unwrap()
    }

    fn sent(old: &Settings, change: impl FnOnce(&mut Settings)) -> Value {
        let mut new = old.clone();
        change(&mut new);
        let patch = SettingsPatch::between(old, &new).unwrap();
        // What is sent always gives what the client meant.
        assert_eq!(patch.apply(old).unwrap(), new);
        serde_json::to_value(patch).unwrap()
    }

    #[test]
    fn only_what_changed_is_sent() {
        let old = stored();
        assert_eq!(sent(&old, |_| {}), json!({}));
        assert!(SettingsPatch::between(&old, &old).unwrap().is_empty());
        assert_eq!(
            sent(&old, |s| s.branch_prefix = "é/".into()),
            json!({ "branch_prefix": "é/" })
        );
        assert_eq!(sent(&old, |s| s.writer = None), json!({ "writer": null }));
        assert_eq!(
            sent(&old, |s| s.writer.as_mut().unwrap().model = None),
            json!({ "writer": { "model": null } })
        );
        assert_eq!(
            sent(&old, |s| {
                let agent = s.agents.get_mut(&AgentId::new("claude")).unwrap();
                agent.env.remove("OTHER");
                agent.enabled = false;
            }),
            json!({ "agents": { "claude": { "enabled": false, "env": { "OTHER": null } } } })
        );
        assert_eq!(
            sent(&old, |s| {
                s.agents.remove(&AgentId::new("mine"));
            }),
            json!({ "agents": { "mine": null } })
        );
    }

    #[test]
    fn every_kind_of_change_arrives() {
        let old = stored();
        sent(&old, |s| s.agents.clear());
        sent(&old, |s| s.agents.extend([agent("new", |_| {})]));
        sent(&old, |s| *s = Settings::default());
        sent(&Settings::default(), |s| *s = stored());
        sent(&old, |s| {
            s.default_config.effort = Some("high".into());
            s.keybinding_rules.push(Keybinding {
                key: "mod+k".into(),
                command: "a".into(),
                when: None,
            });
        });
    }

    #[test]
    fn hidden_values_stay_what_they_were() {
        let stored = stored();
        let seen = stored.for_client(Access::Full);
        let mut new = seen.clone();
        let claude = AgentId::new("claude");
        new.agents
            .get_mut(&claude)
            .unwrap()
            .env
            .insert("API_KEY".into(), "fresh".into());
        let patch = SettingsPatch::between(&seen, &new).unwrap();
        let saved = patch.apply(&seen).unwrap().keep_hidden(&stored);
        assert_eq!(saved.agents[&claude].env["API_KEY"], "fresh");
        assert_eq!(saved.agents[&claude].env["OTHER"], "x");
    }

    #[test]
    fn an_older_client_leaves_alone_what_it_does_not_know() {
        // The newer server's copy, as this version reads it.
        let mut newer = serde_json::to_value(stored()).unwrap();
        newer["later"] = json!({ "on": true });
        newer["agents"]["claude"]["later"] = json!(3);
        newer["default_config"]["mode"] = json!("later");
        newer["default_workspace"] = json!("later");
        newer["agents"]["mine"]["driver"] = json!("later");
        let seen: Settings = serde_json::from_value(newer.clone()).unwrap();
        let mut new = seen.clone();
        new.branch_prefix = "x/".into();
        new.agents.get_mut(&AgentId::new("claude")).unwrap().enabled = false;
        new.default_config.agent = "mine".into();
        let patch = SettingsPatch::between(&seen, &new).unwrap();

        let mut expected = newer.clone();
        expected["branch_prefix"] = json!("x/");
        expected["agents"]["claude"]["enabled"] = json!(false);
        expected["default_config"]["agent"] = json!("mine");
        merge_all(&mut newer, &patch.0);
        assert_eq!(newer, expected);

        // Replacing the unknown value by a known one is a change like another.
        let mut chosen = seen.clone();
        chosen.default_config.mode = PermissionMode::Supervised;
        let patch = SettingsPatch::between(&seen, &chosen).unwrap();
        assert_eq!(
            serde_json::to_value(patch).unwrap(),
            json!({ "default_config": { "mode": "supervised" } })
        );
    }

    #[test]
    fn the_modes_of_claude_code_survive_a_client_that_does_not_know_them() {
        let claude = AgentId::new("claude");
        let mut stored = stored();
        let agent = stored.agents.get_mut(&claude).unwrap();
        (agent.chrome, agent.code_mode) = (true, true);
        // What 0.1.1 sends when it turns the agent off and adds an argument.
        let change = json!({ "agents": { "claude": { "enabled": false, "args": ["--x"] } } });
        let saved = patch(change).apply(&stored).unwrap();
        let agent = &saved.agents[&claude];
        assert!(!agent.enabled && agent.chrome && agent.code_mode);
        assert_eq!(
            sent(&stored, |s| s.agents.get_mut(&claude).unwrap().chrome =
                false),
            json!({ "agents": { "claude": { "chrome": false } } })
        );
    }

    #[test]
    fn an_older_server_refuses_what_it_would_lose() {
        for (change, path) in [
            (json!({ "later": true }), "later"),
            (
                json!({ "branch_prefix": "x/", "agents": { "claude": { "later": 1 } } }),
                "agents.claude.later",
            ),
            (
                json!({ "default_config": { "mode": "later" } }),
                "default_config.mode",
            ),
            (
                json!({ "favorite_models": [{ "agent": "a", "model": "m", "later": 1 }] }),
                "favorite_models",
            ),
            (
                json!({ "default_config": { "mode": NOT_KNOWN } }),
                "default_config.mode",
            ),
        ] {
            let error = patch(change).apply(&stored()).unwrap_err();
            assert_eq!(error.code, ErrorCode::Invalid);
            assert!(error.message.contains(&format!("“{path}”")), "{error}");
        }
        let error = patch(json!({ "settle_after_days": "x" })).apply(&stored());
        assert_eq!(error.unwrap_err().code, ErrorCode::Invalid);
        // Removing something unknown changes nothing, so there is nothing to refuse.
        let kept = patch(json!({ "later": null })).apply(&stored());
        assert_eq!(kept, Ok(stored()));
        // A newer server gives defaults to the fields an older client leaves out.
        let rules = json!({ "keybinding_rules": [{ "key": "a", "command": "b" }] });
        assert_eq!(
            patch(rules)
                .apply(&stored())
                .unwrap()
                .keybinding_rules
                .len(),
            1
        );
    }
}

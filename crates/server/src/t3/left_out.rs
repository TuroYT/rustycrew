//! What T3 Code has a setting for and the import leaves out, mostly because RustyCrew has no such
//! thing.

use super::{Profile, projects};
use serde_json::Value;

/// A setting of T3 Code and how to call it. Listed once, when it is set to something.
const NAMES: &[(&str, &str)] = &[
    ("mcpServers", "MCP servers"),
    ("defaultProjectScripts", "Actions for every project"),
    ("branchNameInstructions", "Instructions for branch names"),
    ("threadTitleInstructions", "Instructions for thread titles"),
    ("reviewGuideInstructions", "Review guides"),
    ("workflowsEnabled", "Workflows"),
    ("hiddenThreadTags", "Thread tags"),
    ("deviceHosts", "Device hosts"),
    ("easDeviceHosts", "Device hosts"),
    ("simlockDeviceHosts", "Device hosts"),
    ("secretProviders", "Secret providers"),
    ("usageLimitSources", "Usage sources"),
    ("speechCustomWords", "Dictation"),
    ("speechProjectCustomWords", "Dictation"),
    ("browserProfiles", "Built-in browser"),
    ("browserCustomSearchUrl", "Built-in browser"),
    ("sidebarRowLayout", "Layout of the sidebar rows"),
    ("snapShotEnabled", "Snapshots"),
];

pub fn list(profile: &Profile) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    };
    for (key, name) in NAMES {
        if profile.get(key).is_some_and(is_set) {
            add(name);
        }
    }
    let naming = profile.get("branchNamingMode").and_then(super::text);
    if naming.is_some_and(|mode| mode != "static") {
        add("Branch names made by the agent");
    }
    let sound = profile.get("notificationMode").and_then(super::text);
    if sound.is_some_and(|mode| mode.contains("sound")) {
        add("Notification sounds");
    }
    if projects::has_icons(profile) {
        add("Project icons");
    }
    names
}

fn is_set(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(on) => *on,
        Value::Number(_) => true,
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(list) => !list.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

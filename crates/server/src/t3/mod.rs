//! Takes over what T3 Code was set up with.
//!
//! [`read`] opens its files and nothing else of its folder, and never writes there. Everything
//! after it is plain functions on what was read: [`settings`] and [`projects`] compare it with
//! what RustyCrew has, for the preview, and give what the import saves. Both come from the same
//! pass, so the import does what the preview says.

mod agents;
mod json;
mod left_out;
mod prefs;
mod projects;
mod read;
mod rows;
mod shortcuts;

#[cfg(test)]
mod tests;

pub use projects::{Wanted, projects};
pub use read::{find, read};

use rustycrew_proto::*;
use serde_json::{Map, Value};
use std::{collections::HashSet, path::PathBuf};

/// What the files of T3 Code say.
#[derive(Debug, Default)]
pub struct Profile {
    pub folder: PathBuf,
    /// The home folder of the user, for `~`.
    pub home: PathBuf,
    /// `settings.json`: only what differs from its defaults.
    settings: Map<String, Value>,
    /// `client-settings.json`, which only its desktop app writes.
    client: Option<Map<String, Value>>,
    /// `keybindings.json`
    shortcuts: Vec<Value>,
    projects: Vec<projects::Known>,
    /// What could not be read.
    notes: Vec<String>,
}

impl Profile {
    /// A setting that says something, whichever file has it.
    fn get(&self, key: &str) -> Option<&Value> {
        let client = self.client.as_ref().and_then(|client| client.get(key));
        client
            .or_else(|| self.settings.get(key))
            .filter(|value| !value.is_null())
    }
}

/// Which lines to take over.
#[derive(Clone, Copy)]
pub enum Pick<'a> {
    /// All that can be: what the preview shows.
    All,
    Only(&'a HashSet<String>),
}

impl Pick<'_> {
    fn has(self, id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(ids) => ids.contains(id),
        }
    }
}

/// The settings with the chosen lines taken over, and every line there is.
pub fn settings(
    stored: &Settings,
    profile: &Profile,
    pick: Pick<'_>,
) -> (Settings, Vec<ImportGroup>) {
    let mut next = stored.clone();
    next.migrate_keybindings();
    let mut found = agents::found(profile);
    let agents = agents::apply(stored, &mut next, &mut found, pick);
    let mut lines = rows::apply(stored, &mut next, profile, &found, pick);
    lines.extend(prefs::lines(profile));
    let shortcuts = shortcuts::apply(&mut next, &profile.shortcuts, pick);
    let agents = agents::finish(stored, &mut next, &found, agents);
    let groups = vec![
        group(ImportArea::Agents, agents),
        group(ImportArea::Settings, lines),
        group(ImportArea::Shortcuts, shortcuts),
    ];
    (next, groups)
}

/// What there is to import, next to what RustyCrew has.
pub fn plan(stored: &Settings, known: &[Project], profile: &Profile) -> ImportPlan {
    let (next, mut groups) = settings(stored, profile, Pick::All);
    let wanted = projects(&next, known, profile);
    let lines = wanted.into_iter().map(|wanted| wanted.line).collect();
    groups.insert(0, group(ImportArea::Projects, lines));
    groups.retain(|group| !group.lines.is_empty());
    let mut notes = profile.notes.clone();
    notes.extend(projects::notes(profile));
    if profile.client.is_none() {
        notes.push(
            "This T3 Code was used in a browser. Its fonts, sizes, chat, diff and notification settings stay in that browser and cannot be read.".into(),
        );
    }
    if profile.get("defaultAppearance").and_then(text).is_none() {
        notes.push(
            "T3 Code keeps its theme and your own order of projects in its window, so they are not here."
                .into(),
        );
    }
    ImportPlan {
        folder: profile.folder.to_string_lossy().into_owned(),
        groups,
        notes,
        left_out: left_out::list(profile),
    }
}

fn group(area: ImportArea, lines: Vec<ImportLine>) -> ImportGroup {
    ImportGroup { area, lines }
}

fn line(id: String, title: impl Into<String>) -> ImportLine {
    ImportLine {
        id,
        title: title.into(),
        state: ImportState::Same,
        changes: Vec::new(),
        notes: Vec::new(),
        wanted: false,
        pref: None,
        untrusted: None,
    }
}

fn blocked(id: String, title: impl Into<String>, why: impl Into<String>) -> ImportLine {
    ImportLine {
        state: ImportState::Blocked,
        notes: vec![why.into()],
        ..line(id, title)
    }
}

fn change(label: &str, from: Option<String>, to: impl Into<String>) -> ImportChange {
    ImportChange {
        label: label.into(),
        from,
        to: to.into(),
    }
}

/// Text on one line, for what is shown or compared.
fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

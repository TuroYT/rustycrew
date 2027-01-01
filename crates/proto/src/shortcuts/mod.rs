//! The commands of the client and their keyboard shortcuts, for whoever reads or writes them.

pub mod catalog;
pub mod chord;
pub mod when;

pub use catalog::{CATALOG, Spec};
pub use chord::{Chord, ChordError};
pub use when::{Context, NAMES, When, WhenError};

use crate::{Keybinding, Settings};
use rustycrew_i18n::t;
use std::collections::{BTreeMap, BTreeSet};

pub fn spec(id: &str) -> Option<&'static Spec> {
    CATALOG.iter().find(|spec| spec.id == id)
}

pub fn binding(command: &str, key: &str, when: &str) -> Keybinding {
    Keybinding {
        key: key.to_owned(),
        command: command.to_owned(),
        when: (!when.is_empty()).then(|| when.to_owned()),
    }
}

pub fn defaults() -> Vec<Keybinding> {
    let all = CATALOG.iter().flat_map(|spec| {
        let keys = spec.keys.iter();
        keys.map(|(key, when)| binding(spec.id, key, when))
    });
    all.collect()
}

/// What the user changed, as rules. The older one-key-per-command map replaced the default,
/// so each of its entries first removes it, and keeps where the default applied.
pub fn changes(settings: &Settings) -> Vec<Keybinding> {
    let mut rules = Vec::new();
    for (command, key) in &settings.keybindings {
        rules.push(binding(&format!("-{command}"), "", ""));
        if !key.trim().is_empty() {
            let when = spec(command).and_then(|spec| spec.keys.first());
            rules.push(binding(command, key, when.map_or("", |(_, when)| when)));
        }
    }
    rules.extend(settings.keybinding_rules.iter().cloned());
    rules
}

fn collect(when: &When, names: &mut BTreeSet<String>) {
    match when {
        When::Always => {}
        When::Name(name) if matches!(name.as_str(), "true" | "false") => {}
        When::Name(name) if name == "isWeb" => {
            names.insert("isDesktop".to_owned());
        }
        When::Name(name) => {
            names.insert(name.clone());
        }
        When::Not(inner) => collect(inner, names),
        When::All(parts) | When::Any(parts) => parts.iter().for_each(|part| collect(part, names)),
    }
}

fn holds_in(when: &When, env: &BTreeMap<&str, bool>) -> bool {
    match when {
        When::Always => true,
        When::Name(name) => match name.as_str() {
            "true" => true,
            "false" => false,
            "isWeb" => !env.get("isDesktop").copied().unwrap_or(false),
            name => env.get(name).copied().unwrap_or(false),
        },
        When::Not(inner) => !holds_in(inner, env),
        When::All(parts) => parts.iter().all(|part| holds_in(part, env)),
        When::Any(parts) => parts.iter().any(|part| holds_in(part, env)),
    }
}

/// Most names that are tried in every combination.
const MOST_NAMES: usize = 12;

/// Whether some situation makes both conditions hold. Unrelated names are treated as
/// independent, so this can say yes where no real situation exists, never the reverse.
pub fn overlap(a: &When, b: &When) -> bool {
    let mut names = BTreeSet::new();
    collect(a, &mut names);
    collect(b, &mut names);
    if names.len() > MOST_NAMES {
        return true;
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    (0..1u32 << names.len()).any(|mask| {
        let env: BTreeMap<&str, bool> = names
            .iter()
            .enumerate()
            .map(|(at, name)| (*name, mask >> at & 1 == 1))
            .collect();
        holds_in(a, &env) && holds_in(b, &env)
    })
}

/// The keys of a project action. They fire wherever one types but in a terminal, so they need
/// Ctrl, Alt or Cmd, unless they are a function key.
pub fn action_chord(text: &str) -> Result<Chord, String> {
    let chord: Chord = text
        .parse()
        .map_err(|error: ChordError| error.to_string())?;
    let modified = chord.primary || chord.ctrl || chord.meta || chord.alt;
    let function = chord
        .key
        .strip_prefix('f')
        .is_some_and(|number| number.parse::<u8>().is_ok());
    if !modified && !function {
        return Err(t!(
            "Add Ctrl, Alt or Cmd to this key, or use a function key.",
            "Ajoutez Ctrl, Alt ou Cmd à cette touche, ou prenez une touche de fonction."
        )
        .into());
    }
    Ok(chord)
}

/// A single printable key would fire while typing, unless the condition keeps it away from
/// text fields.
pub fn check_chord(chord: &Chord, when: &str) -> Result<(), String> {
    let modified = chord.primary || chord.ctrl || chord.meta || chord.alt;
    let printable = chord.key.chars().count() == 1 || chord.key == "space";
    let guarded = when.contains("!editableFocus") || when.contains("usagePageOpen");
    if printable && !modified && !guarded {
        return Err(t!(
            "Add Ctrl, Alt or Cmd to this key, or typing it would trigger the command.",
            "Ajoutez Ctrl, Alt ou Cmd à cette touche, sinon la taper déclencherait la commande."
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_never_takes_a_key_one_types() {
        for fine in ["mod+shift+t", "alt+9", "ctrl+enter", "f5", "shift+f12"] {
            assert!(action_chord(fine).is_ok(), "{fine}");
        }
        for wrong in [
            "", "t", "f", "shift+t", "enter", "escape", "tab", "arrowup", "mod+",
        ] {
            assert!(action_chord(wrong).is_err(), "{wrong}");
        }
    }
}

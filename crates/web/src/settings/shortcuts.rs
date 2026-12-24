//! The shortcuts as the keybindings page shows and edits them: one line for each rule in
//! force, conflicts between lines, and the changes that a click makes to the user's list.
//!
//! The user's list (`Settings::keybinding_rules`) only holds what differs from the defaults
//! of the catalog: rules the user added, and removals (`-command`) of default ones. Clients
//! always save the whole list.

use crate::commands::rules::{self, spec};
use crate::commands::when::{When, WhenError};
use crate::keys::{Chord, ChordError};
use rustycrew_proto::{Keybinding, Settings, keys};
use std::collections::{BTreeMap, BTreeSet};

/// A rule in force, with what reading it gave.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub source: Keybinding,
    /// Whether the user's list holds it, as opposed to the defaults of the catalog.
    pub own: bool,
    pub chord: Result<Chord, ChordError>,
    pub when: Result<When, WhenError>,
    /// Whether the catalog has the command.
    pub known: bool,
}

impl Line {
    fn of(source: Keybinding, own: bool) -> Self {
        Self {
            chord: source.key.parse(),
            when: source.when.as_deref().unwrap_or("").parse(),
            known: spec(&source.command).is_some(),
            source,
            own,
        }
    }

    /// A rule that is not stored yet.
    pub fn fresh(source: Keybinding) -> Self {
        Self::of(source, true)
    }

    /// What stands for a command that has no keys: a rule without a key.
    pub fn unassigned(command: &str) -> Self {
        Self::fresh(Keybinding {
            key: String::new(),
            command: command.to_owned(),
            when: None,
        })
    }

    /// The condition as it is written, empty for none.
    pub fn when_text(&self) -> &str {
        self.source.when.as_deref().unwrap_or("")
    }
}

/// Every rule in force, in order: defaults first, then the user's.
pub fn lines(settings: &Settings) -> Vec<Line> {
    let defaults = rules::defaults();
    let all: Vec<Keybinding> = defaults
        .iter()
        .cloned()
        .chain(rules::changes(settings))
        .collect();
    keys::resolve(&all)
        .into_iter()
        .map(|source| {
            let own = !defaults.contains(&source);
            Line::of(source, own)
        })
        .collect()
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

/// The commands that answer the same keys as line `at`, in a situation they share.
pub fn conflicts(lines: &[Line], at: usize) -> Vec<&str> {
    let line = &lines[at];
    let (Ok(chord), Ok(when)) = (&line.chord, &line.when) else {
        return Vec::new();
    };
    let mut found: Vec<&str> = Vec::new();
    for other in lines {
        let same_command = other.source.command == line.source.command;
        let (Ok(other_chord), Ok(other_when)) = (&other.chord, &other.when) else {
            continue;
        };
        if !same_command
            && other_chord == chord
            && overlap(when, other_when)
            && !found.contains(&other.source.command.as_str())
        {
            found.push(&other.source.command);
        }
    }
    found
}

/// Removes a rule from the user's list, or hides a default one.
pub fn remove(list: &mut Vec<Keybinding>, line: &Keybinding, own: bool) {
    if own {
        if let Some(at) = list.iter().position(|rule| rule == line) {
            list.remove(at);
        }
    } else {
        list.push(Keybinding {
            key: line.key.clone(),
            command: format!("-{}", line.command),
            when: None,
        });
    }
    tidy(list);
}

/// Puts `new` where `line` was: in place when the user wrote it, else after a removal of
/// the default.
pub fn replace(list: &mut Vec<Keybinding>, line: &Keybinding, own: bool, new: Keybinding) {
    let own_at = own
        .then(|| list.iter().position(|rule| rule == line))
        .flatten();
    match own_at {
        Some(at) => list[at] = new,
        None => {
            if !own {
                remove(list, line, false);
            }
            list.push(new);
        }
    }
    tidy(list);
}

/// Adds a rule of the user.
pub fn add(list: &mut Vec<Keybinding>, rule: Keybinding) {
    list.push(rule);
    tidy(list);
}

/// Forgets everything the user changed for one command.
pub fn reset_command(list: &mut Vec<Keybinding>, command: &str) {
    let removal = format!("-{command}");
    list.retain(|rule| rule.command != command && rule.command != removal);
}

/// Whether the user changed anything for the command.
pub fn is_changed(list: &[Keybinding], command: &str) -> bool {
    list.iter()
        .any(|rule| rule.command.strip_prefix('-').unwrap_or(&rule.command) == command)
}

/// Drops what cancels out: a default rule that was removed and then written again as it
/// was, and the same rule twice.
fn tidy(list: &mut Vec<Keybinding>) {
    let defaults = rules::defaults();
    let mut at = 0;
    while at < list.len() {
        let rule = &list[at];
        let restores = !rule.command.starts_with('-') && defaults.contains(rule);
        let removal = restores
            .then(|| {
                list[..at].iter().position(|earlier| {
                    earlier.command.strip_prefix('-') == Some(rule.command.as_str())
                        && earlier.key == rule.key
                })
            })
            .flatten();
        if let Some(earlier) = removal {
            list.remove(at);
            list.remove(earlier);
            at = at.saturating_sub(1);
            continue;
        }
        if list[..at].contains(&list[at]) {
            list.remove(at);
            continue;
        }
        at += 1;
    }
}

/// A single printable key would fire while typing, unless the condition keeps it away from
/// text fields.
pub fn check_chord(chord: &Chord, when: &str) -> Result<(), String> {
    let modified = chord.primary || chord.ctrl || chord.meta || chord.alt;
    let printable = chord.key.chars().count() == 1 || chord.key == "space";
    let guarded = when.contains("!editableFocus") || when.contains("usagePageOpen");
    if printable && !modified && !guarded {
        return Err(
            "Add Ctrl, Alt or Cmd to this key, or typing it would trigger the command.".into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::catalog::CATALOG;

    fn rule(key: &str, command: &str, when: &str) -> Keybinding {
        Keybinding {
            key: key.into(),
            command: command.into(),
            when: (!when.is_empty()).then(|| when.to_owned()),
        }
    }

    fn when(text: &str) -> When {
        text.parse().unwrap()
    }

    fn settings(own: Vec<Keybinding>) -> Settings {
        Settings {
            keybinding_rules: own,
            ..Settings::default()
        }
    }

    #[test]
    fn the_default_catalog_has_no_conflict() {
        let all = lines(&Settings::default());
        assert!(!all.is_empty());
        for (at, line) in all.iter().enumerate() {
            assert!(line.chord.is_ok() && line.when.is_ok(), "{:?}", line.source);
            assert!(
                conflicts(&all, at).is_empty(),
                "{} on {}: {:?}",
                line.source.command,
                line.source.key,
                conflicts(&all, at)
            );
        }
    }

    #[test]
    fn every_command_of_the_catalog_is_known_and_unchanged_lines_are_not_own() {
        let all = lines(&Settings::default());
        assert!(all.iter().all(|line| line.known && !line.own));
        assert!(CATALOG.len() > 10);
    }

    #[test]
    fn overlap_follows_the_conditions() {
        assert!(overlap(&When::Always, &when("terminalFocus")));
        assert!(!overlap(&when("terminalFocus"), &when("!terminalFocus")));
        assert!(overlap(
            &when("rightPanelOpen && !terminalFocus"),
            &when("!terminalFocus")
        ));
        assert!(!overlap(&when("isDesktop"), &when("isWeb")));
        assert!(overlap(
            &when("rightPanelOpen || terminalFocus"),
            &when("terminalFocus")
        ));
        assert!(!overlap(&when("false"), &When::Always));
        assert!(overlap(&when("true"), &When::Always));
    }

    #[test]
    fn too_many_names_count_as_overlapping_without_trying_them_all() {
        let many = When::All((0..20).map(|n| When::Name(format!("n{n}"))).collect());
        assert!(overlap(&many, &When::Always));
    }

    #[test]
    fn a_new_rule_on_taken_keys_is_a_conflict_for_both() {
        let list = vec![rule("mod+k", "usage.open", "")];
        let all = lines(&settings(list));
        let found: Vec<_> = (0..all.len())
            .filter(|at| !conflicts(&all, *at).is_empty())
            .map(|at| all[at].source.command.as_str())
            .collect();
        assert!(found.contains(&"usage.open") && found.contains(&"palette.open"));
    }

    #[test]
    fn same_keys_for_the_same_command_are_not_a_conflict() {
        let list = vec![rule("mod+k", "palette.open", "terminalFocus")];
        let all = lines(&settings(list));
        assert!((0..all.len()).all(|at| conflicts(&all, at).is_empty()));
    }

    #[test]
    fn unreadable_rules_are_kept_with_their_problem() {
        let all = lines(&settings(vec![rule("mod+k+j", "palette.open", "nope &&")]));
        let bad = all.iter().find(|l| l.source.key == "mod+k+j").unwrap();
        assert!(bad.chord.is_err() && bad.when.is_err() && bad.own);
        let unknown = lines(&settings(vec![rule("mod+9", "does.not.exist", "")]));
        assert!(unknown.iter().any(|l| !l.known && l.own));
    }

    #[test]
    fn removing_a_default_rule_hides_it_and_removing_an_own_one_deletes_it() {
        let mut list = Vec::new();
        let default = rule("mod+k", "palette.open", "");
        remove(&mut list, &default, false);
        assert_eq!(list, vec![rule("mod+k", "-palette.open", "")]);
        let all = lines(&settings(list.clone()));
        assert!(all.iter().all(|l| l.source.command != "palette.open"));
        let mut own = vec![rule("mod+9", "palette.open", "")];
        let mine = own[0].clone();
        remove(&mut own, &mine, true);
        assert!(own.is_empty());
    }

    #[test]
    fn changing_a_default_key_replaces_it() {
        let mut list = Vec::new();
        let default = rule("mod+k", "palette.open", "");
        replace(
            &mut list,
            &default,
            false,
            rule("mod+shift+9", "palette.open", ""),
        );
        let all = lines(&settings(list));
        let keys: Vec<_> = all
            .iter()
            .filter(|l| l.source.command == "palette.open")
            .map(|l| l.source.key.as_str())
            .collect();
        assert_eq!(keys, ["mod+shift+9"]);
    }

    #[test]
    fn changing_an_own_rule_keeps_its_place() {
        let first = rule("mod+8", "palette.open", "");
        let second = rule("mod+9", "usage.open", "");
        let mut list = vec![first.clone(), second.clone()];
        replace(&mut list, &first, true, rule("mod+7", "palette.open", ""));
        assert_eq!(list[0].key, "mod+7");
        assert_eq!(list[1], second);
    }

    #[test]
    fn putting_a_default_back_cancels_the_removal() {
        let default = rule("mod+k", "palette.open", "");
        let mut list = Vec::new();
        replace(
            &mut list,
            &default,
            false,
            rule("mod+9", "palette.open", ""),
        );
        assert_eq!(list.len(), 2);
        let own = list[1].clone();
        replace(&mut list, &own, true, default.clone());
        assert!(list.is_empty(), "{list:?}");
    }

    #[test]
    fn the_same_rule_is_never_stored_twice() {
        let mut list = vec![rule("mod+9", "palette.open", "")];
        add(&mut list, rule("mod+9", "palette.open", ""));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn resetting_a_command_forgets_its_rules_and_removals_only() {
        let mut list = vec![
            rule("mod+9", "palette.open", ""),
            rule("mod+k", "-palette.open", ""),
            rule("mod+8", "usage.open", ""),
        ];
        assert!(is_changed(&list, "palette.open") && is_changed(&list, "usage.open"));
        reset_command(&mut list, "palette.open");
        assert_eq!(list, vec![rule("mod+8", "usage.open", "")]);
        assert!(!is_changed(&list, "palette.open"));
        reset_command(&mut list, "palette.open");
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn a_lone_printable_key_needs_a_guard() {
        let chord = |text: &str| text.parse::<Chord>().unwrap();
        for bad in ["k", "space", "plus", "shift+k", "1"] {
            assert!(check_chord(&chord(bad), "").is_err(), "{bad}");
        }
        assert!(check_chord(&chord("c"), "usagePageOpen").is_ok());
        assert!(check_chord(&chord("c"), "!editableFocus").is_ok());
        for ok in ["mod+k", "alt+1", "f2", "escape", "arrowdown", "mod+space"] {
            assert!(check_chord(&chord(ok), "").is_ok(), "{ok}");
        }
    }
}

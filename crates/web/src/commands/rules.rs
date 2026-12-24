//! Which command a stroke runs: the defaults of the catalog, then what the user changed.

use super::catalog::{CATALOG, Spec};
use super::when::{Context, When};
use crate::keys::{Chord, Stroke};
use rustycrew_proto::{Keybinding, Settings, keys};

/// A shortcut in force. The last one that applies wins.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub command: String,
    pub chord: Chord,
    pub when: When,
    /// As the settings write it.
    pub source: Keybinding,
    /// Whether the user added it.
    pub own: bool,
}

pub fn spec(id: &str) -> Option<&'static Spec> {
    CATALOG.iter().find(|spec| spec.id == id)
}

fn binding(command: &str, key: &str, when: &str) -> Keybinding {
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

/// Every rule in force, in order. One that cannot be read is left out: the settings show
/// what is wrong with it.
pub fn in_force(settings: &Settings) -> Vec<Rule> {
    let defaults = defaults();
    let changes = changes(settings);
    let known = defaults.clone();
    let all: Vec<Keybinding> = defaults.into_iter().chain(changes).collect();
    keys::resolve(&all)
        .into_iter()
        .filter_map(|source| {
            Some(Rule {
                command: source.command.clone(),
                chord: source.key.parse().ok()?,
                when: source.when.as_deref().unwrap_or("").parse().ok()?,
                own: !known.contains(&source),
                source,
            })
        })
        .collect()
}

/// The command a stroke runs. `handled` tells whether something on screen answers one.
pub fn find<'a>(
    rules: &'a [Rule],
    stroke: &Stroke,
    context: &Context,
    handled: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    let answers = |rule: &&Rule| {
        rule.chord.matches(stroke, context.is_mac)
            && rule.when.holds(context)
            && handled(&rule.command)
    };
    let rule = rules.iter().rev().find(answers)?;
    Some(&rule.command)
}

/// Whether browsers keep a shortcut for themselves in an ordinary tab.
pub fn is_reserved(chord: &Chord, mac: bool) -> bool {
    let main = chord.primary || if mac { chord.meta } else { chord.ctrl };
    let others = chord.alt || if mac { chord.ctrl } else { chord.meta };
    if !main || others {
        return false;
    }
    match chord.key.as_str() {
        "n" | "t" | "w" => true,
        digit => !chord.shift && digit.len() == 1 && matches!(digit.as_bytes()[0], b'1'..=b'9'),
    }
}

/// The shortcut to show for a command: the user's newest one, else the first default, and
/// never one that the browser would take.
pub fn shown<'a>(rules: &'a [Rule], id: &str, mac: bool, desktop: bool) -> Option<&'a Chord> {
    let usable = |rule: &&Rule| rule.command == id && (desktop || !is_reserved(&rule.chord, mac));
    let own = rules.iter().rev().filter(|rule| rule.own).find(usable);
    own.or_else(|| rules.iter().find(usable))
        .map(|rule| &rule.chord)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};

    fn press(keys: &str) -> Stroke {
        let chord: Chord = keys.parse().unwrap();
        Stroke {
            key: chord.key.clone(),
            ctrl: chord.primary || chord.ctrl,
            alt: chord.alt,
            shift: chord.shift,
            meta: chord.meta,
            ..Stroke::default()
        }
    }

    fn found(keys: &str, context: Context, settings: &Settings) -> Option<String> {
        let rules = in_force(settings);
        find(&rules, &press(keys), &context, |_| true).map(str::to_owned)
    }

    fn with_map(pairs: &[(&str, &str)]) -> Settings {
        let pairs = pairs.iter();
        Settings {
            keybindings: BTreeMap::from_iter(pairs.map(|(id, k)| (id.to_string(), k.to_string()))),
            ..Settings::default()
        }
    }

    fn with_rules(rules: &[(&str, &str, &str)]) -> Settings {
        let rules = rules.iter();
        Settings {
            keybinding_rules: rules.map(|(id, k, when)| binding(id, k, when)).collect(),
            ..Settings::default()
        }
    }

    #[test]
    fn the_catalog_is_consistent() {
        let mut ids = HashSet::new();
        for spec in CATALOG {
            assert!(ids.insert(spec.id), "{} is listed twice", spec.id);
            for (key, when) in spec.keys {
                let chord: Chord = key.parse().expect(spec.id);
                assert_eq!(chord.to_string(), *key);
                assert!(when.parse::<When>().is_ok(), "{}: {when}", spec.id);
            }
        }
        assert_eq!(in_force(&Settings::default()).len(), defaults().len());
        assert!(in_force(&Settings::default()).iter().all(|rule| !rule.own));
    }

    #[test]
    fn no_two_defaults_answer_the_same_keys_in_the_same_place() {
        let places = [
            Context::default(),
            Context {
                terminal_focus: true,
                terminal_open: true,
                thread_open: true,
                ..Context::default()
            },
            Context {
                composer_focus: true,
                editable_focus: true,
                composer_empty: true,
                thread_open: true,
                right_panel_open: true,
                ..Context::default()
            },
            Context {
                composer_focus: true,
                editable_focus: true,
                thread_open: true,
                turn_running: true,
                ..Context::default()
            },
            Context {
                composer_focus: true,
                editable_focus: true,
                draft_thread_route: true,
                ..Context::default()
            },
            Context {
                usage_page_open: true,
                ..Context::default()
            },
        ];
        let rules = in_force(&Settings::default());
        for place in places {
            let mut taken = HashSet::new();
            for rule in rules.iter().filter(|rule| rule.when.holds(&place)) {
                assert!(
                    taken.insert(&rule.chord),
                    "{} twice in {place:?}",
                    rule.source.key
                );
            }
        }
    }

    #[test]
    fn the_older_map_still_rebinds_and_unbinds() {
        let page = Context::default();
        let palette = Some("palette.open".to_owned());
        assert_eq!(found("mod+k", page, &with_map(&[])), palette);
        assert_eq!(
            found("mod+k", page, &with_map(&[("palette.open", "")])),
            None
        );
        let moved = with_map(&[("palette.open", "mod+y")]);
        assert_eq!(found("mod+y", page, &moved), palette);
        assert_eq!(found("mod+k", page, &moved), None);
        let taken = with_map(&[("usage.open", "mod+k")]);
        assert_eq!(found("mod+k", page, &taken).as_deref(), Some("usage.open"));
        // It applies where the default did.
        let terminal = Context {
            terminal_focus: true,
            ..page
        };
        assert_eq!(found("mod+k", terminal, &taken), palette);
        assert_eq!(
            found("mod+k", page, &with_map(&[("unknown", "mod+k")])).as_deref(),
            Some("unknown")
        );
    }

    #[test]
    fn rules_add_to_the_defaults_and_remove_them() {
        let page = Context::default();
        let added = with_rules(&[("usage.open", "mod+y", "")]);
        assert_eq!(found("mod+y", page, &added).as_deref(), Some("usage.open"));
        assert_eq!(found("mod+u", page, &added).as_deref(), Some("usage.open"));
        let removed = with_rules(&[("-usage.open", "mod+u", "")]);
        assert_eq!(found("mod+u", page, &removed), None);
        // The last rule that applies wins.
        let two = with_rules(&[
            ("usage.open", "mod+k", ""),
            ("settings.open", "mod+k", "isMac"),
        ]);
        assert_eq!(found("mod+k", page, &two).as_deref(), Some("usage.open"));
        // One that cannot be read changes nothing.
        let broken = with_rules(&[("usage.open", "mod+k", "nope"), ("usage.open", "mod+", "")]);
        assert_eq!(
            found("mod+k", page, &broken).as_deref(),
            Some("palette.open")
        );
    }

    #[test]
    fn a_command_nobody_answers_lets_the_next_one_have_the_keys() {
        let rules = in_force(&with_rules(&[("usage.open", "mod+k", "")]));
        let only = |id: &'static str| {
            find(&rules, &press("mod+k"), &Context::default(), move |other| {
                other == id
            })
        };
        assert_eq!(only("palette.open"), Some("palette.open"));
        assert_eq!(only("usage.open"), Some("usage.open"));
        assert_eq!(only("none"), None);
    }

    #[test]
    fn escape_stops_only_when_nothing_is_being_typed() {
        for (terminal_focus, editable_focus, composer_focus, composer_empty, stops) in [
            (false, false, false, false, true),
            (false, true, true, true, true),
            (false, true, true, false, false),
            (false, true, false, false, false),
            (true, true, false, false, false),
        ] {
            let context = Context {
                terminal_focus,
                editable_focus,
                composer_focus,
                composer_empty,
                ..Context::default()
            };
            let found = found("escape", context, &Settings::default());
            assert_eq!(found.is_some(), stops, "{context:?}");
        }
    }

    #[test]
    fn a_tab_shows_the_shortcut_that_works_there() {
        let rules = in_force(&Settings::default());
        let label = |id, desktop| shown(&rules, id, false, desktop).map(|chord| chord.label(false));
        assert_eq!(label("thread.new", false).as_deref(), Some("Alt+N"));
        assert_eq!(label("thread.new", true).as_deref(), Some("Ctrl+N"));
        assert_eq!(label("thread.jump.9", false).as_deref(), Some("Alt+9"));
        assert_eq!(label("thread.archive", false), None);
        let own = in_force(&with_rules(&[("thread.new", "mod+y", "")]));
        let chord = shown(&own, "thread.new", false, true).unwrap();
        assert_eq!(chord.label(false), "Ctrl+Y");
    }

    #[test]
    fn browsers_keep_only_these() {
        let reserved = |keys: &str, mac| is_reserved(&keys.parse().unwrap(), mac);
        for keys in ["mod+n", "ctrl+t", "mod+shift+w", "mod+1", "mod+9"] {
            assert!(reserved(keys, false), "{keys}");
        }
        for keys in [
            "alt+n",
            "mod+alt+n",
            "mod+0",
            "mod+shift+1",
            "n",
            "mod+k",
            "cmd+n",
        ] {
            assert!(!reserved(keys, false), "{keys}");
        }
        assert!(reserved("cmd+n", true) && !reserved("ctrl+n", true));
    }
}

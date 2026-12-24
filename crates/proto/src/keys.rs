//! Keyboard shortcuts as an ordered list of rules, the way editors store them.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A shortcut: `key` runs `command` where `when` holds.
///
/// A command starting with `-` removes the rules before it: those of the same command and
/// key, or of the command alone when `key` is empty. A rule is
/// never changed by one after it: later rules only add and remove.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keybinding {
    /// e.g. `mod+k`.
    pub key: String,
    pub command: String,
    /// Where it applies, e.g. `terminalFocus`. `None` means everywhere.
    #[serde(default)]
    pub when: Option<String>,
}

impl Keybinding {
    pub fn removes(&self) -> Option<&str> {
        self.command.strip_prefix('-')
    }
}

/// The rules in force after applying every removal, in order.
pub fn resolve(rules: &[Keybinding]) -> Vec<Keybinding> {
    let mut kept: Vec<Keybinding> = Vec::new();
    for rule in rules {
        match rule.removes() {
            Some(command) => kept.retain(|earlier| {
                earlier.command != command || (!rule.key.is_empty() && earlier.key != rule.key)
            }),
            None => kept.push(rule.clone()),
        }
    }
    kept
}

/// The rules the old one-key-per-command map stands for. An empty key unbinds.
pub fn from_map(map: &BTreeMap<String, String>) -> Vec<Keybinding> {
    map.iter()
        .map(|(command, key)| match key.is_empty() {
            true => Keybinding {
                key: String::new(),
                command: format!("-{command}"),
                when: None,
            },
            false => Keybinding {
                key: key.clone(),
                command: command.clone(),
                when: None,
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(key: &str, command: &str) -> Keybinding {
        Keybinding {
            key: key.into(),
            command: command.into(),
            when: None,
        }
    }

    #[test]
    fn a_removal_drops_earlier_rules_of_its_command_and_key() {
        let rules = [
            rule("mod+k", "palette.open"),
            rule("mod+p", "palette.open"),
            rule("mod+k", "-palette.open"),
            rule("mod+k", "search.open"),
        ];
        assert_eq!(
            resolve(&rules),
            [rule("mod+p", "palette.open"), rule("mod+k", "search.open")]
        );
    }

    #[test]
    fn a_removal_without_a_key_drops_the_whole_command() {
        let rules = [
            rule("mod+k", "palette.open"),
            rule("mod+p", "palette.open"),
            rule("", "-palette.open"),
            rule("mod+o", "palette.open"),
        ];
        assert_eq!(resolve(&rules), [rule("mod+o", "palette.open")]);
    }

    #[test]
    fn a_removal_never_touches_later_rules_or_other_commands() {
        let rules = [
            rule("mod+k", "-palette.open"),
            rule("mod+k", "palette.open"),
            rule("mod+k", "other"),
        ];
        assert_eq!(
            resolve(&rules),
            [rule("mod+k", "palette.open"), rule("mod+k", "other")]
        );
        assert!(resolve(&[]).is_empty());
    }

    #[test]
    fn the_old_map_becomes_rules_and_an_empty_key_unbinds() {
        let map = BTreeMap::from([
            ("a".to_owned(), "mod+a".to_owned()),
            ("b".to_owned(), String::new()),
        ]);
        let rules = from_map(&map);
        assert_eq!(rules, [rule("mod+a", "a"), rule("", "-b")]);
        assert_eq!(resolve(&rules), [rule("mod+a", "a")]);
    }
}

//! A shortcut as people write it: `mod+shift+k`.

use rustycrew_i18n::{Text, t, text};
use std::fmt;

/// Modifiers and one key. `primary` is Cmd on a Mac and Ctrl elsewhere.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Chord {
    pub primary: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
    /// Lowercase: a character, or a name such as `escape`, `arrowup`, `f2`, `space`.
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChordError {
    Empty,
    /// Only modifiers.
    NoKey,
    TwoKeys(String, String),
    Unknown(String),
}

impl fmt::Display for ChordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str(t!(
                "Type a shortcut, for example mod+k",
                "Saisissez un raccourci, par exemple mod+k"
            )),
            Self::NoKey => f.write_str(t!(
                "Add a key after the modifiers",
                "Ajoutez une touche après les modificateurs"
            )),
            Self::TwoKeys(a, b) => f.write_str(&t!(
                format!("Use one key only, not both {a} and {b}"),
                format!("Utilisez une seule touche, pas {a} et {b} à la fois")
            )),
            Self::Unknown(key) => f.write_str(&t!(
                format!("{key} is not a key"),
                format!("{key} n’est pas une touche")
            )),
        }
    }
}

const NAMED: &[(&str, Text)] = &[
    ("escape", text!("Esc", "Échap")),
    ("enter", text!("Enter", "Entrée")),
    ("tab", text!("Tab", "Tab")),
    ("space", text!("Space", "Espace")),
    ("backspace", text!("Backspace", "Retour")),
    ("delete", text!("Delete", "Suppr")),
    ("insert", text!("Insert", "Inser")),
    ("home", text!("Home", "Origine")),
    ("end", text!("End", "Fin")),
    ("pageup", text!("PgUp", "PgPréc")),
    ("pagedown", text!("PgDn", "PgSuiv")),
    ("arrowup", text!("↑", "↑")),
    ("arrowdown", text!("↓", "↓")),
    ("arrowleft", text!("←", "←")),
    ("arrowright", text!("→", "→")),
];

/// The name a chord gives to a key, if it is one.
pub fn canonical_key(name: &str) -> Option<String> {
    let name = match name {
        "esc" => "escape",
        "return" => "enter",
        "del" => "delete",
        "up" => "arrowup",
        "down" => "arrowdown",
        "left" => "arrowleft",
        "right" => "arrowright",
        "plus" => "+",
        other => other,
    };
    let one_char = name.chars().count() == 1 && !name.chars().any(char::is_whitespace);
    let function = name
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n));
    let known = one_char || function || NAMED.iter().any(|(known, _)| *known == name);
    known.then(|| name.to_owned())
}

impl std::str::FromStr for Chord {
    type Err = ChordError;

    /// `mod+shift+k`, `alt+arrowdown`, `escape`. Case and spaces are ignored; write
    /// the plus key as `plus`.
    fn from_str(text: &str) -> Result<Self, ChordError> {
        if text.trim().is_empty() {
            return Err(ChordError::Empty);
        }
        let mut chord = Self::default();
        for part in text.split('+').map(|part| part.trim().to_lowercase()) {
            match part.as_str() {
                "mod" => chord.primary = true,
                "ctrl" | "control" => chord.ctrl = true,
                "cmd" | "meta" | "super" => chord.meta = true,
                "alt" | "option" => chord.alt = true,
                "shift" => chord.shift = true,
                key => {
                    let key =
                        canonical_key(key).ok_or_else(|| ChordError::Unknown(part.clone()))?;
                    if !chord.key.is_empty() {
                        return Err(ChordError::TwoKeys(chord.key, key));
                    }
                    chord.key = key;
                }
            }
        }
        if chord.key.is_empty() {
            return Err(ChordError::NoKey);
        }
        Ok(chord)
    }
}

impl Chord {
    /// `⇧⌘K` on a Mac, `Ctrl+Shift+K` elsewhere.
    pub fn label(&self, mac: bool) -> String {
        let key = NAMED
            .iter()
            .find(|(name, _)| *name == self.key)
            .map_or_else(
                || self.key.to_uppercase(),
                |(_, shown)| shown.get().to_owned(),
            );
        let modifiers = [
            (self.ctrl || (self.primary && !mac), "⌃", "Ctrl+"),
            (self.alt, "⌥", "Alt+"),
            (self.shift, "⇧", t!("Shift+", "Maj+")),
            (
                self.meta || (self.primary && mac),
                "⌘",
                // Only reachable off a Mac when `meta` is asked for by name.
                "Meta+",
            ),
        ];
        let mut out: String = modifiers
            .iter()
            .filter(|(held, _, _)| *held)
            .map(|(_, symbol, name)| if mac { *symbol } else { *name })
            .collect();
        out.push_str(&key);
        out
    }
}

/// The form stored in `Settings::keybindings`, accepted by [`Chord::from_str`].
impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let modifiers = [
            (self.primary, "mod+"),
            (self.ctrl, "ctrl+"),
            (self.meta, "meta+"),
            (self.alt, "alt+"),
            (self.shift, "shift+"),
        ];
        for (_, name) in modifiers.iter().filter(|(held, _)| *held) {
            f.write_str(name)?;
        }
        f.write_str(if self.key == "+" { "plus" } else { &self.key })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        text.parse().unwrap()
    }

    #[test]
    fn parses_modifiers_names_and_aliases() {
        let parsed = chord(" Mod + Shift+K ");
        assert!(parsed.primary && parsed.shift && !parsed.alt);
        assert_eq!(parsed.key, "k");
        assert_eq!(chord("Esc").key, "escape");
        assert_eq!(chord("alt+Down").key, "arrowdown");
        assert_eq!(chord("mod+plus").key, "+");
        assert_eq!(chord("é").key, "é");
        assert_eq!(chord("f24").key, "f24");
    }

    #[test]
    fn refuses_what_is_not_one_key() {
        assert_eq!("".parse::<Chord>(), Err(ChordError::Empty));
        assert_eq!("  ".parse::<Chord>(), Err(ChordError::Empty));
        assert_eq!("mod+shift".parse::<Chord>(), Err(ChordError::NoKey));
        assert_eq!(
            "a+b".parse::<Chord>(),
            Err(ChordError::TwoKeys("a".into(), "b".into()))
        );
        for bad in ["mod+", "f0", "f25", "hyper+k", "mod+kk"] {
            assert!(
                matches!(bad.parse::<Chord>(), Err(ChordError::Unknown(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn display_round_trips() {
        for text in ["mod+shift+k", "ctrl+meta+alt+arrowup", "mod+plus", "escape"] {
            assert_eq!(chord(text).to_string(), text);
            assert_eq!(chord(&chord(text).to_string()), chord(text));
        }
    }

    #[test]
    fn labels_follow_the_platform() {
        assert_eq!(chord("mod+shift+k").label(true), "⇧⌘K");
        assert_eq!(chord("mod+shift+k").label(false), "Ctrl+Shift+K");
        assert_eq!(chord("alt+arrowdown").label(false), "Alt+↓");
        assert_eq!(chord("escape").label(true), "Esc");
    }
}

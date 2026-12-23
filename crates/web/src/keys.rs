//! Shortcuts: parsing, matching key events and display.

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
            Self::Empty => f.write_str("Type a shortcut, for example mod+k"),
            Self::NoKey => f.write_str("Add a key after the modifiers"),
            Self::TwoKeys(a, b) => write!(f, "Use one key only, not both {a} and {b}"),
            Self::Unknown(key) => write!(f, "{key} is not a key"),
        }
    }
}

const NAMED: &[(&str, &str)] = &[
    ("escape", "Esc"),
    ("enter", "Enter"),
    ("tab", "Tab"),
    ("space", "Space"),
    ("backspace", "Backspace"),
    ("delete", "Delete"),
    ("insert", "Insert"),
    ("home", "Home"),
    ("end", "End"),
    ("pageup", "PgUp"),
    ("pagedown", "PgDn"),
    ("arrowup", "↑"),
    ("arrowdown", "↓"),
    ("arrowleft", "←"),
    ("arrowright", "→"),
];

fn canonical_key(name: &str) -> Option<String> {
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

/// The part of a `KeyboardEvent` that shortcuts look at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stroke {
    /// `event.key`
    pub key: String,
    /// `event.code`
    pub code: String,
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
    /// AltGr types characters, so it never triggers a shortcut.
    pub alt_graph: bool,
}

impl Stroke {
    pub fn from_event(event: &web_sys::KeyboardEvent) -> Self {
        Self {
            key: event.key(),
            code: event.code(),
            ctrl: event.ctrl_key(),
            meta: event.meta_key(),
            alt: event.alt_key(),
            shift: event.shift_key(),
            alt_graph: event.get_modifier_state("AltGraph"),
        }
    }

    fn is_modifier(&self) -> bool {
        matches!(
            self.key.as_str(),
            "Control" | "Shift" | "Alt" | "Meta" | "AltGraph" | "CapsLock" | "Dead" | "" | "OS"
        ) && character_of(&self.code).is_none()
    }

    /// The key as a chord names it. Falls back to the physical key when a modifier
    /// changed the character: Alt+N types `˜` on a Mac, Shift+1 types `!`.
    fn key_name(&self) -> String {
        if self.key == " " {
            return "space".into();
        }
        let typed = self.key.to_lowercase();
        let is_letter_or_digit =
            typed.chars().count() == 1 && typed.chars().all(|c| c.is_ascii_alphanumeric());
        if is_letter_or_digit || !(self.alt || self.shift || self.ctrl || self.meta) {
            return typed;
        }
        character_of(&self.code).map_or(typed, |c| c.to_string())
    }

    /// The chord a user just pressed, to record a new shortcut. `None` for a lone modifier.
    pub fn to_chord(&self, mac: bool) -> Option<Chord> {
        if self.is_modifier() || self.alt_graph {
            return None;
        }
        let key = canonical_key(&self.key_name())?;
        Some(Chord {
            primary: if mac { self.meta } else { self.ctrl },
            ctrl: mac && self.ctrl,
            meta: !mac && self.meta,
            alt: self.alt,
            shift: self.shift,
            key,
        })
    }
}

/// The unshifted character of a physical key on a US layout.
fn character_of(code: &str) -> Option<char> {
    if let Some(letter) = code.strip_prefix("Key") {
        return letter.chars().next().map(|c| c.to_ascii_lowercase());
    }
    if let Some(digit) = code.strip_prefix("Digit") {
        return digit.chars().next();
    }
    Some(match code {
        "BracketLeft" => '[',
        "BracketRight" => ']',
        "Slash" => '/',
        "Backslash" => '\\',
        "Backquote" => '`',
        "Comma" => ',',
        "Period" => '.',
        "Minus" => '-',
        "Equal" => '=',
        "Semicolon" => ';',
        "Quote" => '\'',
        _ => return None,
    })
}

impl Chord {
    pub fn matches(&self, stroke: &Stroke, mac: bool) -> bool {
        let ctrl = self.ctrl || (self.primary && !mac);
        let meta = self.meta || (self.primary && mac);
        !stroke.alt_graph
            && ctrl == stroke.ctrl
            && meta == stroke.meta
            && self.alt == stroke.alt
            && self.shift == stroke.shift
            && self.key == stroke.key_name()
    }

    /// `⇧⌘K` on a Mac, `Ctrl+Shift+K` elsewhere.
    pub fn label(&self, mac: bool) -> String {
        let key = NAMED
            .iter()
            .find(|(name, _)| *name == self.key)
            .map_or_else(|| self.key.to_uppercase(), |(_, shown)| (*shown).to_owned());
        let modifiers = [
            (self.ctrl || (self.primary && !mac), "⌃", "Ctrl+"),
            (self.alt, "⌥", "Alt+"),
            (self.shift, "⇧", "Shift+"),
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

    fn stroke(key: &str, code: &str) -> Stroke {
        Stroke {
            key: key.into(),
            code: code.into(),
            ..Stroke::default()
        }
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

    #[test]
    fn mod_is_cmd_on_a_mac_and_ctrl_elsewhere() {
        let ctrl = Stroke {
            ctrl: true,
            ..stroke("k", "KeyK")
        };
        let cmd = Stroke {
            meta: true,
            ..stroke("k", "KeyK")
        };
        assert!(chord("mod+k").matches(&ctrl, false));
        assert!(!chord("mod+k").matches(&ctrl, true));
        assert!(chord("mod+k").matches(&cmd, true));
        assert!(!chord("mod+k").matches(&cmd, false));
        assert!(!chord("k").matches(&ctrl, false));
    }

    #[test]
    fn modifiers_must_match_exactly() {
        let shifted = Stroke {
            ctrl: true,
            shift: true,
            ..stroke("K", "KeyK")
        };
        assert!(!chord("mod+k").matches(&shifted, false));
        assert!(chord("mod+shift+k").matches(&shifted, false));
    }

    #[test]
    fn physical_keys_help_only_when_the_character_changed() {
        let mac_alt_n = Stroke {
            alt: true,
            ..stroke("Dead", "KeyN")
        };
        assert!(chord("alt+n").matches(&mac_alt_n, true));
        assert_eq!(mac_alt_n.to_chord(true), Some(chord("alt+n")));
        // AZERTY: the key printed A sits where QWERTY has Q.
        let azerty_a = Stroke {
            ctrl: true,
            ..stroke("a", "KeyQ")
        };
        assert!(chord("mod+a").matches(&azerty_a, false));
        assert!(!chord("mod+q").matches(&azerty_a, false));
        // AZERTY types & on the 1 key.
        let azerty_1 = Stroke {
            alt: true,
            ..stroke("&", "Digit1")
        };
        assert!(chord("alt+1").matches(&azerty_1, false));
        // Without a modifier the typed character is what counts.
        assert!(chord("&").matches(&stroke("&", "Digit1"), false));
    }

    #[test]
    fn altgr_and_lone_modifiers_are_not_shortcuts() {
        let altgr = Stroke {
            ctrl: true,
            alt: true,
            alt_graph: true,
            ..stroke("n", "KeyN")
        };
        assert!(!chord("ctrl+alt+n").matches(&altgr, false));
        assert_eq!(altgr.to_chord(false), None);
        let shift = Stroke {
            shift: true,
            ..stroke("Shift", "ShiftLeft")
        };
        assert_eq!(shift.to_chord(false), None);
    }

    #[test]
    fn records_what_was_pressed() {
        let pressed = Stroke {
            ctrl: true,
            shift: true,
            ..stroke("!", "Digit1")
        };
        assert_eq!(pressed.to_chord(false).unwrap().to_string(), "mod+shift+1");
        assert_eq!(pressed.to_chord(true).unwrap().to_string(), "ctrl+shift+1");
        assert_eq!(stroke(" ", "Space").to_chord(false).unwrap().key, "space");
    }
}

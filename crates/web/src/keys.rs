//! Shortcuts: matching key events.

use rustycrew_proto::shortcuts::chord::canonical_key;
pub use rustycrew_proto::shortcuts::{Chord, ChordError};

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
    // not translated
    if let Some(letter) = code.strip_prefix("Key") {
        return letter.chars().next().map(|c| c.to_ascii_lowercase());
    }
    // not translated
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

impl Stroke {
    /// Whether this is what the chord asks for.
    pub fn matches(&self, chord: &Chord, mac: bool) -> bool {
        let ctrl = chord.ctrl || (chord.primary && !mac);
        let meta = chord.meta || (chord.primary && mac);
        !self.alt_graph
            && ctrl == self.ctrl
            && meta == self.meta
            && chord.alt == self.alt
            && chord.shift == self.shift
            && chord.key == self.key_name()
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
    fn mod_is_cmd_on_a_mac_and_ctrl_elsewhere() {
        let ctrl = Stroke {
            ctrl: true,
            ..stroke("k", "KeyK")
        };
        let cmd = Stroke {
            meta: true,
            ..stroke("k", "KeyK")
        };
        assert!(ctrl.matches(&chord("mod+k"), false));
        assert!(!ctrl.matches(&chord("mod+k"), true));
        assert!(cmd.matches(&chord("mod+k"), true));
        assert!(!cmd.matches(&chord("mod+k"), false));
        assert!(!ctrl.matches(&chord("k"), false));
    }

    #[test]
    fn modifiers_must_match_exactly() {
        let shifted = Stroke {
            ctrl: true,
            shift: true,
            ..stroke("K", "KeyK")
        };
        assert!(!shifted.matches(&chord("mod+k"), false));
        assert!(shifted.matches(&chord("mod+shift+k"), false));
    }

    #[test]
    fn physical_keys_help_only_when_the_character_changed() {
        let mac_alt_n = Stroke {
            alt: true,
            ..stroke("Dead", "KeyN")
        };
        assert!(mac_alt_n.matches(&chord("alt+n"), true));
        assert_eq!(mac_alt_n.to_chord(true), Some(chord("alt+n")));
        // AZERTY: the key printed A sits where QWERTY has Q.
        let azerty_a = Stroke {
            ctrl: true,
            ..stroke("a", "KeyQ")
        };
        assert!(azerty_a.matches(&chord("mod+a"), false));
        assert!(!azerty_a.matches(&chord("mod+q"), false));
        // AZERTY types & on the 1 key.
        let azerty_1 = Stroke {
            alt: true,
            ..stroke("&", "Digit1")
        };
        assert!(azerty_1.matches(&chord("alt+1"), false));
        // Without a modifier the typed character is what counts.
        assert!(stroke("&", "Digit1").matches(&chord("&"), false));
    }

    #[test]
    fn altgr_and_lone_modifiers_are_not_shortcuts() {
        let altgr = Stroke {
            ctrl: true,
            alt: true,
            alt_graph: true,
            ..stroke("n", "KeyN")
        };
        assert!(!altgr.matches(&chord("ctrl+alt+n"), false));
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

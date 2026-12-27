//! Keys, from the names of the web to what the browser takes.

use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub shift: bool,
}

impl Modifiers {
    pub fn bits(self) -> u8 {
        u8::from(self.alt)
            | u8::from(self.ctrl) << 1
            | u8::from(self.meta) << 2
            | u8::from(self.shift) << 3
    }
}

/// A key going down or up, named as in `KeyboardEvent.key` and `KeyboardEvent.code`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub key: String,
    pub code: String,
    pub modifiers: Modifiers,
    pub down: bool,
    pub repeat: bool,
    /// `KeyboardEvent.keyCode`, where the keyboard told it. Else it is found from the names.
    pub number: Option<u16>,
    /// It types although Alt is held, as the Option key of a Mac has it.
    pub alt_types: bool,
}

impl Key {
    /// The parameters of `Input.dispatchKeyEvent`.
    pub fn event(&self) -> Value {
        let text = self.text();
        let kind = match (self.down, text.is_some()) {
            (false, _) => "keyUp",
            (true, true) => "keyDown",
            (true, false) => "rawKeyDown",
        };
        let mut event = json!({
            "type": kind,
            "key": self.key,
            "code": self.code,
            "modifiers": self.modifiers.bits(),
            "windowsVirtualKeyCode": self.number(),
            "autoRepeat": self.repeat,
            "isKeypad": self.code.starts_with("Numpad"),
        });
        if let Some(text) = text.filter(|_| self.down) {
            event["text"] = text.into();
        }
        if self.down
            && let Some(command) = self.command()
        {
            event["commands"] = json!([command]);
        }
        event
    }

    fn number(&self) -> u16 {
        let told = self.number.filter(|number| *number > 0);
        told.unwrap_or_else(|| virtual_key(&self.key, &self.code))
    }

    /// What the key types.
    fn text(&self) -> Option<&str> {
        let Modifiers {
            alt, ctrl, meta, ..
        } = self.modifiers;
        // AltGr comes as both of them on Windows.
        if meta || (ctrl && !alt) || (alt && !ctrl && !self.alt_types) {
            return None;
        }
        match self.key.as_str() {
            "Enter" => Some("\r"),
            key if key.chars().count() == 1 => Some(key),
            _ => None,
        }
    }

    /// What the key does in a text. The browser leaves this to the window it does not have.
    fn command(&self) -> Option<&'static str> {
        let Modifiers {
            alt,
            ctrl,
            meta,
            shift,
        } = self.modifiers;
        if alt || ctrl == meta {
            return None;
        }
        Some(match (self.key.to_lowercase().as_str(), shift) {
            ("a", false) => "selectAll",
            ("z", false) => "undo",
            ("z", true) | ("y", false) => "redo",
            // Only a Mac does this with its command key.
            ("arrowleft", false) if meta => "moveToBeginningOfLine",
            ("arrowleft", true) if meta => "moveToBeginningOfLineAndModifySelection",
            ("arrowright", false) if meta => "moveToEndOfLine",
            ("arrowright", true) if meta => "moveToEndOfLineAndModifySelection",
            ("arrowup", false) if meta => "moveToBeginningOfDocument",
            ("arrowdown", false) if meta => "moveToEndOfDocument",
            _ => return None,
        })
    }
}

/// `Enter`, `a`, `Control+Shift+K`: the keys to press for what an agent wrote. The last one is
/// the key, the others are held meanwhile.
pub fn parse(text: &str) -> Result<Key, String> {
    // `+` alone, or `Control++`.
    let (held, key) = match text.strip_suffix('+') {
        Some(rest) => (rest.strip_suffix('+').unwrap_or(rest), "+"),
        None => text.rsplit_once('+').unwrap_or(("", text)),
    };
    let mut modifiers = Modifiers::default();
    for name in held.split('+').filter(|name| !name.is_empty()) {
        match name.trim().to_ascii_lowercase().as_str() {
            "control" | "ctrl" => modifiers.ctrl = true,
            "controlormeta" if cfg!(target_os = "macos") => modifiers.meta = true,
            "controlormeta" => modifiers.ctrl = true,
            "shift" => modifiers.shift = true,
            "alt" | "option" => modifiers.alt = true,
            "meta" | "command" | "cmd" => modifiers.meta = true,
            _ => return Err(format!("\"{name}\" is not a key to hold")),
        }
    }
    let key = match key {
        " " => " ".to_owned(),
        key => named(key.trim()).ok_or_else(|| {
            format!(
                "\"{key}\" is not a key. Use names such as Enter, Tab, Escape, ArrowDown, F5 or a"
            )
        })?,
    };
    let key = match modifiers.shift && key.len() == 1 {
        true => key.to_uppercase(),
        false => key,
    };
    Ok(Key {
        code: code_of(&key),
        key,
        modifiers,
        down: true,
        repeat: false,
        number: None,
        alt_types: false,
    })
}

const NAMED: [(&str, u16); 18] = [
    ("Backspace", 8),
    ("Tab", 9),
    ("Enter", 13),
    ("Shift", 16),
    ("Control", 17),
    ("Alt", 18),
    ("Escape", 27),
    ("PageUp", 33),
    ("PageDown", 34),
    ("End", 35),
    ("Home", 36),
    ("ArrowLeft", 37),
    ("ArrowUp", 38),
    ("ArrowRight", 39),
    ("ArrowDown", 40),
    ("Insert", 45),
    ("Delete", 46),
    ("Meta", 91),
];

fn named(key: &str) -> Option<String> {
    if key.chars().count() == 1 {
        return Some(key.to_owned());
    }
    let lower = key.to_ascii_lowercase();
    let wanted = match lower.as_str() {
        "space" => return Some(" ".into()),
        "esc" => "escape",
        "return" => "enter",
        "del" => "delete",
        "left" => "arrowleft",
        "right" => "arrowright",
        "up" => "arrowup",
        "down" => "arrowdown",
        other => other,
    };
    let known = NAMED
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
        .map(|(name, _)| (*name).to_owned());
    known.or_else(|| function_key(wanted).map(|number| format!("F{number}")))
}

fn function_key(key: &str) -> Option<u16> {
    let number = key.strip_prefix(['f', 'F'])?.parse().ok()?;
    (1..=24).contains(&number).then_some(number)
}

fn code_of(key: &str) -> String {
    match key.as_bytes() {
        [letter] if letter.is_ascii_alphabetic() => {
            format!("Key{}", letter.to_ascii_uppercase() as char)
        }
        [digit] if digit.is_ascii_digit() => format!("Digit{}", *digit as char),
        b" " => "Space".into(),
        [sign] => {
            let found = SIGNS
                .iter()
                .find(|(signs, ..)| signs.contains(*sign as char));
            found.map_or_else(String::new, |(_, code, _)| (*code).to_owned())
        }
        _ if key.is_ascii() => key.to_owned(),
        _ => String::new(),
    }
}

/// The keys of signs: what an American keyboard types with them, their place and their number.
const SIGNS: [(&str, &str, u16); 11] = [
    (";:", "Semicolon", 186),
    ("=+", "Equal", 187),
    (",<", "Comma", 188),
    ("-_", "Minus", 189),
    (".>", "Period", 190),
    ("/?", "Slash", 191),
    ("`~", "Backquote", 192),
    ("[{", "BracketLeft", 219),
    ("\\|", "Backslash", 220),
    ("]}", "BracketRight", 221),
    ("'\"", "Quote", 222),
];

/// The number Windows gives the key, by which pages of before `KeyboardEvent.key` know it.
/// A letter counts for itself, wherever the keyboard has it.
fn virtual_key(key: &str, code: &str) -> u16 {
    if let Some((_, number)) = NAMED.iter().find(|(name, _)| *name == key) {
        return *number;
    }
    if let Some(number) = function_key(key) {
        return 111 + number;
    }
    if let [one] = key.as_bytes()
        && (one.is_ascii_alphanumeric() || *one == b' ')
    {
        return one.to_ascii_uppercase().into();
    }
    if let Some((_, _, number)) = SIGNS.iter().find(|(_, place, _)| *place == code) {
        return *number;
    }
    let place = code.strip_prefix("Key").or(code.strip_prefix("Digit"));
    match place.unwrap_or_default().as_bytes() {
        [one] if one.is_ascii_alphanumeric() => one.to_ascii_uppercase().into(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(text: &str) -> Value {
        parse(text).unwrap().event()
    }

    #[test]
    fn letters_type_and_shortcuts_do_not() {
        let a = event("a");
        assert_eq!(
            (
                &a["type"],
                &a["text"],
                &a["code"],
                &a["windowsVirtualKeyCode"]
            ),
            (&json!("keyDown"), &json!("a"), &json!("KeyA"), &json!(65))
        );
        let all = event("Control+a");
        assert_eq!(all["type"], "rawKeyDown");
        assert_eq!(all["modifiers"], 2);
        assert_eq!(all["commands"], json!(["selectAll"]));
        assert!(all.get("text").is_none());
        assert_eq!(event("Shift+a")["text"], "A");
        assert_eq!(event("é")["text"], "é");
        assert_eq!(event("Enter")["text"], "\r");
        assert_eq!(event("Control+Shift+z")["commands"], json!(["redo"]));
        // AltGr on Windows.
        assert_eq!(event("Control+Alt+@")["text"], "@");
    }

    #[test]
    fn names_are_read_as_people_write_them() {
        for (text, key, number) in [
            ("esc", "Escape", 27),
            ("arrowdown", "ArrowDown", 40),
            ("Down", "ArrowDown", 40),
            ("f5", "F5", 116),
            ("Space", " ", 32),
            (" ", " ", 32),
            ("+", "+", 187),
            ("Control++", "+", 187),
            ("Control+/", "/", 191),
            (".", ".", 190),
            ("é", "é", 0),
            ("9", "9", 57),
        ] {
            let event = event(text);
            assert_eq!(event["key"], key, "{text}");
            assert_eq!(event["windowsVirtualKeyCode"], number, "{text}");
        }
        for wrong in ["", "Control+", "Hyper+a", "F25", "Entre"] {
            assert!(
                parse(wrong).is_err() || wrong == "Control+",
                "{wrong}: {:?}",
                parse(wrong)
            );
        }
    }

    #[test]
    fn a_key_counts_for_what_it_types_and_not_for_its_place() {
        let number = |key: &str, code: &str, told: Option<u16>| {
            let key = Key {
                key: key.into(),
                code: code.into(),
                number: told,
                ..parse("a").unwrap()
            };
            key.event()["windowsVirtualKeyCode"].clone()
        };
        for (key, code, expected) in [
            // A French keyboard.
            ("z", "KeyW", 90),
            ("Q", "KeyA", 81),
            ("&", "Digit1", 49),
            ("m", "Semicolon", 77),
            // An American one.
            ("/", "Slash", 191),
            ("?", "Slash", 191),
            ("я", "KeyZ", 90),
            ("ù", "", 0),
        ] {
            assert_eq!(number(key, code, None), expected, "{key} {code}");
        }
        // The keyboard knows best.
        assert_eq!(number(",", "KeyM", Some(188)), 188);
        assert_eq!(number("z", "KeyW", Some(0)), 90);
    }

    #[test]
    fn alt_types_only_on_a_mac() {
        let typed = |key: &str, alt_types| {
            let key = Key {
                key: key.into(),
                alt_types,
                ..parse("Alt+b").unwrap()
            };
            key.event().get("text").cloned()
        };
        assert_eq!(typed("b", false), None);
        assert_eq!(typed("é", false), None);
        assert_eq!(typed("∫", true), Some(json!("∫")));
        assert_eq!(typed("|", true), Some(json!("|")));
        // AltGr on Windows.
        assert_eq!(event("Control+Alt+@")["text"], "@");
    }

    #[test]
    fn a_key_goes_up_without_typing() {
        let up = Key {
            down: false,
            ..parse("Control+a").unwrap()
        };
        assert_eq!(up.event()["type"], "keyUp");
        assert!(up.event().get("commands").is_none());
    }
}

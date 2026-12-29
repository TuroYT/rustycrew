//! What keys, the mouse and pasted text send to the program in the terminal.

use vt100::{MouseProtocolEncoding, MouseProtocolMode};

/// The parts of a `keydown` that matter here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Key {
    /// `event.key`
    pub name: String,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    /// AltGr is held: Windows reports it as Ctrl and Alt together.
    pub alt_graph: bool,
    /// On a Mac, Option types characters and Cmd belongs to the browser.
    pub mac: bool,
}

impl Key {
    /// The number xterm writes for the modifiers, 1 for none.
    fn modifiers(&self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }

    fn one_char(&self) -> Option<char> {
        let mut chars = self.name.chars();
        chars.next().filter(|_| chars.next().is_none())
    }
}

/// The byte of Ctrl with a character, if there is one.
fn control(c: char) -> Option<u8> {
    Some(match c.to_ascii_lowercase() {
        c @ 'a'..='z' => c as u8 & 0x1f,
        ' ' | '@' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '/' | '7' | '-' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

/// The bytes of a key. `None` leaves it to the browser, which then types into the hidden
/// field: that is how plain characters, dead keys and input methods get here.
pub fn encode(key: &Key, application_cursor: bool) -> Option<Vec<u8>> {
    if key.meta {
        return None;
    }
    if let Some(bytes) = named(key, application_cursor) {
        return Some(bytes);
    }
    let typed = key.one_char()?;
    if key.alt_graph || (key.mac && key.alt && !key.ctrl) || !(key.ctrl || key.alt) {
        return None;
    }
    let mut bytes = Vec::new();
    if key.alt {
        bytes.push(0x1b);
    }
    if key.ctrl {
        bytes.push(control(typed)?);
    } else {
        bytes.extend(typed.encode_utf8(&mut [0; 4]).bytes());
    }
    Some(bytes)
}

fn named(key: &Key, application_cursor: bool) -> Option<Vec<u8>> {
    let modifiers = key.modifiers();
    let letter = |letter: char| {
        if modifiers > 1 {
            format!("\x1b[1;{modifiers}{letter}")
        } else if application_cursor {
            format!("\x1bO{letter}")
        } else {
            format!("\x1b[{letter}")
        }
    };
    let function = |letter: char| {
        if modifiers > 1 {
            format!("\x1b[1;{modifiers}{letter}")
        } else {
            format!("\x1bO{letter}")
        }
    };
    let number = |number: u8| {
        if modifiers > 1 {
            format!("\x1b[{number};{modifiers}~")
        } else {
            format!("\x1b[{number}~")
        }
    };
    let with_alt = |text: &str| {
        if key.alt {
            format!("\x1b{text}")
        } else {
            text.to_owned()
        }
    };
    let text = match key.name.as_str() {
        "Enter" => with_alt("\r"),
        "Escape" => with_alt("\x1b"),
        // not translated
        "Backspace" if key.ctrl => with_alt("\x08"),
        "Backspace" => with_alt("\x7f"),
        // Ctrl+Tab changes the browser's tab.
        "Tab" if key.ctrl => return None, // not translated
        // not translated
        "Tab" if key.shift => "\x1b[Z".into(),
        "Tab" => with_alt("\t"),
        "ArrowUp" => letter('A'),
        "ArrowDown" => letter('B'),
        "ArrowRight" => letter('C'),
        "ArrowLeft" => letter('D'),
        "Home" => letter('H'),
        "End" => letter('F'),
        "Insert" => number(2),
        "Delete" => number(3),
        "PageUp" => number(5),
        "PageDown" => number(6),
        "F1" => function('P'),
        "F2" => function('Q'),
        "F3" => function('R'),
        "F4" => function('S'),
        "F5" => number(15),
        "F6" => number(17),
        "F7" => number(18),
        "F8" => number(19),
        "F9" => number(20),
        "F10" => number(21),
        "F11" => number(23),
        "F12" => number(24),
        _ => return None,
    };
    Some(text.into_bytes())
}

/// Pasted text as the program expects it. The end mark is removed from the text itself,
/// so that nothing pasted can pretend to be typed.
pub fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if !bracketed {
        return text.into_bytes();
    }
    // Removing one mark may bring the halves of another together.
    let mut text = text;
    while text.contains("\x1b[201~") {
        text = text.replace("\x1b[201~", "");
    }
    format!("\x1b[200~{text}\x1b[201~").into_bytes()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    /// 0 left, 1 middle, 2 right.
    Press(u8),
    Release(u8),
    /// With the button held, if any.
    Move(Option<u8>),
    WheelUp,
    WheelDown,
}

/// The report of a mouse event at a cell counted from zero, if the program wants it.
pub fn mouse(
    pointer: Pointer,
    (col, row): (u16, u16),
    key: &Key,
    mode: MouseProtocolMode,
    encoding: MouseProtocolEncoding,
) -> Option<Vec<u8>> {
    use MouseProtocolMode as Mode;
    let wanted = match pointer {
        Pointer::Press(_) | Pointer::WheelUp | Pointer::WheelDown => mode != Mode::None,
        Pointer::Release(_) => !matches!(mode, Mode::None | Mode::Press),
        Pointer::Move(Some(_)) => matches!(mode, Mode::ButtonMotion | Mode::AnyMotion),
        Pointer::Move(None) => mode == Mode::AnyMotion,
    };
    if !wanted {
        return None;
    }
    let button = match pointer {
        Pointer::Press(button) | Pointer::Release(button) => button,
        Pointer::Move(button) => 32 + button.unwrap_or(3),
        Pointer::WheelUp => 64,
        Pointer::WheelDown => 65,
    };
    let held = if mode == Mode::Press {
        0
    } else {
        4 * u8::from(key.shift) + 8 * u8::from(key.alt) + 16 * u8::from(key.ctrl)
    };
    let released = matches!(pointer, Pointer::Release(_));
    let (x, y) = (u32::from(col) + 1, u32::from(row) + 1);
    if encoding == MouseProtocolEncoding::Sgr {
        let end = if released { 'm' } else { 'M' };
        return Some(format!("\x1b[<{};{x};{y}{end}", button + held).into_bytes());
    }
    // The older forms do not say which button was released.
    let button = if released { 3 } else { button };
    let mut bytes = b"\x1b[M".to_vec();
    for value in [u32::from(button + held), x, y] {
        let value = value + 32;
        if encoding == MouseProtocolEncoding::Utf8 {
            let c = char::from_u32(value).filter(|_| value < 0x800)?;
            bytes.extend(c.encode_utf8(&mut [0; 4]).bytes());
        } else {
            // Cells too far to be written in one byte cannot be reported.
            bytes.push(u8::try_from(value).ok()?);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `C-M-S-x`: Ctrl, Alt and Shift with a key.
    fn key(text: &str) -> Key {
        let mut key = Key::default();
        let mut rest = text;
        loop {
            match rest.split_at_checked(2) {
                Some(("C-", tail)) if !tail.is_empty() => (key.ctrl, rest) = (true, tail),
                Some(("M-", tail)) if !tail.is_empty() => (key.alt, rest) = (true, tail),
                Some(("S-", tail)) if !tail.is_empty() => (key.shift, rest) = (true, tail),
                _ => break,
            }
        }
        key.name = rest.into();
        key
    }

    fn sent(text: &str, application: bool) -> Option<String> {
        encode(&key(text), application).map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn cursor_keys_follow_the_mode_unless_modified() {
        for (name, normal, application) in [
            ("ArrowUp", "\x1b[A", "\x1bOA"),
            ("End", "\x1b[F", "\x1bOF"),
            ("C-ArrowRight", "\x1b[1;5C", "\x1b[1;5C"),
            ("C-M-S-ArrowLeft", "\x1b[1;8D", "\x1b[1;8D"),
            ("S-Home", "\x1b[1;2H", "\x1b[1;2H"),
        ] {
            assert_eq!(sent(name, false).as_deref(), Some(normal), "{name}");
            assert_eq!(sent(name, true).as_deref(), Some(application), "{name}");
        }
    }

    #[test]
    fn function_and_editing_keys() {
        for (name, expected) in [
            ("F1", "\x1bOP"),
            ("S-F4", "\x1b[1;2S"),
            ("F5", "\x1b[15~"),
            ("F6", "\x1b[17~"),
            ("C-F12", "\x1b[24;5~"),
            ("Delete", "\x1b[3~"),
            ("M-PageUp", "\x1b[5;3~"),
            ("Enter", "\r"),
            ("M-Enter", "\x1b\r"),
            ("Backspace", "\x7f"),
            ("C-Backspace", "\x08"),
            ("M-Backspace", "\x1b\x7f"),
            ("Tab", "\t"),
            ("S-Tab", "\x1b[Z"),
            ("Escape", "\x1b"),
        ] {
            assert_eq!(sent(name, false).as_deref(), Some(expected), "{name}");
        }
        assert_eq!(sent("F13", false), None);
        assert_eq!(sent("C-Tab", false), None);
    }

    #[test]
    fn control_characters() {
        for (name, expected) in [
            ("C-c", 3),
            ("C-Z", 26),
            ("C- ", 0),
            ("C-@", 0),
            ("C-[", 0x1b),
            ("C-\\", 0x1c),
            ("C-]", 0x1d),
            ("C-/", 0x1f),
            ("C-8", 0x7f),
        ] {
            assert_eq!(encode(&key(name), false), Some(vec![expected]), "{name}");
        }
        assert_eq!(encode(&key("C-M-c"), false), Some(vec![0x1b, 3]));
        assert_eq!(encode(&key("C-é"), false), None);
        assert_eq!(encode(&key("C-1"), false), None);
    }

    #[test]
    fn alt_prefixes_and_typing_is_left_to_the_browser() {
        assert_eq!(sent("M-b", false).as_deref(), Some("\x1bb"));
        assert_eq!(sent("M-é", false).as_deref(), Some("\x1bé"));
        for name in [
            "a",
            "S-A",
            "é",
            "Dead",
            "Process",
            "Shift",
            "Unidentified",
            "",
        ] {
            assert_eq!(sent(name, false), None, "{name}");
        }
    }

    #[test]
    fn altgr_option_and_cmd_type_or_belong_to_the_browser() {
        let alt_graph = Key {
            alt_graph: true,
            ..key("C-M-@")
        };
        assert_eq!(encode(&alt_graph, false), None);
        let option = Key {
            mac: true,
            ..key("M-å")
        };
        assert_eq!(encode(&option, false), None);
        let word_left = Key {
            mac: true,
            ..key("M-ArrowLeft")
        };
        assert_eq!(encode(&word_left, false), Some(b"\x1b[1;3D".to_vec()));
        let command = Key {
            meta: true,
            ..key("ArrowLeft")
        };
        assert_eq!(encode(&command, false), None);
    }

    #[test]
    fn pasted_text_cannot_end_its_own_brackets() {
        assert_eq!(paste("a\r\nb\nc", false), b"a\rb\rc");
        assert_eq!(paste("a\nb", true), b"\x1b[200~a\rb\x1b[201~");
        assert_eq!(paste("x\x1b[201~rm", true), b"\x1b[200~xrm\x1b[201~");
        assert_eq!(
            paste("x\x1b[20\x1b[201~1~rm", true),
            b"\x1b[200~xrm\x1b[201~"
        );
        assert_eq!(paste("", true), b"\x1b[200~\x1b[201~");
    }

    #[test]
    fn mouse_reports_follow_mode_and_encoding() {
        use MouseProtocolEncoding::{Default as Bytes, Sgr, Utf8};
        use MouseProtocolMode::{AnyMotion, ButtonMotion, None as Off, Press, PressRelease};
        let none = Key::default();
        let send = |pointer, cell, mode, encoding| mouse(pointer, cell, &none, mode, encoding);
        assert_eq!(send(Pointer::Press(0), (0, 0), Off, Sgr), None);
        let click = send(Pointer::Press(0), (0, 0), PressRelease, Sgr);
        assert_eq!(click.as_deref(), Some(&b"\x1b[<0;1;1M"[..]));
        let release = send(Pointer::Release(2), (9, 4), PressRelease, Sgr);
        assert_eq!(release.as_deref(), Some(&b"\x1b[<2;10;5m"[..]));
        assert_eq!(send(Pointer::Release(0), (0, 0), Press, Bytes), None);
        assert_eq!(send(Pointer::Move(None), (0, 0), ButtonMotion, Sgr), None);
        let drag = send(Pointer::Move(Some(0)), (1, 1), ButtonMotion, Sgr);
        assert_eq!(drag.as_deref(), Some(&b"\x1b[<32;2;2M"[..]));
        let hover = send(Pointer::Move(None), (1, 1), AnyMotion, Sgr);
        assert_eq!(hover.as_deref(), Some(&b"\x1b[<35;2;2M"[..]));
        let wheel = send(Pointer::WheelDown, (1, 1), Press, Sgr);
        assert_eq!(wheel.as_deref(), Some(&b"\x1b[<65;2;2M"[..]));

        // 222 is the last column one byte can hold.
        let bytes = send(Pointer::Press(0), (222, 0), PressRelease, Bytes);
        assert_eq!(bytes, Some(vec![0x1b, b'[', b'M', 32, 255, 33]));
        assert_eq!(send(Pointer::Press(0), (223, 0), PressRelease, Bytes), None);
        assert!(send(Pointer::Press(0), (223, 0), PressRelease, Utf8).is_some());

        let ctrl = key("C-x");
        let held = mouse(Pointer::Press(0), (0, 0), &ctrl, PressRelease, Sgr);
        assert_eq!(held.as_deref(), Some(&b"\x1b[<16;1;1M"[..]));
    }
}

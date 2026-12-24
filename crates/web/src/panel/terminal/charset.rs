//! Line drawing characters. Programs built on ncurses switch to a second character set
//! to draw boxes and send `lqk` for `┌─┐`. The emulator does not know that set, so its
//! characters are translated before they reach it.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum At {
    #[default]
    Text,
    Escape,
    /// After `ESC (` or `ESC )`, choosing the set of slot 0 or 1.
    Choose(usize),
    /// Inside `ESC [ …`, until its final byte.
    Control,
    /// Inside a string such as a title, until BEL or `ESC \`.
    String,
}

/// Follows the character sets through a stream cut at any byte.
#[derive(Clone, Debug, Default)]
pub struct Charset {
    at: At,
    /// Whether each slot holds the line drawing set.
    drawing: [bool; 2],
    active: usize,
}

fn drawn(byte: u8) -> Option<char> {
    const SET: [char; 31] = [
        '◆', '▒', '␉', '␌', '␍', '␊', '°', '±', '␤', '␋', '┘', '┐', '┌', '└', '┼', '⎺', '⎻', '─',
        '⎼', '⎽', '├', '┤', '┴', '┬', '│', '≤', '≥', 'π', '≠', '£', '·',
    ];
    SET.get(usize::from(byte.checked_sub(0x60)?)).copied()
}

impl Charset {
    pub fn translate(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        for &byte in bytes {
            let was = self.at;
            self.at = self.follow(byte);
            match byte {
                // The emulator would report them as unknown.
                0x0e if was == At::Text => self.active = 1,
                0x0f if was == At::Text => self.active = 0,
                _ => match drawn(byte).filter(|_| was == At::Text && self.drawing[self.active]) {
                    Some(c) => out.extend(c.encode_utf8(&mut [0; 4]).bytes()),
                    None => out.push(byte),
                },
            }
        }
        out
    }

    fn follow(&mut self, byte: u8) -> At {
        match (self.at, byte) {
            (At::String, 0x07) => At::Text,
            (_, 0x1b) => At::Escape,
            // Cancel any sequence.
            (_, 0x18 | 0x1a) => At::Text,
            (At::String, _) => At::String,
            (At::Escape, b'[') => At::Control,
            (At::Escape, b']' | b'P' | b'X' | b'^' | b'_') => At::String,
            (At::Escape, b'(') => At::Choose(0),
            (At::Escape, b')') => At::Choose(1),
            (At::Escape, b'c') => {
                *self = Self::default();
                At::Text
            }
            // Other intermediate bytes, then a final one.
            (At::Escape, 0x20..=0x2f) => At::Escape,
            (At::Escape, _) => At::Text,
            (At::Choose(slot), _) => {
                self.drawing[slot] = byte == b'0';
                At::Text
            }
            (At::Control, 0x40..=0x7e) => At::Text,
            (At::Control, _) => At::Control,
            (At::Text, _) => At::Text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(input: &str) -> String {
        String::from_utf8(Charset::default().translate(input.as_bytes())).unwrap()
    }

    #[test]
    fn boxes_are_drawn_and_text_is_left_alone() {
        assert_eq!(all("\x1b(0lqk\x1b(Blqk"), "\x1b(0┌─┐\x1b(Blqk");
        assert_eq!(all("plain été 🦀 ~`"), "plain été 🦀 ~`");
        assert_eq!(all("\x1b(0A9~"), "\x1b(0A9·");
    }

    #[test]
    fn shifting_between_slots_works() {
        assert_eq!(all("\x1b)0x\x0ex\x0fx"), "\x1b)0x│x");
    }

    #[test]
    fn sequences_are_not_text() {
        assert_eq!(
            all("\x1b(0\x1b[1mq\x1b]0;title q\x07q"),
            "\x1b(0\x1b[1m─\x1b]0;title q\x07─"
        );
        assert_eq!(all("\x1b(0\x1b]0;q\x1b\\q"), "\x1b(0\x1b]0;q\x1b\\─");
        assert_eq!(all("\x1b(0\x1bcq"), "\x1b(0\x1bcq");
    }

    #[test]
    fn the_stream_may_be_cut_anywhere() {
        let input = "a\x1b(0lq\x1b[31mx\x1b]2;q\x07q\x1b(Bé q".as_bytes();
        let whole = Charset::default().translate(input);
        for cut in 0..=input.len() {
            let mut set = Charset::default();
            let mut parts = set.translate(&input[..cut]);
            parts.extend(set.translate(&input[cut..]));
            assert_eq!(parts, whole, "cut at {cut}");
        }
    }
}

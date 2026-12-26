//! Text that somebody has to approve, with nothing hidden in it.

/// Splits a text at the characters that change it without being seen, which become their
/// code. `true` marks those.
pub fn visible(text: &str) -> Vec<(String, bool)> {
    let mut parts: Vec<(String, bool)> = Vec::new();
    for char in text.chars() {
        let unseen = is_unseen(char);
        let shown = if unseen {
            format!("U+{:04X}", u32::from(char))
        } else {
            char.to_string()
        };
        match parts.last_mut() {
            Some((last, false)) if !unseen => last.push_str(&shown),
            _ => parts.push((shown, unseen)),
        }
    }
    parts
}

/// Also the blanks that look like a space and do not separate the words of a command.
fn is_unseen(char: char) -> bool {
    let format = matches!(
        u32::from(char),
        0xA0 | 0xAD
            | 0x61C
            | 0x115F..=0x1160
            | 0x1680
            | 0x17B4..=0x17B5
            | 0x180B..=0x180F
            | 0x2000..=0x200F
            | 0x2028..=0x202F
            | 0x205F..=0x206F
            | 0x2800
            | 0x3000
            | 0x3164
            | 0xFE00..=0xFE0E
            | 0xFEFF
            | 0xFFA0
            | 0xE0000..=0xE0FFF
    );
    format || (char.is_control() && !matches!(char, '\n' | '\t'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_that_do_not_show_are_visible() {
        assert_eq!(visible(""), []);
        assert_eq!(visible("rm é\n\tx"), [("rm é\n\tx".to_owned(), false)]);
        assert_eq!(
            visible("a\u{202e}\u{200b}b\r"),
            [
                ("a".to_owned(), false),
                ("U+202E".to_owned(), true),
                ("U+200B".to_owned(), true),
                ("b".to_owned(), false),
                ("U+000D".to_owned(), true),
            ]
        );
        // An emoji keeps the mark that gives it its colours.
        assert_eq!(visible("❤\u{fe0f}").len(), 1);
    }
}

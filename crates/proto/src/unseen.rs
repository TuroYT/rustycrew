//! Text that somebody has to approve, with nothing hidden in it.

/// Splits a text at the characters that change it without being seen, which become their
/// code. `true` marks those.
pub fn visible(text: &str) -> Vec<(String, bool)> {
    let mut parts: Vec<(String, bool)> = Vec::new();
    let mut before = None;
    for char in text.chars() {
        let unseen = is_unseen(char) || (char == EMOJI_STYLE && !before.is_some_and(is_pictured));
        before = Some(char);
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

/// The text for a screen that writes from left to right, with its words in the order in which
/// they are read by a computer. Hebrew and Arabic letters turn what stands between them around:
/// `cp א ב` would look like `cp ב א`. Each run of them is kept apart with marks, which are only
/// for the screen: call [`visible`] before.
pub fn in_order(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut in_run = false;
    for char in text.chars() {
        let turns = is_right_to_left(char);
        if turns != in_run {
            shown.push(if turns { ISOLATE } else { END });
            in_run = turns;
        }
        shown.push(char);
    }
    if in_run {
        shown.push(END);
    }
    shown
}

const ISOLATE: char = '\u{2067}';
const END: char = '\u{2069}';
/// Gives an emoji its colours.
const EMOJI_STYLE: char = '\u{fe0f}';

/// Whether the mark for colours may follow it: the blocks where Unicode has such characters. The
/// digits, `#` and `*` are among them too, but not in a command.
fn is_pictured(char: char) -> bool {
    let may = matches!(
        u32::from(char),
        0xA9 | 0xAE | 0x203C..=0x2BFF | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x1F000..=0x1FAFF
    );
    may && !is_unseen(char)
}

/// The blocks of the scripts that are written from right to left, their digits and marks included.
fn is_right_to_left(char: char) -> bool {
    matches!(
        u32::from(char),
        0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFE | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
    )
}

/// What Unicode calls ignorable or a format, and the blanks that look like a space and do not
/// separate the words of a command.
fn is_unseen(char: char) -> bool {
    let format = matches!(
        u32::from(char),
        0xA0 | 0xAD
            | 0x34F
            | 0x600..=0x605
            | 0x61C
            | 0x6DD
            | 0x70F
            | 0x890..=0x891
            | 0x8E2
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
            | 0xFFF0..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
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
    }

    #[test]
    fn every_ignorable_character_is_marked() {
        // Default_Ignorable_Code_Point and the format characters (Cf) of Unicode 17.
        let ranges = [
            0xAD..=0xAD,
            0x34F..=0x34F,
            0x600..=0x605,
            0x61C..=0x61C,
            0x6DD..=0x6DD,
            0x70F..=0x70F,
            0x890..=0x891,
            0x8E2..=0x8E2,
            0x115F..=0x1160,
            0x17B4..=0x17B5,
            0x180B..=0x180F,
            0x200B..=0x200F,
            0x202A..=0x202E,
            0x2060..=0x206F,
            0x3164..=0x3164,
            0xFE00..=0xFE0F,
            0xFEFF..=0xFEFF,
            0xFFA0..=0xFFA0,
            0xFFF0..=0xFFFB,
            0x110BD..=0x110BD,
            0x110CD..=0x110CD,
            0x13430..=0x1343F,
            0x1BCA0..=0x1BCA3,
            0x1D173..=0x1D17A,
            0xE0000..=0xE0FFF,
        ];
        for char in ranges.into_iter().flatten().filter_map(char::from_u32) {
            let shown = visible(&format!("bui{char}ld"));
            let code = (format!("U+{:04X}", u32::from(char)), true);
            assert_eq!(shown.get(1), Some(&code), "{code:?}");
        }
    }

    #[test]
    fn only_a_picture_keeps_the_mark_for_its_colours() {
        for whole in ["❤\u{fe0f}", "rm ⚠\u{fe0f} é"] {
            assert_eq!(visible(whole), [(whole.to_owned(), false)]);
        }
        for hidden in [
            "\u{fe0f}",
            "a\u{fe0f}",
            "é\u{fe0f}",
            "e\u{301}\u{fe0f}",
            "あ\u{fe0f}",
            "1\u{fe0f}",
            "-\u{fe0f}",
            " \u{fe0f}",
            "❤\u{fe0f}\u{fe0f}",
        ] {
            let last = visible(hidden).pop();
            assert_eq!(last, Some(("U+FE0F".to_owned(), true)), "{hidden:?}");
        }
    }

    #[test]
    fn words_from_right_to_left_do_not_change_places() {
        for (text, shown) in [
            ("", ""),
            ("ls é", "ls é"),
            ("א", "\u{2067}א\u{2069}"),
            ("cp אב/ ג", "cp \u{2067}אב\u{2069}/ \u{2067}ג\u{2069}"),
            // The digits of Arabic turn what is around them too.
            ("١ - ٢", "\u{2067}١\u{2069} - \u{2067}٢\u{2069}"),
        ] {
            assert_eq!(in_order(text), shown);
        }
    }
}

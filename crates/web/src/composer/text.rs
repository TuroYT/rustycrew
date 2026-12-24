//! Text handling of the message field, free of the browser so that it can be tested.
//!
//! The DOM counts positions in UTF-16 units and Rust in bytes. Every position that
//! comes from or goes to the page is converted here, and nowhere else.

use rustycrew_proto::MAX_MESSAGE_CHARS;

/// A paste of at least this many bytes becomes a text file.
pub const LONG_PASTE_BYTES: usize = 32 * 1024;

/// UTF-16 units before `byte`, which must be on a character boundary.
pub fn byte_to_utf16(text: &str, byte: usize) -> usize {
    text[..byte.min(text.len())]
        .chars()
        .map(char::len_utf16)
        .sum()
}

/// The byte offset of a UTF-16 position. A position inside a surrogate pair, or past the
/// end, lands on the nearest boundary before it.
pub fn utf16_to_byte(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, c) in text.char_indices() {
        let next = seen + c.len_utf16();
        if next > units {
            return at;
        }
        seen = next;
    }
    text.len()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// `@`, a file of the project.
    At,
    /// `/`, a command. Only at the start of the message.
    Slash,
}

/// The word being completed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub trigger: Trigger,
    /// Byte range to replace, trigger included.
    pub start: usize,
    pub end: usize,
    /// What was typed after the trigger, up to the caret.
    pub query: String,
}

fn is_word_break(c: char) -> bool {
    c.is_whitespace()
}

/// The `@` or `/` word the caret (a byte offset) is in or right after.
///
/// `@` must start a word, so an address such as `me@example.com` is left alone.
/// `@"` opens a quoted path that may hold spaces until the closing quote.
pub fn token_at(text: &str, caret: usize) -> Option<Token> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    quoted_token(text, caret).or_else(|| plain_token(text, caret))
}

fn quoted_token(text: &str, caret: usize) -> Option<Token> {
    let before = &text[..caret];
    let open = before.rfind("@\"")?;
    let starts_word = before[..open].chars().next_back().is_none_or(is_word_break);
    let typed = &before[open + 2..];
    (starts_word && !typed.contains(['"', '\n'])).then(|| {
        let closed = text[caret..].strip_prefix('"').map_or(0, |_| 1);
        Token {
            trigger: Trigger::At,
            start: open,
            end: caret + closed,
            query: typed.to_owned(),
        }
    })
}

fn plain_token(text: &str, caret: usize) -> Option<Token> {
    let start = text[..caret]
        .char_indices()
        .rev()
        .find(|(_, c)| is_word_break(*c))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let end = caret
        + text[caret..]
            .find(is_word_break)
            .unwrap_or(text.len() - caret);
    let word = &text[start..caret];
    let trigger = match word.chars().next()? {
        '@' => Trigger::At,
        '/' if start == 0 => Trigger::Slash,
        _ => return None,
    };
    Some(Token {
        trigger,
        start,
        end,
        query: word[1..].to_owned(),
    })
}

/// How a file path is written in a message: `@src/main.rs`, or quoted when it holds a
/// space or a quote.
pub fn mention(path: &str) -> String {
    if path.contains(|c: char| c.is_whitespace() || c == '"') {
        let path = path.replace('"', "");
        format!("@\"{path}\"")
    } else {
        format!("@{path}")
    }
}

/// What goes in place of a token: `with`, then a space unless text follows that already
/// starts with one.
pub fn insertion(after: &str, with: &str) -> String {
    if after.starts_with(is_word_break) {
        with.to_owned()
    } else {
        format!("{with} ")
    }
}

/// Replaces a token with `with`. Returns the new text and where the caret goes, in bytes.
pub fn complete(text: &str, token: &Token, with: &str) -> (String, usize) {
    let after = &text[token.end..];
    let head = format!("{}{}", &text[..token.start], insertion(after, with));
    // Step over the space that was already there.
    let caret = head.len() + usize::from(after.starts_with(' '));
    (format!("{head}{after}"), caret)
}

/// Whether a paste is better sent as a file than typed into the field.
///
/// `inline` is the explicit request of the user (mod+shift+v), which always wins.
pub fn paste_as_file(pasted: &str, current_chars: usize, inline: bool) -> bool {
    if inline {
        return false;
    }
    pasted.len() >= LONG_PASTE_BYTES
        || current_chars.saturating_add(pasted.chars().count()) > MAX_MESSAGE_CHARS
}

/// `pasted-text.txt`, then `pasted-text-2.txt`, skipping names in use.
pub fn pasted_name(taken: &[String]) -> String {
    let name = |n: usize| match n {
        1 => "pasted-text.txt".to_owned(),
        n => format!("pasted-text-{n}.txt"),
    };
    (1..)
        .map(name)
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_else(|| name(1))
}

/// Characters past the limit of a message, 0 when it fits.
pub fn chars_over(text: &str) -> usize {
    text.chars().count().saturating_sub(MAX_MESSAGE_CHARS)
}

/// Whether the caret (a byte offset) is on the first line.
pub fn on_first_line(text: &str, caret: usize) -> bool {
    !text[..caret.min(text.len())].contains('\n')
}

/// Whether the caret (a byte offset) is on the last line.
pub fn on_last_line(text: &str, caret: usize) -> bool {
    !text[caret.min(text.len())..].contains('\n')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The token with the caret placed where `before` starts, or at the end when empty.
    fn token(text: &str, before: &str) -> Option<Token> {
        let caret = if before.is_empty() {
            text.len()
        } else {
            text.find(before).expect("the marker is in the text")
        };
        token_at(text, caret)
    }

    #[test]
    fn positions_count_utf16_units_not_bytes() {
        let text = "é🦀x";
        assert_eq!(byte_to_utf16(text, 0), 0);
        assert_eq!(byte_to_utf16(text, 2), 1);
        assert_eq!(byte_to_utf16(text, 6), 3);
        assert_eq!(byte_to_utf16(text, text.len()), 4);
        assert_eq!(utf16_to_byte(text, 1), 2);
        assert_eq!(utf16_to_byte(text, 3), 6);
        assert_eq!(utf16_to_byte(text, 4), 7);
        // Inside the pair, and far past the end.
        assert_eq!(utf16_to_byte(text, 2), 2);
        assert_eq!(utf16_to_byte(text, 99), 7);
        assert_eq!(utf16_to_byte("", 3), 0);
    }

    #[test]
    fn a_caret_after_an_emoji_still_finds_the_word() {
        let text = "🦀 @src";
        let caret = utf16_to_byte(text, 7);
        let found = token_at(text, caret).unwrap();
        assert_eq!((found.trigger, found.query.as_str()), (Trigger::At, "src"));
        assert_eq!(&text[found.start..found.end], "@src");
    }

    #[test]
    fn at_must_start_a_word() {
        assert_eq!(token_at("me@example.com", 14), None);
        assert_eq!(token_at("", 0), None);
        let found = token("see @sr", "").unwrap();
        assert_eq!((found.start, found.query.as_str()), (4, "sr"));
        assert_eq!(token("see @", "").unwrap().query, "");
        assert!(token("see @src and more", " and").is_some());
        assert_eq!(token("see @src and more", " more"), None);
        // A new line starts a word too.
        assert!(token("a\n@b", "").is_some());
    }

    #[test]
    fn the_word_after_the_caret_is_replaced_too() {
        let text = "open @src/ma|in.rs now";
        let caret = text.find('|').unwrap();
        let text = text.replace('|', "");
        let found = token_at(&text, caret).unwrap();
        assert_eq!(found.query, "src/ma");
        assert_eq!(&text[found.start..found.end], "@src/main.rs");
    }

    #[test]
    fn slash_only_works_at_the_start() {
        let found = token("/pl", "").unwrap();
        assert_eq!(
            (found.trigger, found.query.as_str()),
            (Trigger::Slash, "pl")
        );
        assert_eq!(token("/", "").unwrap().query, "");
        assert_eq!(token("say /pl", ""), None);
        assert_eq!(token(" /pl", ""), None);
        assert_eq!(token("/plan now", " now").unwrap().query, "plan");
    }

    #[test]
    fn quoted_paths_may_hold_spaces() {
        let found = token("read @\"my fi", "").unwrap();
        assert_eq!(found.query, "my fi");
        assert_eq!(found.start, 5);
        let closed = token("read @\"my file\" now", "\" now").unwrap();
        assert_eq!(closed.query, "my file");
        assert_eq!(closed.end, "read @\"my file\"".len());
        // Past the closing quote it is plain text again.
        assert_eq!(token("read @\"my file\" now", ""), None);
        // A quote that does not start a word is not a mention.
        assert_eq!(token("a@\"b c", ""), None);
        assert_eq!(token("@\"a\nb", ""), None);
    }

    #[test]
    fn carets_off_a_boundary_find_nothing() {
        assert_eq!(token_at("é@a", 1), None);
        assert_eq!(token_at("@a", 9), None);
    }

    #[test]
    fn mentions_are_quoted_only_when_needed() {
        assert_eq!(mention("src/main.rs"), "@src/main.rs");
        assert_eq!(mention("my notes.md"), "@\"my notes.md\"");
        assert_eq!(mention("a\"b c"), "@\"ab c\"");
        assert_eq!(mention("été/🦀.rs"), "@été/🦀.rs");
    }

    #[test]
    fn completing_adds_one_space_and_puts_the_caret_after_it() {
        let text = "read @sr now";
        let found = token(text, " now").unwrap();
        let (done, caret) = complete(text, &found, "@src/main.rs");
        assert_eq!(done, "read @src/main.rs now");
        assert_eq!(&done[..caret], "read @src/main.rs ");

        let text = "read @sr";
        let found = token(text, "").unwrap();
        let (done, caret) = complete(text, &found, "@a");
        assert_eq!((done.as_str(), caret), ("read @a ", 8));

        let text = "/c";
        let found = token(text, "").unwrap();
        assert_eq!(complete(text, &found, "/compact").0, "/compact ");
    }

    #[test]
    fn long_pastes_become_files_exactly_at_the_limit() {
        let at = "a".repeat(LONG_PASTE_BYTES);
        let under = "a".repeat(LONG_PASTE_BYTES - 1);
        assert!(paste_as_file(&at, 0, false));
        assert!(!paste_as_file(&under, 0, false));
        // The limit is in bytes: 16384 two-byte characters are 32 KiB.
        assert!(paste_as_file(&"é".repeat(LONG_PASTE_BYTES / 2), 0, false));
        assert!(!paste_as_file(
            &"é".repeat(LONG_PASTE_BYTES / 2 - 1),
            0,
            false
        ));
        // The explicit request wins.
        assert!(!paste_as_file(&at, 0, true));
        assert!(!paste_as_file("", 0, false));
    }

    #[test]
    fn a_paste_that_would_pass_the_message_limit_becomes_a_file() {
        assert!(!paste_as_file("ab", MAX_MESSAGE_CHARS - 2, false));
        assert!(paste_as_file("abc", MAX_MESSAGE_CHARS - 2, false));
        assert!(paste_as_file("a", usize::MAX, false));
    }

    #[test]
    fn pasted_files_get_free_names() {
        assert_eq!(pasted_name(&[]), "pasted-text.txt");
        let taken = vec!["pasted-text.txt".to_owned(), "pasted-text-3.txt".to_owned()];
        assert_eq!(pasted_name(&taken), "pasted-text-2.txt");
    }

    #[test]
    fn the_limit_counts_characters() {
        assert_eq!(chars_over(""), 0);
        assert_eq!(chars_over(&"🦀".repeat(MAX_MESSAGE_CHARS)), 0);
        assert_eq!(chars_over(&"🦀".repeat(MAX_MESSAGE_CHARS + 1)), 1);
    }

    #[test]
    fn lines_are_found_around_the_caret() {
        let text = "a\nb\nc";
        assert!(on_first_line(text, 1));
        assert!(!on_first_line(text, 2));
        assert!(on_last_line(text, 4));
        assert!(!on_last_line(text, 2));
        assert!(on_first_line("", 0) && on_last_line("", 0));
        assert!(on_last_line(text, 99));
    }
}

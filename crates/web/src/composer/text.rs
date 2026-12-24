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
    /// `/`, a command.
    Slash,
    /// `$`, a skill.
    Dollar,
    /// `#`, a pull request.
    Hash,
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
    /// Nothing comes before it in the message, which is where agents read their commands.
    pub first: bool,
}

fn is_word_break(c: char) -> bool {
    c.is_whitespace()
}

/// The `@`, `/`, `$` or `#` word the caret (a byte offset) is in or right after.
///
/// The sign must start a word, so an address such as `me@example.com` is left alone, and so
/// are `/usr/bin`, `$5` and `a.rs:12`. `@"` opens a quoted path that may hold spaces until
/// the closing quote.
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
            first: before[..open].trim().is_empty(),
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
    let (whole, typed) = (&text[start..end], &text[start..caret]);
    let trigger = match typed.chars().next()? {
        '@' if !names_a_line(typed) => Trigger::At,
        // A second slash makes it a path.
        '/' if !whole[1..].contains(['/', '\\']) => Trigger::Slash,
        '$' if !whole[1..].starts_with(|c: char| c.is_ascii_digit()) => Trigger::Dollar,
        '#' if !whole[1..].contains('#') => Trigger::Hash,
        _ => return None,
    };
    Some(Token {
        trigger,
        start,
        end,
        query: typed[1..].to_owned(),
        first: text[..start].trim().is_empty(),
    })
}

/// `@a.rs:12` and `@a.rs:3-9` are finished: there is no file left to look for.
fn names_a_line(word: &str) -> bool {
    word.rsplit_once(':').is_some_and(|(path, lines)| {
        path.len() > 1
            && lines.starts_with(|c: char| c.is_ascii_digit())
            && lines.chars().all(|c| c.is_ascii_digit() || c == '-')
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
    fn a_slash_word_is_a_command_and_says_whether_it_comes_first() {
        let found = token("/pl", "").unwrap();
        assert_eq!(
            (found.trigger, found.query.as_str(), found.first),
            (Trigger::Slash, "pl", true)
        );
        assert_eq!(token("/", "").unwrap().query, "");
        assert!(!token("say /pl", "").unwrap().first);
        // Sending trims the message, so blanks before it change nothing.
        assert!(token(" \n/pl", "").unwrap().first);
        assert_eq!(token("/plan now", " now").unwrap().query, "plan");
        // A path is not a command, wherever the caret is.
        assert_eq!(token("/usr/bin", ""), None);
        assert_eq!(token("/usr/bin", "/bin"), None);
        assert_eq!(token("a/b", ""), None);
    }

    #[test]
    fn skills_and_pull_requests_have_their_signs() {
        let kind = |text: &str| token(text, "").map(|found| (found.trigger, found.query));
        assert_eq!(kind("use $rev"), Some((Trigger::Dollar, "rev".into())));
        assert_eq!(kind("$"), Some((Trigger::Dollar, String::new())));
        assert_eq!(kind("see #12"), Some((Trigger::Hash, "12".into())));
        for text in ["$5", "$10k", "$20/month", "US$a", "##", "## a", "a#1"] {
            assert_eq!(kind(text), None, "{text}");
        }
    }

    #[test]
    fn a_path_with_its_lines_is_finished() {
        assert_eq!(token("@a.rs:12", ""), None);
        assert_eq!(token("@a.rs:3-9", ""), None);
        assert!(token("@a.rs:", "").is_some());
        assert!(token("@:3", "").is_some());
        assert!(token("@a:b", "").is_some());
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
    fn a_completed_word_is_followed_by_one_space() {
        assert_eq!(insertion(" now", "@src/main.rs"), "@src/main.rs");
        assert_eq!(insertion("", "@a"), "@a ");
        assert_eq!(insertion("\nb", "@a"), "@a");
        assert_eq!(insertion("é", "@a"), "@a ");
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

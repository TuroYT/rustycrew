//! Cutting and cleaning text for display.

/// At most `max` characters.
pub(super) fn cut(text: &str, max: usize) -> &str {
    text.char_indices()
        .nth(max)
        .map_or(text, |(end, _)| &text[..end])
}

/// Whitespace runs become single spaces. Longer texts end with an ellipsis.
pub(super) fn one_line(text: &str, max: usize) -> String {
    // Enough words to fill the line: the input may be a whole file.
    let start = cut(text.trim_start(), max.saturating_mul(4));
    let line = start.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max && start.len() == text.trim_start().len() {
        return line;
    }
    format!("{}…", cut(&line, max.saturating_sub(1)))
}

/// Without control characters and terminal escape sequences, but with its line breaks.
pub(super) fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(char) = chars.next() {
        if char == '\u{1b}' {
            // A sequence ends with its first letter: `ESC [ 1 ; 31 m`.
            chars.by_ref().find(char::is_ascii_alphabetic);
        } else if !char.is_control() || char == '\n' {
            plain.push(char);
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_on_characters() {
        assert_eq!(cut("", 0), "");
        assert_eq!(cut("éa", 0), "");
        assert_eq!(cut("éa", 1), "é");
        assert_eq!(cut("éa", 2), "éa");
        assert_eq!(cut("🦀🦀", 1), "🦀");
    }

    #[test]
    fn joins_lines() {
        assert_eq!(one_line("", 5), "");
        assert_eq!(one_line("  a \n\t b ", 5), "a b");
        assert_eq!(one_line("ééééé", 5), "ééééé");
        assert_eq!(one_line("éééééé", 5), "éééé…");
        // Mostly spaces: the visible part is short, but something was left out.
        assert_eq!(one_line(&format!("a{}b", " ".repeat(100)), 5), "a…");
    }

    #[test]
    fn strips_escapes() {
        assert_eq!(plain("\u{1b}[1;31mred\u{1b}[0m\u{7}é\n"), "redé\n");
        assert_eq!(plain("\u{1b}["), "");
    }
}

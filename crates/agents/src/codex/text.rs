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

/// Without control characters and terminal escape sequences.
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

/// `text` if it fits in `max` bytes, else its beginning and end around a mark, cut
/// between characters. The second value tells whether anything was left out.
pub(super) fn cut_middle(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_owned(), false);
    }
    let keep = max / 2;
    let mut head = keep.min(text.len());
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = text.len().saturating_sub(keep);
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    let left_out = tail.saturating_sub(head);
    let mark = format!("\n… {left_out} bytes left out …\n");
    (format!("{}{mark}{}", &text[..head], &text[tail..]), true)
}

/// The script of `bash -lc '…'` or `pwsh -Command '…'`, which is what the user wants to
/// read. Anything else, or a script too tangled to unquote safely, is returned as it is.
pub(super) fn inner_command(command: &str) -> &str {
    let command = command.trim();
    let Some((program, rest)) = first_word(command) else {
        return command;
    };
    let shell = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let flags: &[&str] = match shell.strip_suffix(".exe").unwrap_or(shell) {
        "bash" | "sh" | "zsh" | "dash" | "fish" => &["-lc ", "-c ", "-ic ", "-l -c "],
        "pwsh" | "powershell" => &["-Command ", "-NoProfile -Command ", "-c "],
        _ => return command,
    };
    let rest = rest.trim_start();
    let script = flags.iter().find_map(|flag| rest.strip_prefix(flag));
    script
        .and_then(|script| unquote(script.trim()))
        .filter(|script| !script.trim().is_empty())
        .unwrap_or(command)
}

/// A program, which may stand in quotes for the spaces in its folder, and what follows.
fn first_word(command: &str) -> Option<(&str, &str)> {
    for quote in ['"', '\''] {
        if let Some(quoted) = command.strip_prefix(quote) {
            return quoted.split_once(quote);
        }
    }
    command.split_once(char::is_whitespace)
}

fn unquote(text: &str) -> Option<&str> {
    let single = text
        .strip_prefix('\'')
        .and_then(|text| text.strip_suffix('\''));
    let double = text
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'));
    match (single, double) {
        (Some(inner), _) if !inner.contains('\'') => Some(inner),
        (_, Some(inner)) if !inner.contains(['"', '\\']) => Some(inner),
        _ => None,
    }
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
    }

    #[test]
    fn joins_lines() {
        assert_eq!(one_line("", 5), "");
        assert_eq!(one_line("  a \n\t b ", 5), "a b");
        assert_eq!(one_line("ééééé", 5), "ééééé");
        assert_eq!(one_line("éééééé", 5), "éééé…");
        assert_eq!(one_line(&format!("a{}b", " ".repeat(100)), 5), "a…");
    }

    #[test]
    fn strips_escapes() {
        assert_eq!(plain("\u{1b}[1;31mred\u{1b}[0m\u{7}é\n"), "redé\n");
        assert_eq!(plain("\u{1b}["), "");
    }

    #[test]
    fn the_middle_is_left_out_between_characters() {
        assert_eq!(cut_middle("", 4), (String::new(), false));
        assert_eq!(cut_middle("abcd", 4), ("abcd".to_owned(), false));
        let (text, cut) = cut_middle("abcdefgh", 4);
        assert!(
            cut && text.starts_with("ab") && text.ends_with("gh"),
            "{text}"
        );
        assert!(text.contains("4 bytes left out"), "{text}");
        // Every cut that lands inside a two-byte character moves to its edge.
        for max in 1..14 {
            let (text, cut) = cut_middle(&"é".repeat(10), max);
            assert_eq!(cut, max < 20, "{max}");
            assert!(text.chars().all(|c| c != '\u{fffd}'), "{text}");
        }
        let (text, _) = cut_middle("aé😀éb", 5);
        assert!(text.starts_with('a') && text.ends_with('b'), "{text}");
    }

    #[test]
    fn shell_wrappers_are_removed() {
        for (command, expected) in [
            ("bash -lc 'ls -la'", "ls -la"),
            ("/usr/bin/zsh -lc \"cargo test\"", "cargo test"),
            ("sh -c 'echo é'", "echo é"),
            (r"powershell.exe -Command 'dir C:\x'", r"dir C:\x"),
            (
                r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoProfile -Command 'git status'"#,
                "git status",
            ),
            ("'/opt/a b/bash' -lc 'ls'", "ls"),
            ("\"unclosed -lc 'ls'", "\"unclosed -lc 'ls'"),
            // Quotes inside would make the unwrapped text wrong.
            ("bash -lc 'echo '\\''x'\\'''", "bash -lc 'echo '\\''x'\\'''"),
            ("bash -lc \"echo \\\"x\\\"\"", "bash -lc \"echo \\\"x\\\"\""),
            ("bash -lc ''", "bash -lc ''"),
            ("python -c 'print(1)'", "python -c 'print(1)'"),
            ("ls", "ls"),
            ("", ""),
            ("  bash -lc 'a'  ", "a"),
        ] {
            assert_eq!(inner_command(command), expected, "{command}");
        }
    }
}

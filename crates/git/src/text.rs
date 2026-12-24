//! Text helpers: messages for people, reference names, slugs.

use unicode_normalization::UnicodeNormalization;

const MESSAGE_LIMIT: usize = 4_000;
const SLUG_LIMIT: usize = 40;

/// Turns free text into a valid, short branch name part: `Fix the login!` to `fix-the-login`.
///
/// Text without any Latin letter or digit gives `task`.
pub fn slug(text: &str) -> String {
    let mut slug = String::new();
    for word in text
        .nfkd()
        .filter(|c| !is_dropped(*c))
        .collect::<String>()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        if slug.is_empty() {
            // ASCII only, so any byte is a boundary.
            slug.push_str(&word[..word.len().min(SLUG_LIMIT)]);
        } else if slug.len() + 1 + word.len() <= SLUG_LIMIT {
            slug.push('-');
            slug.push_str(word);
        } else {
            break;
        }
    }
    if slug.is_empty() {
        return "task".into();
    }
    slug.make_ascii_lowercase();
    slug
}

/// Accents split off by the decomposition, and apostrophes: `don't` reads better as `dont`.
fn is_dropped(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\'' | '’')
}

/// The longest prefix of at most `max` bytes that ends on a character boundary.
pub(crate) fn cut(text: &str, max: usize) -> &str {
    &text[..text.floor_char_boundary(max)]
}

/// Removes user names, passwords and tokens from every URL in `text`.
pub(crate) fn redact(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("://") {
        let (before, after) = rest.split_at(start + 3);
        clean.push_str(before);
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '<' | '>'))
            .unwrap_or(after.len());
        rest = &after[credentials(&after[..end])..];
    }
    clean.push_str(rest);
    clean
}

/// Length of the `user:password@` part of what follows `://`.
fn credentials(url: &str) -> usize {
    let authority = &url[..url.find(['/', '?', '#']).unwrap_or(url.len())];
    if let Some(at) = authority.rfind('@') {
        return at + 1;
    }
    // `user:pa/ss@host`: what looks like a port is the start of a badly escaped password.
    let odd_port = !authority.starts_with('[')
        && authority
            .split_once(':')
            .is_some_and(|(_, port)| !port.bytes().all(|b| b.is_ascii_digit()));
    if odd_port {
        return url.rfind('@').map_or(0, |at| at + 1);
    }
    0
}

/// The part of an error output worth showing: no hints, no progress, no `fatal:` prefix.
/// The end is kept when it is long, because that is where hooks and git say what failed.
pub(crate) fn useful(output: &str) -> String {
    let lines: Vec<_> = output
        .lines()
        // Progress lines overwrite themselves with carriage returns.
        .map(|line| line.trim_end().rsplit('\r').next().unwrap_or_default())
        .filter(|line| !line.trim().is_empty() && !line.starts_with("hint:"))
        .filter(|line| !is_progress(line))
        .map(|line| {
            ["fatal: ", "error: "]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix))
                .unwrap_or(line)
        })
        .collect();
    let text = lines.join("\n");
    let start = text.ceil_char_boundary(text.len().saturating_sub(MESSAGE_LIMIT));
    text[start..].to_owned()
}

/// A line git prints to show how far a transfer is, which tells nothing about a failure.
fn is_progress(line: &str) -> bool {
    const STAGES: &[&str] = &[
        "Enumerating objects",
        "Counting objects",
        "Compressing objects",
        "Writing objects",
        "Receiving objects",
        "Resolving deltas",
        "Unpacking objects",
        "Delta compression using",
        "Total ",
        "Cloning into",
    ];
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    STAGES.iter().any(|stage| line.starts_with(stage))
}

/// Writes any bytes with letters, digits, `-` and `_`, and `%XX` for the rest. Always a
/// valid reference component, and two different inputs never give the same output.
pub(crate) fn encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') {
            text.push(char::from(byte));
        } else {
            // Writing to a string cannot fail.
            let _ = write!(text, "%{byte:02X}");
        }
    }
    text
}

/// Reads [`encode`]'s output back. `None` when it is not valid.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        rest = tail;
        if *first != b'%' {
            bytes.push(*first);
            continue;
        }
        let (code, tail) = rest.split_at_checked(2)?;
        bytes.push(u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok()?);
        rest = tail;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        for (text, expected) in [
            ("Fix the login!", "fix-the-login"),
            ("", "task"),
            ("  --  ", "task"),
            ("日本語", "task"),
            ("Corrige l'été à Nîmes", "corrige-lete-a-nimes"),
            ("don’t .lock @{-1} ..", "dont-lock-1"),
            ("-x", "x"),
        ] {
            assert_eq!(slug(text), expected, "{text:?}");
        }
        assert_eq!(slug(&"a".repeat(41)), "a".repeat(40));
        // 36 + 1 + 3 is the limit, one more letter is not.
        let word = "b".repeat(36);
        assert_eq!(slug(&format!("{word} abc x")), format!("{word}-abc"));
        assert_eq!(slug(&format!("{word} abcd")), word);
    }

    #[test]
    fn credentials_are_removed() {
        for (text, expected) in [
            ("", ""),
            ("https://github.com/a/b", "https://github.com/a/b"),
            (
                "to 'https://me:s3cret@h.com/a.git/'",
                "to 'https://h.com/a.git/'",
            ),
            (
                "https://tok@h.com http://a:b@c:80/",
                "https://h.com http://c:80/",
            ),
            ("https://u:p@ss@h.com/x", "https://h.com/x"),
            ("https://u:pa/ss@h.com/x", "https://h.com/x"),
            (
                "https://h.com:8080/@scope/p@1",
                "https://h.com:8080/@scope/p@1",
            ),
            ("https://[::1]/a@b", "https://[::1]/a@b"),
            ("é://é:é@é", "é://é"),
            ("git@h.com:a/b.git", "git@h.com:a/b.git"),
            ("https://", "https://"),
        ] {
            assert_eq!(redact(text), expected);
        }
    }

    #[test]
    fn useful_keeps_the_end_on_a_char_boundary() {
        assert_eq!(
            useful("Receiving 1%\rReceiving 2%\rdone\nhint: x\nfatal: no\n\n"),
            "done\nno"
        );
        let long = format!("é{}", "x".repeat(MESSAGE_LIMIT - 1));
        assert_eq!(useful(&long), "x".repeat(MESSAGE_LIMIT - 1));
        // What a push prints around its refusal is not part of the reason.
        let push = "Enumerating objects: 5, done.\nWriting objects: 100% (3/3), done.\n\
                    remote: Total 3 (delta 0)\nremote: error: GH006: Protected branch\n\
                    ! [remote rejected] main -> main\n";
        assert_eq!(
            useful(push),
            "remote: error: GH006: Protected branch\n! [remote rejected] main -> main"
        );
        let exact = format!("é{}", "x".repeat(MESSAGE_LIMIT - 2));
        assert_eq!(useful(&exact), exact);
    }

    #[test]
    fn encoding_is_reversible_and_never_ambiguous() {
        for bytes in [
            &b"turn 1.lock"[..],
            b"..",
            b"a%20b",
            b"\xff\n/",
            b"",
            b"ok-_9",
        ] {
            let text = encode(bytes);
            assert!(!text.contains(['.', '/', ' ']));
            assert_eq!(decode(&text).as_deref(), Some(bytes));
        }
        assert_eq!(decode("%2"), None);
        assert_eq!(decode("%zz"), None);
    }

    #[test]
    fn cut_stops_before_a_split_char() {
        assert_eq!(cut("aé", 2), "a");
        assert_eq!(cut("aé", 3), "aé");
        assert_eq!(cut("", 5), "");
    }
}

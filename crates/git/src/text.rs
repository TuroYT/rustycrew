//! Text helpers: messages for people, reference names, slugs.

use rustycrew_platform::path::is_plain_name;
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
    // It becomes a folder, and Windows keeps a few names such as `aux` for itself.
    match is_plain_name(&slug) {
        true => slug,
        false => format!("task-{slug}"),
    }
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
///
/// Passwords that should have been escaped are common, so doubtful text goes too.
pub fn redact(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("://") {
        let (before, after) = rest.split_at(start + 3);
        clean.push_str(before);
        rest = &after[credentials_in_text(after)..];
    }
    clean.push_str(rest);
    clean
}

/// [`redact`] for a text that is one address and nothing else: spaces and quotes in it are
/// part of the address.
pub fn redact_url(url: &str) -> String {
    let scheme = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.');
    match url.split_once("://") {
        Some((name, rest)) if name.chars().all(scheme) => {
            format!("{name}://{}", redact(&rest[credentials(rest)..]))
        }
        _ => redact(url),
    }
}

/// Length of the credentials at the start of what follows a `://`, when more text may
/// come after the address.
fn credentials_in_text(after: &str) -> usize {
    let line = &after[..after.find(['\n', '\r']).unwrap_or(after.len())];
    let mut cut = 0;
    loop {
        let rest = &line[cut..];
        let word = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
        cut += credentials(word);
        // A password with a space in it goes on in the next words.
        match line[cut..].find('@') {
            Some(at) if !is_host(authority(&line[cut..])) => cut += at + 1,
            _ => return cut,
        }
    }
}

/// Length of the `user:password@` part of what follows `://` in an address.
fn credentials(url: &str) -> usize {
    let authority = authority(url);
    match url.rfind('@') {
        // With credentials, a later `@` may still belong to the password: `u:p@ss/w@host`.
        Some(at) if authority.contains('@') || !is_host(authority) => at + 1,
        _ => 0,
    }
}

fn authority(url: &str) -> &str {
    let end = |c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#');
    &url[..url.find(end).unwrap_or(url.len())]
}

/// Whether this is a host and its port, and not a user and the start of a password that
/// holds a `/`. A name without a dot followed by digits can be both, and counts as a user.
fn is_host(authority: &str) -> bool {
    if authority.starts_with('[') {
        return true;
    }
    authority.split_once(':').is_none_or(|(name, port)| {
        // The quote or the comma after an address in a sentence.
        let port = port.trim_end_matches(|c: char| !c.is_alphanumeric());
        name.contains('.') && port.bytes().all(|byte| byte.is_ascii_digit())
    })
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
        assert_eq!(slug("Aux!"), "task-aux");
        assert_eq!(slug("aux files"), "aux-files");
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
            // Passwords that should have been escaped.
            ("https://me:p'w@h.com/x.git", "https://h.com/x.git"),
            ("'https://me:p@a'w@h.com/x.git'", "'https://h.com/x.git'"),
            ("https://me:12/34@h.com/x.git", "https://h.com/x.git"),
            ("https://me@corp.com:12/34@h.com/x", "https://h.com/x"),
            ("https://u:p@ss/word@h.com/x", "https://h.com/x"),
            ("https://u:p#a?b@h.com/x", "https://h.com/x"),
            ("on https://me:p w/x@h.com/x now", "on https://h.com/x now"),
            ("https://me:'@h.com/x", "https://h.com/x"),
            // What follows an address is not part of it.
            (
                "https://h.com: refused for a@b",
                "https://h.com: refused for a@b",
            ),
            (
                "'https://h.com:80', ask a@b\nhttps://t@h.com\na@b",
                "'https://h.com:80', ask a@b\nhttps://h.com\na@b",
            ),
            ("https://me:pw\na@b", "https://me:pw\na@b"),
            ("http://localhost:80/x", "http://localhost:80/x"),
        ] {
            assert_eq!(redact(text), expected);
            assert_eq!(redact(expected), expected, "stable");
        }
    }

    #[test]
    fn an_address_alone_is_cleaned_whole() {
        for (url, expected) in [
            ("https://u:p w@x y'@h.com/a.git", "https://h.com/a.git"),
            ("https://u:p\n@h.com/a.git", "https://h.com/a.git"),
            ("https://h.com/a@b", "https://h.com/a@b"),
            ("git@h.com:a/b.git", "git@h.com:a/b.git"),
            ("see https://u:p@h.com, a@b", "see https://h.com, a@b"),
            ("https://", "https://"),
            ("", ""),
        ] {
            assert_eq!(redact_url(url), expected);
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

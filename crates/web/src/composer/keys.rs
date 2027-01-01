//! Finds API keys, tokens and private keys in a message, before it is sent.
//!
//! It looks for the beginnings that providers give their keys, and for `NAME=value` where the name
//! says that the value is a secret. Examples such as `sk-ant-xxxx` are left alone. It cannot find
//! everything: a password in a sentence looks like any other word.

use std::ops::Range;

/// What a key starts with, and the least that follows.
const BEGINNINGS: &[(&str, usize)] = &[
    ("sk-ant-", 20),
    ("sk-proj-", 20),
    ("sk-svcacct-", 20),
    ("sk-or-v1-", 20),
    ("sk_live_", 16),
    ("sk_test_", 16),
    ("rk_live_", 16),
    ("rk_test_", 16),
    ("whsec_", 20),
    ("ghp_", 30),
    ("gho_", 30),
    ("ghu_", 30),
    ("ghs_", 30),
    ("ghr_", 30),
    ("github_pat_", 30),
    ("glpat-", 20),
    ("xoxa-", 20),
    ("xoxb-", 20),
    ("xoxe-", 20),
    ("xoxp-", 20),
    ("xoxr-", 20),
    ("xoxs-", 20),
    ("xapp-", 20),
    ("AIza", 35),
    ("npm_", 30),
    ("pypi-", 40),
    ("hf_", 30),
    ("gsk_", 30),
    ("xai-", 30),
    ("dop_v1_", 40),
    ("shpat_", 30),
    ("lin_api_", 30),
];
/// Ends of names whose value is a secret, in lower case.
const SECRET_NAMES: &[&str] = &[
    "apikey", "_key", "-key", "token", "secret", "password", "passwd",
];
/// Shortest value of such a name: shorter ones are too often something else.
const SHORTEST_VALUE: usize = 20;
const LONGEST_NAME: usize = 64;

/// The keys of a text, each once, in the order they come.
pub fn found(text: &str) -> Vec<String> {
    let mut places = private_keys(text);
    places.extend(by_beginning(text));
    places.extend(by_name(text));
    // The longest of those that start together comes first, and hides what it covers.
    places.sort_by_key(|place| (place.start, std::cmp::Reverse(place.end)));
    let mut keys: Vec<String> = Vec::new();
    let mut end = 0;
    for place in places {
        if place.start < end {
            continue;
        }
        end = place.end;
        let key = &text[place];
        if !keys.iter().any(|known| known == key) {
            keys.push(key.to_owned());
        }
    }
    keys
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

/// How many bytes at the start of `bytes` are of this kind. The kinds are ASCII only, so that
/// what they end at is the boundary of a character.
fn run(bytes: &[u8], of_kind: impl Fn(u8) -> bool) -> usize {
    bytes
        .iter()
        .position(|byte| !of_kind(*byte))
        .unwrap_or(bytes.len())
}

/// Not `xxxxxxxx`, `your-key-here` or `...`.
fn is_random(text: &str) -> bool {
    let mut seen = [false; 128];
    for byte in text.bytes().filter(u8::is_ascii) {
        seen[usize::from(byte)] = true;
    }
    seen.iter().filter(|seen| **seen).count() >= 8 && text.bytes().any(|b| b.is_ascii_digit())
}

fn by_beginning(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut places = Vec::new();
    for at in 0..bytes.len() {
        if !bytes[at].is_ascii_alphabetic() || (at > 0 && is_word(bytes[at - 1])) {
            continue;
        }
        if let Some(length) = length_of_key(&text[at..]) {
            places.push(at..at + length);
        }
    }
    places
}

/// How long the key is that this text starts with.
fn length_of_key(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    for (beginning, least) in BEGINNINGS {
        if text.starts_with(beginning) {
            let length = beginning.len() + run(&bytes[beginning.len()..], is_word);
            let body = &text[beginning.len()..length];
            return (body.len() >= *least && is_random(body)).then_some(length);
        }
    }
    let length = run(bytes, is_word);
    let word = &text[..length];
    // OpenAI's old keys, and those of providers that took over the form.
    if let Some(body) = word.strip_prefix("sk-") {
        let plain = body.bytes().all(|byte| byte.is_ascii_alphanumeric());
        return (plain && body.len() >= 32 && is_random(body)).then_some(length);
    }
    // AWS.
    if word.starts_with("AKIA") || word.starts_with("ASIA") {
        let plain = |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit();
        return (length == 20 && word.bytes().all(plain) && is_random(word)).then_some(length);
    }
    let length = run(bytes, |byte| is_word(byte) || byte == b'.');
    let word = text[..length].trim_end_matches('.');
    // SendGrid, and signed web tokens.
    let parts = word.split('.').count();
    let dotted = match &word.as_bytes()[..word.len().min(3)] {
        b"SG." => parts == 3 && word.len() >= 40,
        b"eyJ" => parts == 3 && word.len() >= 60 && word.split('.').all(|part| part.len() >= 16),
        _ => false,
    };
    (dotted && is_random(word)).then_some(word.len())
}

/// Blocks of private keys, also one whose end was not copied. The lines may be gone, as in the
/// value of a variable, or written `\n`, as in JSON: only the dashes say where the parts are.
fn private_keys(text: &str) -> Vec<Range<usize>> {
    const BEGIN: &str = "-----BEGIN ";
    const END: &str = "-----END ";
    // not translated
    const KIND: &str = "PRIVATE KEY";
    const DASHES: &str = "-----";
    let rest = |from: usize| text.get(from..).unwrap_or_default();
    let mut places = Vec::new();
    let mut from = 0;
    while let Some(start) = rest(from).find(BEGIN).map(|at| from + at) {
        from = start + BEGIN.len();
        let Some((kind, _)) = rest(from).split_once(DASHES) else {
            break;
        };
        // PGP says `PRIVATE KEY BLOCK`.
        let is_private = kind.trim_end_matches(" BLOCK").ends_with(KIND);
        if !is_private || kind.contains('\n') {
            continue;
        }
        let body = from + kind.len() + DASHES.len();
        let (body_end, end) = match rest(body).find(END) {
            Some(at) => {
                let label = body + at + END.len();
                let close = rest(label).find(DASHES);
                let end = close.map_or(text.len(), |close| label + close + DASHES.len());
                (body + at, end)
            }
            None => (text.len(), text.len()),
        };
        // Somebody who writes about keys has words there.
        if text.get(body..body_end).is_some_and(has_key_data) {
            places.push(start..end);
            from = end;
        } else {
            from = body;
        }
    }
    places
}

/// Whether there is a piece of base64 that is longer than words are.
fn has_key_data(body: &str) -> bool {
    let is_data = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=');
    body.as_bytes()
        .split(|byte| !is_data(byte))
        .any(|piece| piece.len() >= 20)
}

/// The values of `API_KEY=…`, `"api_key": "…"` and the like.
fn by_name(text: &str) -> Vec<Range<usize>> {
    const AROUND: [char; 4] = [' ', '"', '\'', '`'];
    let signs = text.match_indices(['=', ':']).map(|(at, _)| at);
    signs
        .filter_map(|at| {
            let head = text[..at].trim_end_matches(AROUND);
            let name = head
                .bytes()
                .rev()
                .take(LONGEST_NAME)
                .position(|b| !is_word(b));
            let name = &head[head.len() - name.unwrap_or(head.len().min(LONGEST_NAME))..];
            let name = name.to_ascii_lowercase();
            let is_secret = SECRET_NAMES.iter().any(|end| name.ends_with(end));
            if !is_secret || name.contains("public") {
                return None;
            }
            let value = text[at + 1..].trim_start_matches(AROUND);
            let start = text.len() - value.len();
            let length = run(value.as_bytes(), |byte| {
                byte.is_ascii_graphic() && !matches!(byte, b'"' | b'\'' | b'`' | b',' | b';')
            });
            let value = &value[..length];
            // A variable, a template, a path or a call is not the secret itself.
            let is_elsewhere = value.starts_with(['$', '<', '{', '/', '~', '.', '='])
                || value.contains(['(', '[', '<'])
                || value.contains("://");
            let letters = value.bytes().any(|byte| byte.is_ascii_alphabetic());
            let digits = value.bytes().filter(u8::is_ascii_digit).count();
            (!is_elsewhere
                && length >= SHORTEST_VALUE
                && letters
                && digits >= 3
                && is_random(value))
            .then_some(start..start + length)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters and digits that look drawn, made here so that no scanner takes this file for a leak.
    fn body(length: usize) -> String {
        "a1B2c3D4e5F6g7H8i9J0"
            .chars()
            .cycle()
            .take(length)
            .collect()
    }

    fn one(key: &str) {
        for text in [
            key.to_owned(),
            format!("Use {key} please"),
            format!("é{key}é"),
            format!("（{key}）"),
            format!("\"{key}\"."),
            format!("line\n{key}\nline"),
        ] {
            assert_eq!(found(&text), [key], "{text}");
        }
    }

    #[test]
    fn keys_are_known_by_their_beginning() {
        for (beginning, least) in BEGINNINGS {
            one(&format!("{beginning}{}", body(*least)));
            let short = format!("{beginning}{}", body(least - 1));
            assert!(found(&short).is_empty(), "{short}");
        }
        one(&format!("sk-{}", body(32)));
        assert!(found(&format!("sk-{}", body(31))).is_empty());
        one(&format!("AKIA{}", body(16).to_uppercase()));
        for length in [15, 17] {
            let wrong = format!("AKIA{}", body(length).to_uppercase());
            assert!(found(&wrong).is_empty(), "{wrong}");
        }
        one(&format!("SG.{}.{}", body(22), body(43)));
        one(&format!("eyJ{}.eyJ{}.{}", body(20), body(30), body(43)));
        assert!(found(&format!("eyJ{}.eyJ{}", body(20), body(60))).is_empty());
    }

    #[test]
    fn examples_and_words_are_no_keys() {
        for text in [
            "",
            "é",
            "sk-",
            "sk-ant-",
            "sk-ant-xxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            "sk-ant-api03-...",
            "task-management-for-the-whole-team-2026-and-after",
            "the risk-assessment-of-something-long-enough-1",
            "crates/web/src/composer/keys.rs",
            "3f786850e387550fdab836ed7e6dc881de23001b",
            "https://example.com/a/b?c=0123456789abcdef0123",
        ] {
            assert!(found(text).is_empty(), "{text}");
        }
        // In the middle of a word it is a part of something else.
        assert!(found(&format!("xghp_{}", body(36))).is_empty());
    }

    #[test]
    fn a_name_tells_that_a_value_is_secret() {
        let value = body(20);
        for text in [
            format!("STRIPE_KEY={value}"),
            format!("export MY_TOKEN='{value}'"),
            format!("\"api_key\": \"{value}\","),
            format!("password: {value}"),
            format!("é DB_PASSWORD = {value}é"),
        ] {
            assert_eq!(found(&text), [value.as_str()], "{text}");
        }
        for text in [
            format!("STRIPE_KEY={}", body(19)),
            format!("PUBLIC_KEY={value}"),
            format!("monkey={value}"),
            format!("={value}"),
            format!(":{value}"),
            "API_KEY=".to_owned(),
            "API_KEY=$STRIPE_KEY_0123456789".to_owned(),
            "API_KEY=<your key of 2026 goes here>".to_owned(),
            "token = std::env::var(\"TOKEN_123456\")".to_owned(),
            "primary_key = name_of_the_customer_table".to_owned(),
            "SECRET=/run/secrets/a1b2c3d4e5f6".to_owned(),
        ] {
            assert!(found(&text).is_empty(), "{text}");
        }
        let long = format!("{}_key={value}", "a".repeat(200));
        assert_eq!(found(&long), [value.as_str()]);
    }

    #[test]
    fn a_private_key_is_taken_whole() {
        let key = format!(
            "-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----",
            body(64)
        );
        assert_eq!(found(&format!("é\n{key}\nthen")), [key.as_str()]);
        let cut = format!("-----BEGIN PRIVATE KEY-----\n{}", body(64));
        assert_eq!(found(&cut), [cut.as_str()]);
        for text in [
            "-----BEGIN PRIVATE KEY-----",
            "-----BEGIN ",
            "-----BEGIN PUBLIC KEY-----\nabcdefghijklmnopqrstuvwxyz\n-----END PUBLIC KEY-----",
        ] {
            assert!(found(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_private_key_without_its_lines_is_found_too() {
        let (begin, end) = ("-----BEGIN PRIVATE KEY-----", "-----END PRIVATE KEY-----");
        let data = body(64);
        let flat = format!("{begin} {data} {data} {end}");
        let joined = format!("{begin}{data}{end}");
        let escaped = format!("{begin}\\n{data}\\n{data}\\n{end}");
        for key in [&flat, &joined, &escaped] {
            for text in [
                key.clone(),
                format!("{key} then é some more words"),
                format!("{key}\nthen another line"),
                format!("{{\"private_key\": \"{key}\\n\", \"type\": \"x\"}}"),
                format!("PRIVATE_KEY=\"{key}\""),
                format!("PRIVATE_KEY=\"{key}\"\nOTHER=1"),
            ] {
                assert_eq!(found(&text), [key.as_str()], "{text}");
            }
        }
        let twice = format!("{flat} and {joined}");
        assert_eq!(found(&twice), [flat.as_str(), joined.as_str()]);
        // Cut before or in its end: all that is left is the key.
        for cut in [
            format!("{begin} {data}"),
            format!("{begin}{data}-----END "),
            format!("{begin}{data}-----END PRIVATE KEY--"),
        ] {
            assert_eq!(found(&cut), [cut.as_str()]);
        }
        for text in [
            format!("{begin}{end}"),
            format!("{begin} {end} é"),
            format!("{end} {begin}"),
            format!("{begin} is the first line of such a file, é"),
            "-----BEGIN PRIVATE KEY".to_owned(),
            "-----BEGIN é-----END ".to_owned(),
        ] {
            assert!(found(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_pgp_key_is_found_too() {
        let data = body(64);
        let block = |kind: &str, line: &str| {
            format!(
                "-----BEGIN PGP {kind} KEY BLOCK-----{line}Version: GnuPG v2{line}{line}{data}{line}=aB3d{line}-----END PGP {kind} KEY BLOCK-----"
            )
        };
        for line in ["\n", " ", "\\n"] {
            let key = block("PRIVATE", line);
            for text in [key.clone(), format!("é {key} then more words")] {
                assert_eq!(found(&text), [key.as_str()], "{text}");
            }
            assert!(found(&block("PUBLIC", line)).is_empty());
        }
    }

    #[test]
    fn each_key_comes_once_and_whole() {
        let first = format!("ghp_{}", body(36));
        let second = format!("hf_{}", body(34));
        let text = format!("{first} {second} {first}");
        assert_eq!(found(&text), [first.as_str(), second.as_str()]);
        // By its name and by its beginning: one key.
        assert_eq!(found(&format!("GH_TOKEN={first}")), [first.as_str()]);
    }

    #[test]
    fn what_stands_for_a_key_is_no_key() {
        let key = format!("ghp_{}", body(36));
        let text = format!("GH_TOKEN={key}");
        let path = format!(
            "/home/ada/.local/share/rustycrew/secrets/thr_1/{}",
            body(43)
        );
        let kept = text.replace(&key, &super::super::guard::in_its_place(&path));
        assert!(kept.contains(&path) && !kept.contains(&key));
        assert!(found(&kept).is_empty(), "{kept}");
    }
}

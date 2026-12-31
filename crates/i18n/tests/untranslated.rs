//! Looks through the sources of the clients for text written in one language only.
//!
//! It reads the source as words and signs, without parsing Rust: enough to see whether a
//! string is inside `t!` or `text!`, and whether it reads like something a person sees.
//! A string that does but is not one goes in `allowed.txt`, or gets a comment with
//! `not translated` on its line or the line before. `I18N_ONLY=web/src/ui,desktop` checks
//! a part.

use std::fs;
use std::path::{Path, PathBuf};

/// The crates whose strings reach a screen.
const ROOTS: &[&str] = &[
    "web/src",
    "desktop/src",
    "mobile/src",
    // The words of the contract that the client shows as they are.
    "proto/src/agent.rs",
    "proto/src/import.rs",
    "proto/src/shortcuts",
];

/// Made-up content of the demo, and files whose strings are drawings, grammars or names.
const SKIPPED: &[&str] = &[
    "web/src/demo/",
    "web/src/highlight.rs",
    "web/src/ui/icon.rs",
    "web/src/panel/file_icon.rs",
    "mobile/src/bin/",
    "/tests/",
    "tests.rs",
];

/// Macros whose strings are not read by users, and the two that translate.
const SILENT: &[&str] = &[
    "t",
    "text",
    "tf",
    "plural",
    // The rows of the settings: the macro asks for both languages.
    "entries",
    // The settings of this device, named in both languages where they are listed.
    "choices",
    // The pages of the settings, the same way.
    "sections",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "panic",
    "unreachable",
    "println",
    "eprintln",
    "log",
    "warn",
    "error",
    "info",
    "debug",
    "trace",
    "include_str",
    "include_bytes",
    "cfg",
    "env",
];

/// Attributes of the page whose value is read.
const SPOKEN: &[&str] = &[
    "title",
    "label",
    "placeholder",
    "alt",
    "hint",
    "tooltip",
    "description",
];

/// Attributes of the page whose value is not.
const MUTE: &[&str] = &[
    "class", "id", "d", "style", "type", "name", "rel", "role", "href", "src", "viewBox", "target",
    "for",
];

#[derive(Debug, PartialEq)]
enum Kind {
    Word,
    Sign,
    Text,
}

#[derive(Debug)]
struct Token {
    kind: Kind,
    value: String,
    line: usize,
}

fn tokens(source: &str) -> Vec<Token> {
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    let (mut i, mut line) = (0, 1);
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        let started = line;
        if c == '/' && at(i + 1) == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && at(i + 1) == '*' {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && at(i + 1) == '*' {
                    depth += 1;
                    i += 1;
                } else if chars[i] == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    i += 1;
                }
                line += usize::from(at(i) == '\n');
                i += 1;
                if depth == 0 {
                    break;
                }
            }
            continue;
        }
        // Strings, plain or raw, of text or of bytes.
        let mut quote = i;
        if at(quote) == 'b' || at(quote) == 'c' {
            quote += 1;
        }
        let raw = at(quote) == 'r';
        quote += usize::from(raw);
        let mut hashes = 0;
        while raw && at(quote) == '#' {
            hashes += 1;
            quote += 1;
        }
        if at(quote) == '"' && (start == 0 || !word(at(start - 1))) {
            i = quote + 1;
            let mut value = String::new();
            while i < chars.len() {
                if !raw && chars[i] == '\\' {
                    if at(i + 1) == '\n' {
                        line += 1;
                        i += 2;
                        while at(i).is_whitespace() {
                            line += usize::from(at(i) == '\n');
                            i += 1;
                        }
                    } else {
                        value.push(match at(i + 1) {
                            'n' | 't' | 'r' => ' ',
                            other => other,
                        });
                        i += 2;
                    }
                    continue;
                }
                if chars[i] == '"' && (1..=hashes).all(|n| at(i + n) == '#') {
                    i += 1 + hashes;
                    break;
                }
                line += usize::from(chars[i] == '\n');
                value.push(chars[i]);
                i += 1;
            }
            found.push(Token {
                kind: Kind::Text,
                value,
                line: started,
            });
            continue;
        }
        // A character, as opposed to a lifetime.
        if c == '\'' {
            if at(i + 1) == '\\' {
                i += 3;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                i += 1;
                continue;
            }
            if at(i + 2) == '\'' {
                i += 3;
                continue;
            }
        }
        if word(c) {
            while word(at(i)) {
                i += 1;
            }
            found.push(Token {
                kind: Kind::Word,
                value: chars[start..i].iter().collect(),
                line,
            });
            continue;
        }
        if !c.is_whitespace() {
            found.push(Token {
                kind: Kind::Sign,
                value: c.to_string(),
                line,
            });
        }
        line += usize::from(c == '\n');
        i += 1;
    }
    found
}

/// The text without what `format!` puts in it.
fn outside_braces(text: &str) -> String {
    let mut depth = 0_u32;
    let mut kept = String::new();
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                kept.push(' ');
            }
            c if depth == 0 => kept.push(c),
            _ => {}
        }
    }
    kept
}

fn has_word(text: &str) -> bool {
    text.split(|c: char| !c.is_alphabetic())
        .any(|word| word.chars().count() > 1)
}

/// Whether a string reads like a sentence or a label, wherever it is.
fn reads_like_text(text: &str) -> bool {
    let text = outside_braces(text);
    if !has_word(&text) || text.contains("::") || text.contains("</") {
        return false;
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let plain = |word: &&str| {
        let word = word.trim_matches(['.', ',', ':', ';', '!', '?', '…', '(', ')']);
        word.chars().count() > 1 && word.chars().all(|c| c.is_alphabetic() || c == '\'')
    };
    if words.windows(2).any(|pair| pair.iter().all(plain)) {
        return true;
    }
    // One capitalised word, such as "Cancel": not a type name, a key or a constant.
    let [word] = words.as_slice() else {
        return false;
    };
    let word = word.trim_end_matches(['.', ':', '!', '?', '…']);
    let mut letters = word.chars();
    letters.next().is_some_and(char::is_uppercase)
        && word.chars().count() > 1
        && letters.all(char::is_lowercase)
}

/// The lines and strings of a source that a user reads in one language only.
fn untranslated(source: &str) -> Vec<(usize, String)> {
    let tokens = tokens(source);
    let value = |i: usize| tokens.get(i).map_or("", |token| token.value.as_str());
    let sign = |i: usize, sign: &str| {
        tokens
            .get(i)
            .is_some_and(|token| token.kind == Kind::Sign && token.value == sign)
    };
    let lines: Vec<&str> = source.lines().collect();
    let excused = |line: usize| {
        (line.saturating_sub(2)..line).any(|i| {
            lines
                .get(i)
                .is_some_and(|text| text.contains("not translated"))
        })
    };
    let mut found = Vec::new();
    // For each open bracket, whether its strings are left alone.
    let mut open: Vec<bool> = Vec::new();
    let mut test_item = false;
    for (i, token) in tokens.iter().enumerate() {
        let before = |back: usize| i.checked_sub(back).map_or("", value);
        if token.kind == Kind::Sign && matches!(token.value.as_str(), "(" | "[" | "{") {
            let macro_name = if before(1) == "!" { before(2) } else { "" };
            let attribute =
                token.value == "[" && (before(1) == "#" || (before(1) == "!" && before(2) == "#"));
            if attribute && value(i + 1) == "cfg" && value(i + 3) == "test" {
                test_item = true;
            }
            let test_block = test_item && !attribute && token.value == "{";
            test_item &= !test_block;
            let silent = SILENT.contains(&macro_name) || before(1) == "expect";
            open.push(open.last() == Some(&true) || silent || attribute || test_block);
            continue;
        }
        if token.kind == Kind::Sign && matches!(token.value.as_str(), ")" | "]" | "}") {
            open.pop();
            continue;
        }
        if token.kind != Kind::Text || open.last() == Some(&true) {
            continue;
        }
        // A pattern or a comparison, not something shown.
        let pattern = (sign(i + 1, "=") && sign(i + 2, ">")) || sign(i + 1, "|");
        let compared = before(1) == "=" && matches!(before(2), "=" | "!");
        if pattern || compared {
            continue;
        }
        let attribute = if before(1) == "=" { before(2) } else { "" };
        if MUTE.contains(&attribute) || before(1) == ":" && before(3) == "class" {
            continue;
        }
        let spoken = SPOKEN.contains(&attribute)
            || (attribute == "label" && before(3) == "-" && before(4) == "aria");
        let child =
            sign(i + 1, "<") && sign(i + 2, "/") || i > 0 && sign(i - 1, ">") && sign(i + 1, "<");
        let shown = ((spoken || child) && has_word(&outside_braces(&token.value)))
            || reads_like_text(&token.value);
        if shown && !excused(token.line) {
            found.push((token.line, token.value.clone()));
        }
    }
    found
}

fn sources(folder: &Path, into: &mut Vec<PathBuf>) {
    if folder.is_file() {
        into.push(folder.to_owned());
        return;
    }
    let entries = fs::read_dir(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            into.push(path);
        }
    }
}

#[test]
fn every_shown_string_has_its_translation() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let allowed: Vec<&str> = include_str!("allowed.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let only = std::env::var("I18N_ONLY").unwrap_or_default();
    let mut files = Vec::new();
    for root in ROOTS {
        sources(&crates.join(root), &mut files);
    }
    files.sort();
    let mut report = String::new();
    let mut count = 0;
    for file in files {
        let name = file.strip_prefix(crates).unwrap().to_string_lossy();
        let name = name.replace('\\', "/");
        let asked = only.is_empty() || only.split(',').any(|part| name.starts_with(part));
        if !asked || SKIPPED.iter().any(|skipped| name.contains(skipped)) {
            continue;
        }
        let source = fs::read_to_string(&file).unwrap();
        for (line, text) in untranslated(&source) {
            if !allowed.contains(&text.as_str()) {
                report.push_str(&format!("{name}:{line}: {text:?}\n"));
                count += 1;
            }
        }
    }
    assert!(
        count == 0,
        "{count} strings are shown in one language only. Write them with t!(english, french).\n{report}"
    );
}

#[test]
fn the_check_sees_what_is_shown_and_only_that() {
    let found =
        |source: &str| -> Vec<String> { untranslated(source).into_iter().map(|f| f.1).collect() };
    for shown in [
        r#"let a = "Cancel";"#,
        r#"let a = format!("{n} files left");"#,
        r#"let a = "just now";"#,
        r#"view! { <button>"ok go"</button> }"#,
        r#"view! { <p>"ago"</p> }"#,
        r#"view! { <input placeholder="search"/> }"#,
        r#"view! { <i aria-label="close"></i> }"#,
        r#"let a = r"Press Enter to send";"#,
        r#"// "quoted" in a comment
           let a = 'x'; let b = "Été";"#,
    ] {
        assert_eq!(found(shown).len(), 1, "{shown}");
    }
    for silent in [
        "",
        r#"let a = t!("Cancel", "Annuler");"#,
        r#"let a = t!(format!("Open {name}"), format!("Ouvrir {name}"));"#,
        r#"const A: Text = text!("Send it", "Envoyer");"#,
        r#"view! { <div class="row is open" id="Main"></div> }"#,
        r#"match key { "Enter" | "Escape" => 1, "Tab" => 2 }"#,
        r#"if key == "Enter" {}"#,
        r#"let a = "HtmlElement"; let b = "rustycrew.prefs"; let c = "GET"; let d = "a";"#,
        r##"#[serde(rename = "Some name")] struct A;"##,
        r##"#[cfg(test)] mod tests { fn a() { let b = "Cancel"; } }"##,
        r#"value.expect("The page is there"); unreachable!("No such thing");"#,
        r#"let a = "Bearer token"; // not translated"#,
        r#"let a = "{name}: {count}";"#,
    ] {
        assert_eq!(found(silent), Vec::<String>::new(), "{silent}");
    }
    assert_eq!(
        untranslated("let a = \"one \\\n two\";\nlet b = \"Cancel\";")[1].0,
        3
    );
}

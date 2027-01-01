//! Which texts are links, and to what.

use crate::paths::{is_absolute, is_windows};

/// A file of the workspace, as agents write it: `src/a.rs`, `src/a.rs:12`, `src/a.rs#L12`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRef {
    /// Relative to the workspace.
    pub path: String,
    pub line: Option<u32>,
}

/// A piece of plain text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(&'a str),
    Url(&'a str),
    File(&'a str, FileRef),
}

const LONGEST_PATH: usize = 400;

/// Extensions that make a word a file even when nothing else does.
const EXTENSIONS: &[&str] = &[
    "astro", "bash", "c", "cc", "cfg", "conf", "cpp", "cs", "css", "csv", "cts", "dart", "diff",
    "env", "fish", "gif", "go", "gradle", "graphql", "h", "hpp", "html", "ico", "ini", "java",
    "jpeg", "jpg", "js", "json", "jsonc", "jsx", "kt", "less", "lock", "log", "lua", "m", "md",
    "mdx", "mjs", "mts", "patch", "pdf", "php", "plist", "png", "proto", "ps1", "py", "pyi", "rb",
    "rs", "scala", "scss", "sh", "sql", "sqlite", "svelte", "svg", "swift", "toml", "ts", "tsx",
    "txt", "vue", "wasm", "webp", "wgsl", "xml", "yaml", "yml", "zig", "zsh",
];

/// Files without an extension that are worth opening.
const NAMES: &[&str] = &[
    "Dockerfile", // not translated
    "Justfile",   // not translated
    "LICENSE",
    "Makefile", // not translated
    "justfile",
    ".dockerignore",
    ".editorconfig",
    ".gitattributes",
    ".gitignore",
];

/// Splits `:12`, `:12:5`, `:12-20`, `#L12` or `#L12-L20` off the end.
fn split_line(text: &str) -> (&str, Option<u32>) {
    if let Some((path, anchor)) = text.split_once("#L") {
        let digits = anchor.split(['-', 'C']).next().unwrap_or_default();
        return match digits.parse() {
            Ok(line) => (path, Some(line)),
            Err(_) => (text, None),
        };
    }
    let Some((path, numbers)) = text.split_once(':') else {
        return (text, None);
    };
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let mut parts = numbers.split([':', '-']);
    let line = parts.next().filter(|part| is_number(part));
    match line.and_then(|line| line.parse().ok()) {
        Some(line) if parts.all(is_number) => (path, Some(line)),
        _ => (text, None),
    }
}

/// Reads a whole text, such as inline code or the target of a link, as a file of the
/// workspace at `root`. Folders and files elsewhere are not.
pub fn file_ref(text: &str, root: &str) -> Option<FileRef> {
    let relative = relative(text, root)?;
    // The colon of a drive is no line number: the root went first.
    let (path, line) = split_line(&relative);
    let allowed = |c: char| c.is_alphanumeric() || "_-./@+[]()$~, ".contains(c);
    if !path.chars().all(allowed) || path.split('/').any(|part| part.is_empty() || part == "..") {
        return None;
    }
    let name = path.rsplit('/').next()?;
    let has_folder = path.contains('/');
    is_file_name(name, has_folder || line.is_some())
        .then_some(())
        .filter(|()| !looks_like_host(path))?;
    Some(FileRef {
        path: path.to_owned(),
        line: line.filter(|line| *line > 0),
    })
}

/// Where a file that was pointed at on purpose is in the workspace, whatever its name:
/// screenshots have spaces and apostrophes in theirs. The server has the last word.
pub fn shown_path(text: &str, root: &str) -> Option<String> {
    let path = relative(text, root)?;
    let odd = |c: char| c.is_control() || c == ':';
    let leaves = |part: &str| part.is_empty() || part == "..";
    (!path.contains(odd) && !path.split('/').any(leaves)).then_some(path)
}

/// A written path made relative to the workspace, with plain slashes.
fn relative(text: &str, root: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.len() > LONGEST_PATH || text.contains("://") {
        return None;
    }
    // `/C:/folder` is how an address writes a drive.
    let text = match text.strip_prefix('/') {
        Some(drive) if is_windows(root) && is_windows(drive) => drive,
        _ => text,
    };
    let has_backslashes = is_windows(root) && text.contains('\\');
    let slashed = has_backslashes.then(|| text.replace('\\', "/"));
    inside(slashed.as_deref().unwrap_or(text), root).map(str::to_owned)
}

/// The path relative to the workspace, or `None` when it is elsewhere.
fn inside<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    let after = match is_windows(root) {
        true => after_drive(path, root),
        false => path.strip_prefix(root.trim_end_matches('/')),
    };
    let path = match after {
        Some(rest) if !root.is_empty() && rest.starts_with('/') => rest.trim_start_matches('/'),
        _ => path,
    };
    let path = path.strip_prefix("./").unwrap_or(path);
    let elsewhere = is_absolute(path) || path.starts_with('~') || path.is_empty();
    (!elsewhere).then_some(path)
}

/// What follows `root` in a path with plain slashes, whatever the capitals of both.
fn after_drive<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    let root = root.trim_end_matches(['/', '\\']);
    let (start, rest) = path.split_at_checked(root.len())?;
    let is_same = start.eq_ignore_ascii_case(&root.replace('\\', "/"));
    is_same.then_some(rest)
}

/// `sure` says that something else already hints at a file, so that any plausible
/// extension will do.
fn is_file_name(name: &str, sure: bool) -> bool {
    if NAMES.contains(&name) {
        return true;
    }
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let known = EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str());
    let plausible = (1..=8).contains(&extension.len())
        && extension
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && extension.bytes().any(|b| b.is_ascii_lowercase());
    // `.rs` alone names a kind of file, not a file.
    (!stem.is_empty() && !name.contains(' ') || sure && name.starts_with('.'))
        && (known || (sure && plausible))
}

/// `github.com/ada/ledger.git`
fn looks_like_host(path: &str) -> bool {
    const ENDINGS: [&str; 7] = [".com", ".org", ".net", ".io", ".dev", ".rs", ".fr"];
    path.split_once('/').is_some_and(|(first, _)| {
        ENDINGS.iter().any(|ending| first.ends_with(ending)) && !first.starts_with('.')
    })
}

/// The address of a link that is safe to follow. Anything but the web and mail is not:
/// `javascript:` runs in this page, and other schemes open programs.
pub fn safe_url(url: &str) -> Option<String> {
    let url = url.trim();
    let starts = |scheme: &str| {
        url.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    };
    let safe = ["http://", "https://", "mailto:"].into_iter().any(starts);
    (safe && !url.chars().any(char::is_control)).then(|| url.to_owned())
}

/// Finds addresses and files in prose. The pieces add up to the text.
pub fn pieces<'a>(text: &'a str, root: &str) -> Vec<Piece<'a>> {
    let mut out = Vec::new();
    // Start of the text not handed out yet.
    let mut from = 0;
    if text.contains(['/', ':']) || is_windows(root) && text.contains('\\') {
        for (at, word) in words(text) {
            let Some((skipped, piece, len)) = linked(word, root) else {
                continue;
            };
            let start = at + skipped;
            if start > from {
                out.push(Piece::Text(&text[from..start]));
            }
            out.push(piece);
            from = start + len;
        }
    }
    if from < text.len() {
        out.push(Piece::Text(&text[from..]));
    }
    out
}

fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_whitespace()
        .map(move |word| (word.as_ptr() as usize - text.as_ptr() as usize, word))
}

/// The link in a word, after how many bytes it starts and how many it takes.
fn linked<'a>(word: &'a str, root: &str) -> Option<(usize, Piece<'a>, usize)> {
    let web = [word.find("https://"), word.find("http://")];
    if let Some(start) = web.into_iter().flatten().min() {
        let url = trim_end(&word[start..]);
        let host = url.split_once("://").map_or("", |(_, host)| host);
        return host.starts_with(char::is_alphanumeric).then_some((
            start,
            Piece::Url(url),
            url.len(),
        ));
    }
    let start = word.len()
        - word
            .trim_start_matches(['(', '[', '{', '"', '\'', '<', '«', '“'])
            .len();
    let shown = before_match(trim_end(&word[start..]));
    let (path, line) = split_line(after_colon_of_drive(shown));
    let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
    let known = EXTENSIONS.contains(&extension) || NAMES.iter().any(|name| path.ends_with(name));
    let has_folder = path.contains('/') || is_windows(root) && path.contains('\\');
    if !known || (line.is_none() && !has_folder) {
        return None;
    }
    let file = file_ref(shown, root)?;
    Some((start, Piece::File(shown, file), shown.len()))
}

/// `\folder` of `C:\folder`, and any other text as it is.
fn after_colon_of_drive(text: &str) -> &str {
    match text.split_once(':') {
        Some((_, rest)) if is_windows(text) => rest,
        _ => text,
    }
}

/// `src/a.rs:12` of `src/a.rs:12:let` and `src/a.rs:12:5` of `src/a.rs:12:5:let`, as
/// search tools write what they found.
fn before_match(text: &str) -> &str {
    let from = text.len() - after_colon_of_drive(text).len();
    let mut end = text[from..].find(':').map_or(text.len(), |at| from + at);
    // A line, then perhaps a column.
    for _ in 0..2 {
        let Some(rest) = text[end..].strip_prefix(':') else {
            break;
        };
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let after = &rest[digits..];
        if digits == 0 || !(after.is_empty() || after.starts_with(':')) {
            break;
        }
        end += 1 + digits;
    }
    let has_line =
        text[..end].ends_with(|c: char| c.is_ascii_digit()) && text[from..end].contains(':');
    if has_line { &text[..end] } else { text }
}

/// Drops the punctuation of the sentence, and brackets that were opened before.
fn trim_end(text: &str) -> &str {
    let mut text = text;
    loop {
        let Some(last) = text.chars().next_back() else {
            return text;
        };
        let unbalanced = |open: char, close: char| {
            last == close && text.matches(close).count() > text.matches(open).count()
        };
        let drop = ".,;:!?'\"*_>»”…".contains(last)
            || unbalanced('(', ')')
            || unbalanced('[', ']')
            || unbalanced('{', '}');
        if !drop {
            return text;
        }
        text = &text[..text.len() - last.len_utf8()];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/home/ada/code/ledger";

    fn file(path: &str, line: Option<u32>) -> Option<FileRef> {
        Some(FileRef {
            path: path.into(),
            line,
        })
    }

    #[test]
    fn files_are_recognised_with_their_line() {
        for (text, path, line) in [
            ("src/a.rs", "src/a.rs", None),
            ("./src/a.rs:12", "src/a.rs", Some(12)),
            ("src/a.rs:12:5", "src/a.rs", Some(12)),
            ("src/a.rs:12-20", "src/a.rs", Some(12)),
            ("src/a.rs#L12-L20", "src/a.rs", Some(12)),
            ("/home/ada/code/ledger/docs/été.md", "docs/été.md", None),
            ("Cargo.toml", "Cargo.toml", None),
            ("app/[id]/(main)/page.tsx", "app/[id]/(main)/page.tsx", None),
            (".github/ci.yml", ".github/ci.yml", None),
            (".gitignore", ".gitignore", None),
            ("crates/web/Dockerfile", "crates/web/Dockerfile", None),
            ("data/x.xyz", "data/x.xyz", None),
            ("a.rs:0", "a.rs", None),
        ] {
            assert_eq!(file_ref(text, ROOT), file(path, line), "{text}");
        }
    }

    #[test]
    fn windows_paths_are_recognised_in_every_form() {
        let root = r"C:\Users\Ada\ledger";
        for (text, path, line) in [
            (r"C:\Users\Ada\ledger\src\é.rs:12", "src/é.rs", Some(12)),
            ("c:/users/ada/ledger/src/a.rs", "src/a.rs", None),
            (r"src\a.rs#L3", "src/a.rs", Some(3)),
            (r".\src\a.rs", "src/a.rs", None),
            ("/C:/Users/Ada/ledger/a.rs:7", "a.rs", Some(7)),
        ] {
            assert_eq!(file_ref(text, root), file(path, line), "{text}");
        }
        for text in [
            r"C:\Users\Ada\ledger2\a.rs",
            r"D:\a.rs",
            r"\\x\y\a.rs",
            r"C:\",
            r"..\a.rs",
        ] {
            assert_eq!(file_ref(text, root), None, "{text}");
        }
        assert_eq!(file_ref(r"src\a.rs", ROOT), None);
    }

    #[test]
    fn windows_paths_are_found_in_prose() {
        let root = r"C:\Users\Ada\ledger";
        for (text, shown, path, line) in [
            (r"see src\é.rs.", r"src\é.rs", "src/é.rs", None),
            (
                r"in C:\Users\Ada\ledger\a.rs:12:5:let",
                r"C:\Users\Ada\ledger\a.rs:12:5",
                "a.rs",
                Some(12),
            ),
            (
                r"(C:\Users\Ada\ledger\src\a.rs)",
                r"C:\Users\Ada\ledger\src\a.rs",
                "src/a.rs",
                None,
            ),
        ] {
            let file = file(path, line).unwrap();
            assert!(
                pieces(text, root).contains(&Piece::File(shown, file)),
                "{text}"
            );
        }
        for text in [
            r"D:\x\a.rs",
            r"C:\",
            "C:",
            r"C:\Users\Ada\ledger 12",
            r"\d+",
        ] {
            assert_eq!(pieces(text, root), [Piece::Text(text)], "{text}");
        }
        assert_eq!(pieces(r"src\a.rs", ROOT), [Piece::Text(r"src\a.rs")]);
    }

    #[test]
    fn other_texts_are_not_files() {
        for text in [
            "",
            " ",
            "/",
            ".",
            "..",
            ".rs",
            "a.b",
            "self.store",
            "foo.bar()",
            "1.5",
            "src/",
            "src",
            "origin/main",
            "application/json",
            "/etc/passwd",
            "~/.ssh/config.txt",
            "../a.rs",
            "src/../../a.rs",
            "a//b.rs",
            "https://a.b/c.rs",
            "github.com/ada/ledger.git",
            "/home/ada/code/ledger2/a.rs",
            "/home/ada/code/ledger",
            "std::fs",
            "a.rs:x",
            "cargo run a.rs",
            "Vec<a.rs>",
            "é🦀",
        ] {
            assert_eq!(file_ref(text, ROOT), None, "{text}");
        }
        assert_eq!(file_ref(&format!("{}/a.rs", "é".repeat(300)), ROOT), None);
        // Without a workspace nothing absolute is inside it.
        assert_eq!(file_ref("/a.rs", ""), None);
        assert_eq!(file_ref("a.rs:99999999999", ROOT), None);
    }

    #[test]
    fn only_web_and_mail_links_are_followed() {
        for url in ["https://a.b", "HTTP://a.b", " mailto:a@b.c "] {
            assert_eq!(safe_url(url).as_deref(), Some(url.trim()));
        }
        for url in [
            "",
            "javascript:alert(1)",
            "JaVaScRiPt:x",
            "java\nscript:x",
            "data:text/html,x",
            "file:///etc/passwd",
            "vscode://x",
            "//a.b",
            "/api/logout",
            "https://a\n.b",
            "http:/é",
        ] {
            assert_eq!(safe_url(url), None, "{url}");
        }
    }

    #[test]
    fn prose_is_split_around_its_links() {
        let found = pieces("Voir (https://a.b/c_(d)), puis src/é.rs:3. Fin", ROOT);
        assert_eq!(
            found,
            [
                Piece::Text("Voir ("),
                Piece::Url("https://a.b/c_(d)"),
                Piece::Text("), puis "),
                Piece::File("src/é.rs:3", file("src/é.rs", Some(3)).unwrap()),
                Piece::Text(". Fin"),
            ]
        );
    }

    #[test]
    fn search_results_link_to_the_line_found() {
        let found = pieces("src/a.rs:14:fné()\nsrc/b.rs:3:7:x", ROOT);
        assert_eq!(
            found[0],
            Piece::File("src/a.rs:14", file("src/a.rs", Some(14)).unwrap())
        );
        assert_eq!(found[1], Piece::Text(":fné()\n"));
        assert_eq!(
            found[2],
            Piece::File("src/b.rs:3:7", file("src/b.rs", Some(3)).unwrap())
        );
        assert_eq!(before_match("a.rs:1:2x"), "a.rs:1");
        assert_eq!(before_match("a.rs:1:é"), "a.rs:1");
        for whole in [
            "", ":", "a.rs", "a.rs:", "a.rs:1", "a.rs:1:2", "a.rs::é", "é:x:y",
        ] {
            assert_eq!(before_match(whole), whole);
        }
    }

    #[test]
    fn prose_without_links_stays_whole() {
        for text in [
            "and/or",
            "at 12:30",
            "node.js",
            "https://",
            "http://.",
            "e.g. a:b",
            "::",
            "/",
            "🦀/🦀",
            "Cargo.toml",
        ] {
            assert_eq!(pieces(text, ROOT), [Piece::Text(text)], "{text}");
        }
        assert_eq!(pieces("", ROOT), []);
    }

    #[test]
    fn pieces_add_up_to_the_text() {
        for text in [
            "é https://é.fr/é, «src/a.rs»",
            "\u{a0}src/a.rs:1\u{3000}b/c.rs ",
            "((((a/b.rs))))",
        ] {
            let joined: String = pieces(text, ROOT)
                .iter()
                .map(|piece| match piece {
                    Piece::Text(text) | Piece::Url(text) | Piece::File(text, _) => *text,
                })
                .collect();
            assert_eq!(joined, text);
        }
    }
}

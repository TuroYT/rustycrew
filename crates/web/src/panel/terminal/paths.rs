//! The links of a line of a terminal: web addresses, and files of the workspace written as
//! compilers and tracebacks write them.

use crate::thread::markdown::links::{FileRef, Piece, file_ref, pieces};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    Url(String),
    File(FileRef),
}

/// The link at a byte of `text`, a line as it was printed. Without the `root` of a
/// workspace only web addresses are links.
pub fn link_in(text: &str, at: usize, root: Option<&str>) -> Option<Link> {
    if let Some(root) = root
        && let Some(file) = positioned(text, at, root)
    {
        return Some(Link::File(file));
    }
    let mut from = 0;
    for piece in pieces(text, root.unwrap_or_default()) {
        let (Piece::Text(shown) | Piece::Url(shown) | Piece::File(shown, _)) = piece;
        let within = from..from + shown.len();
        from = within.end;
        if within.contains(&at) {
            return match piece {
                Piece::Url(url) => Some(Link::Url(url.to_owned())),
                Piece::File(_, file) if root.is_some() => Some(Link::File(file)),
                _ => None,
            };
        }
    }
    None
}

/// The two forms whose line is not joined to the path: `a.ts(3,7)` of TypeScript and .NET,
/// and `File "a.py", line 12` of Python.
fn positioned(text: &str, at: usize, root: &str) -> Option<FileRef> {
    let start = text
        .get(..at)?
        .char_indices()
        .rfind(|(_, c)| c.is_whitespace())
        .map_or(0, |(space, c)| space + c.len_utf8());
    let word = text.get(start..)?.split(char::is_whitespace).next()?;
    let (path, line) = if let Some((path, after)) = word.rsplit_once('(')
        && let Some((numbers, rest)) = after.split_once(')')
        && rest.chars().all(|c| matches!(c, ':' | ','))
    {
        let mut numbers = numbers.split(',');
        let line = numbers.next()?.parse().ok()?;
        if !numbers.all(|column| column.parse::<u32>().is_ok()) {
            return None;
        }
        (path, line)
    } else {
        let path = word.strip_prefix('"')?.strip_suffix("\",")?;
        let after = text[start + word.len()..].trim_start();
        let digits = after.strip_prefix("line ")?;
        let end = digits.find(|c: char| !c.is_ascii_digit());
        (path, digits[..end.unwrap_or(digits.len())].parse().ok()?)
    };
    let mut file = file_ref(path, root)?;
    file.line = Some(line);
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/home/ada/ledger";

    fn file(path: &str, line: Option<u32>) -> Option<Link> {
        Some(Link::File(FileRef {
            path: path.into(),
            line,
        }))
    }

    #[test]
    fn the_formats_of_tools_are_read() {
        for (text, at, path, line) in [
            ("  --> src/a.rs:3:7", 6, "src/a.rs", Some(3)),
            ("modified:   src/é.rs", 14, "src/é.rs", None),
            ("Edit src/main.ts.", 5, "src/main.ts", None),
            ("src/a.ts(3,7): error", 0, "src/a.ts", Some(3)),
            ("src/a.ts(3,7): error", 10, "src/a.ts", Some(3)),
            ("é日 a.cs(12): x", 7, "a.cs", Some(12)),
            ("  File \"main.py\", line 12, in f", 9, "main.py", Some(12)),
            ("at main (/home/ada/ledger/a.js:2:9)", 12, "a.js", Some(2)),
        ] {
            assert_eq!(
                link_in(text, at, Some(ROOT)),
                file(path, line),
                "{text} {at}"
            );
        }
    }

    #[test]
    fn what_is_outside_or_not_a_file_is_no_link() {
        for (text, at) in [
            ("/etc/passwd.txt:1", 0),
            ("/usr/lib/a.rs(3,1)", 0),
            ("../a.rs:1", 0),
            ("File \"/usr/lib/x.py\", line 3", 7),
            ("File \"a.py\", line x", 7),
            ("main(a.rs)", 0),
            ("f(1,2)", 0),
            ("a.rs(x): no", 0),
            ("src/a.rs:1 and more", 10),
            ("at 12:30:45", 4),
            ("", 0),
        ] {
            assert_eq!(link_in(text, at, Some(ROOT)), None, "{text} {at}");
        }
        // Past the end, and inside a character of more than one byte.
        assert_eq!(link_in("é", 1, Some(ROOT)), None);
        assert_eq!(link_in("a.rs:1", 99, Some(ROOT)), None);
    }

    #[test]
    fn without_a_workspace_only_addresses_are_links() {
        assert_eq!(link_in("src/a.rs:1", 0, None), None);
        assert_eq!(link_in("a.ts(3,7)", 0, None), None);
        assert_eq!(
            link_in("see http://a.b", 5, None),
            Some(Link::Url("http://a.b".into()))
        );
    }
}

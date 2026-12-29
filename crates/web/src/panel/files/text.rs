//! Text of an edited file, and what the user types to find one.

use rustycrew_i18n::t;

/// How the lines of a file end. A text field turns them all into `\n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Lf,
    CrLf,
}

impl Ends {
    /// What most lines use.
    pub fn of(text: &str) -> Self {
        let windows = text.matches("\r\n").count();
        if windows * 2 > text.matches('\n').count() {
            Self::CrLf
        } else {
            Self::Lf
        }
    }

    /// The text to save for what is in the field.
    pub fn restore(self, text: &str) -> String {
        match self {
            Self::Lf => text.to_owned(),
            Self::CrLf => text.replace('\n', "\r\n"),
        }
    }
}

/// The text as the field will give it back, to tell edits from no edits.
pub fn for_field(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// What Tab inserts: the indentation of the first indented line, else four spaces.
pub fn indent(text: &str) -> &'static str {
    let first = text
        .lines()
        .find(|line| line.starts_with(['\t', ' ']) && !line.trim().is_empty());
    match first {
        Some(line) if line.starts_with('\t') => "\t",
        Some(line) if line.len() - line.trim_start_matches(' ').len() == 2 => "  ",
        _ => "    ",
    }
}

/// What to put in place of the lines a selection touches, to indent them all: where they
/// start and end, and their new text. Nothing when it stays inside a line. Offsets are in
/// bytes.
pub fn indent_lines(
    text: &str,
    from: usize,
    to: usize,
    unit: &str,
) -> Option<(usize, usize, String)> {
    if !text.get(from..to)?.contains('\n') {
        return None;
    }
    let start = text[..from].rfind('\n').map_or(0, |at| at + 1);
    // A selection that ends before the first letter of a line leaves that line out.
    let last = if text[..to].ends_with('\n') {
        to - 1
    } else {
        to
    };
    let end = text[last..].find('\n').map_or(text.len(), |at| last + at);
    let lines = text[start..end].split('\n').map(|line| {
        if line.is_empty() {
            String::new()
        } else {
            format!("{unit}{line}")
        }
    });
    Some((start, end, lines.collect::<Vec<_>>().join("\n")))
}

/// The spaces and tabs the line at `at` starts with, up to there.
pub fn margin(text: &str, at: usize) -> &str {
    let Some(before) = text.get(..at) else {
        return "";
    };
    let line = &before[before.rfind('\n').map_or(0, |at| at + 1)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// Text fields count in UTF-16 units: the same place in bytes.
pub fn from_utf16(text: &str, units: usize) -> usize {
    let mut left = units;
    for (at, letter) in text.char_indices() {
        if left < letter.len_utf16() {
            return at;
        }
        left -= letter.len_utf16();
    }
    text.len()
}

pub fn to_utf16(text: &str, bytes: usize) -> usize {
    text.get(..bytes)
        .map_or(0, |text| text.encode_utf16().count())
}

/// `src/a.rs:12` is a query with a line, `:12` a line of the open file.
pub fn query(typed: &str) -> (&str, Option<u32>) {
    let typed = typed.trim();
    match typed.rsplit_once(':') {
        Some((name, line)) => match line.parse() {
            Ok(line) if line > 0 => (name.trim_end(), Some(line)),
            _ if line.is_empty() => (name.trim_end(), None),
            _ => (typed, None),
        },
        None => (typed, None),
    }
}

/// `812 bytes`, `12 KB`, `3.4 MB`.
pub fn size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let amount = bytes as f64;
    if bytes == 1 {
        t!("1 byte", "1 octet").into()
    } else if amount < KB {
        t!(format!("{bytes} bytes"), format!("{bytes} octets"))
    } else if amount < KB * KB {
        let kilos = (amount / KB).min(1023.0);
        t!(format!("{kilos:.0} KB"), format!("{kilos:.0} Ko"))
    } else {
        let megas = amount / KB / KB;
        t!(format!("{megas:.1} MB"), format!("{megas:.1} Mo"))
    }
}

/// What a file can be shown as, besides its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preview {
    Markdown,
    Svg,
    /// Values between these letters.
    Table(char),
}

pub fn preview(path: &str) -> Option<Preview> {
    match crate::panel::code::language(path).as_str() {
        "md" | "markdown" | "mdx" => Some(Preview::Markdown),
        "svg" => Some(Preview::Svg),
        "csv" => Some(Preview::Table(',')),
        "tsv" => Some(Preview::Table('\t')),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ends_survive_an_edit() {
        for text in ["", "a", "a\nb\n", "a\r\nb\r\n", "é\r\n"] {
            assert_eq!(Ends::of(text).restore(&for_field(text)), text, "{text:?}");
        }
        assert_eq!(Ends::of("a\r\nb\nc\n"), Ends::Lf);
        assert_eq!(Ends::of("a\r\nb\r\nc\n"), Ends::CrLf);
        assert_eq!(for_field("a\rb\r\n"), "a\nb\n");
    }

    #[test]
    fn tab_follows_the_file() {
        assert_eq!(indent("fn a() {\n\tb\n}"), "\t");
        assert_eq!(indent("a:\n  b: 1"), "  ");
        assert_eq!(indent("a\n    b"), "    ");
        assert_eq!(indent("a\n   \nb"), "    ");
        assert_eq!(indent(""), "    ");
    }

    #[test]
    fn queries_may_end_with_a_line() {
        assert_eq!(query(" src/a.rs:12 "), ("src/a.rs", Some(12)));
        assert_eq!(query(":7"), ("", Some(7)));
        assert_eq!(query("a:"), ("a", None));
        assert_eq!(query("a:b"), ("a:b", None));
        assert_eq!(query("a:0"), ("a:0", None));
        assert_eq!(query("a:99999999999"), ("a:99999999999", None));
        assert_eq!(query(""), ("", None));
    }

    #[test]
    fn sizes_are_short() {
        assert_eq!(size(0), "0 bytes");
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(1023), "1023 bytes");
        assert_eq!(size(1024), "1 KB");
        assert_eq!(size(1024 * 1024 - 1), "1023 KB");
        assert_eq!(size(1024 * 1024), "1.0 MB");
    }

    #[test]
    fn previews_go_by_extension() {
        assert_eq!(preview("docs/README.MD"), Some(Preview::Markdown));
        assert_eq!(preview("a.svg"), Some(Preview::Svg));
        assert_eq!(preview("md"), Some(Preview::Markdown));
        assert_eq!(preview("a.csv"), Some(Preview::Table(',')));
        assert_eq!(preview("a.TSV"), Some(Preview::Table('\t')));
        assert_eq!(preview("a.rs"), None);
    }

    #[test]
    fn tab_indents_every_line_of_a_selection() {
        let text = "a\n\né\nb";
        let whole = Some((0, 5, "  a\n\n  é".to_owned()));
        assert_eq!(indent_lines(text, 0, 5, "  "), whole);
        // Ends at the start of `b`, which stays.
        assert_eq!(indent_lines(text, 0, 6, "  "), whole);
        assert_eq!(indent_lines(text, 6, 7, "  "), None);
        assert_eq!(indent_lines(text, 3, 3, "  "), None);
        assert_eq!(indent_lines(text, 0, 99, "  "), None);
        assert_eq!(indent_lines("", 0, 0, "  "), None);
        assert_eq!(
            indent_lines("a\nb", 1, 3, "\t"),
            Some((0, 3, "\ta\n\tb".into()))
        );
    }

    #[test]
    fn a_new_line_starts_where_the_last_one_did() {
        assert_eq!(margin("  \tab", 4), "  \t");
        assert_eq!(margin("a\n    b", 4), "  ");
        assert_eq!(margin("a", 1), "");
        assert_eq!(margin("é", 1), "");
        assert_eq!(margin("", 0), "");
    }

    #[test]
    fn places_convert_between_bytes_and_utf16() {
        let text = "é🦀a";
        for (units, bytes) in [(0, 0), (1, 2), (3, 6), (4, 7)] {
            assert_eq!(from_utf16(text, units), bytes);
            assert_eq!(to_utf16(text, bytes), units);
        }
        // Inside the crab, and past the end.
        assert_eq!(from_utf16(text, 2), 2);
        assert_eq!(from_utf16(text, 99), 7);
        assert_eq!(to_utf16(text, 3), 0);
    }
}

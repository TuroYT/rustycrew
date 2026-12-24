//! Text of an edited file, and what the user types to find one.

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
        "1 byte".into()
    } else if amount < KB {
        format!("{bytes} bytes")
    } else if amount < KB * KB {
        format!("{:.0} KB", (amount / KB).min(1023.0))
    } else {
        format!("{:.1} MB", amount / KB / KB)
    }
}

/// What a file can be shown as, besides its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preview {
    Markdown,
    Svg,
}

pub fn preview(path: &str) -> Option<Preview> {
    match super::super::code::language(path).as_str() {
        "md" | "markdown" | "mdx" => Some(Preview::Markdown),
        "svg" => Some(Preview::Svg),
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
        assert_eq!(preview("a.rs"), None);
    }
}

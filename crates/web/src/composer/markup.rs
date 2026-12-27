//! The marks of Markdown in a line of a message, free of the browser. The text is shown as
//! typed, marks included: these say how each part of it looks.

use std::{
    fmt,
    ops::{BitOr, Range},
};

/// How a part of a line looks. Several can hold at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look(u8);

impl Look {
    pub const PLAIN: Self = Self(0);
    /// A mark itself: `**`, `#`, `-`.
    pub const MARK: Self = Self(1);
    pub const STRONG: Self = Self(2);
    pub const EMPHASIS: Self = Self(4);
    pub const STRUCK: Self = Self(8);
    pub const CODE: Self = Self(16);

    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The classes of `styles/markup.css`.
    pub fn classes(self) -> String {
        [
            (Self::MARK, "md-mark"),
            (Self::STRONG, "md-strong"),
            (Self::EMPHASIS, "md-emphasis"),
            (Self::STRUCK, "md-struck"),
            (Self::CODE, "md-code"),
        ]
        .into_iter()
        .filter(|(look, _)| self.has(*look))
        .map(|(_, class)| class)
        .collect::<Vec<_>>()
        .join(" ")
    }
}

impl BitOr for Look {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// What a line is from its first characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineKind {
    #[default]
    Plain,
    /// `# `, by level.
    Heading(u8),
    /// `> `
    Quote,
    /// An item of a list, and how many characters stand before its words: the lines it wraps
    /// into start there too.
    Item(usize),
}

impl LineKind {
    pub fn class(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Heading(1) => "md-heading md-heading-1",
            Self::Heading(2) => "md-heading md-heading-2",
            Self::Heading(_) => "md-heading",
            Self::Quote => "md-quote",
            Self::Item(_) => "md-item",
        }
    }
}

/// What starts a list item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bullet {
    /// `-`, `*` or `+`
    Sign(char),
    /// `1.` or `1)`
    Number(u32, char),
}

impl fmt::Display for Bullet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sign(sign) => write!(f, "{sign}"),
            Self::Number(number, sign) => write!(f, "{number}{sign}"),
        }
    }
}

/// The start of a list item: `> `, spaces, `1. `, `[ ] `.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item<'a> {
    /// The marks of the quote it is in, with the space after them.
    pub quote: &'a str,
    /// The spaces before it.
    pub indent: &'a str,
    pub bullet: Bullet,
    /// Whether it has a box, `[ ]` or `[x]`.
    pub has_box: bool,
    /// Bytes before its words.
    pub head: usize,
}

impl Item<'_> {
    /// How far an item inside this one stands: under the words of this one.
    pub fn inner_indent(&self) -> usize {
        self.indent.len() + self.bullet.to_string().len() + 1
    }
}

/// The marks of a quote at the start of a line, `> ` or `>> `, or nothing.
pub fn quote_of(line: &str) -> &str {
    let mut end = 0;
    while let Some(rest) = line[end..].strip_prefix('>') {
        end += 1 + usize::from(rest.starts_with(' '));
    }
    &line[..end]
}

/// The item a line is, if it is one.
pub fn item_of(line: &str) -> Option<Item<'_>> {
    let quote = quote_of(line);
    let rest = &line[quote.len()..];
    let indent = &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()];
    let rest = &rest[indent.len()..];
    let (bullet, length) = bullet_of(rest)?;
    // The space is what makes it an item.
    let words = rest[length..].strip_prefix(' ')?;
    let has_box = ["[ ] ", "[x] ", "[X] "]
        .iter()
        .any(|sign| words.starts_with(sign));
    let head = line.len() - words.len() + if has_box { 4 } else { 0 };
    Some(Item {
        quote,
        indent,
        bullet,
        has_box,
        head,
    })
}

fn bullet_of(text: &str) -> Option<(Bullet, usize)> {
    let first = text.chars().next()?;
    if matches!(first, '-' | '*' | '+') {
        return Some((Bullet::Sign(first), 1));
    }
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    // As many as Markdown allows. They fit in the number.
    if !(1..=9).contains(&digits) {
        return None;
    }
    let end = text[digits..]
        .chars()
        .next()
        .filter(|c| ".)".contains(*c))?;
    Some((
        Bullet::Number(text[..digits].parse().ok()?, end),
        digits + 1,
    ))
}

fn heading_of(line: &str) -> Option<u8> {
    let level = line.len() - line.trim_start_matches('#').len();
    ((1..=6).contains(&level) && line[level..].starts_with(' ')).then_some(level as u8)
}

/// What a line is, and how many bytes of it are the mark that says so.
pub fn line_kind(line: &str) -> (LineKind, usize) {
    if let Some(item) = item_of(line) {
        let wide = line[..item.head].chars().count();
        return (LineKind::Item(wide), item.head);
    }
    if let Some(level) = heading_of(line) {
        return (LineKind::Heading(level), usize::from(level) + 1);
    }
    match quote_of(line).len() {
        0 => (LineKind::Plain, 0),
        length => (LineKind::Quote, length),
    }
}

/// How the parts of a line look, in order and without a gap. What is in `atoms`, sorted, is
/// one thing: the marks in it mean nothing.
pub fn looks(line: &str, atoms: &[Range<usize>]) -> Vec<(Range<usize>, Look)> {
    let (_, head) = line_kind(line);
    let mut all = vec![Look::PLAIN; line.len()];
    paint(&mut all, 0..head, Look::MARK);
    inline(line, head, atoms, &mut all);
    let mut out: Vec<(Range<usize>, Look)> = Vec::new();
    for (at, look) in all.into_iter().enumerate() {
        match out.last_mut() {
            Some((range, last)) if *last == look => range.end = at + 1,
            _ => out.push((at..at + 1, look)),
        }
    }
    out
}

fn paint(all: &mut [Look], range: Range<usize>, look: Look) {
    for one in &mut all[range] {
        *one = *one | look;
    }
}

/// A mark that waits for the one that closes it.
type Open = Option<usize>;

/// Marks that go in pairs on one line. Of those that can open, the last one is kept.
fn inline(line: &str, from: usize, atoms: &[Range<usize>], all: &mut [Look]) {
    let bytes = line.as_bytes();
    let mut open: [[Open; 3]; 3] = Default::default();
    let mut atoms = atoms.iter().peekable();
    let mut at = from;
    while at < bytes.len() {
        while atoms.next_if(|atom| atom.end <= at).is_some() {}
        if let Some(atom) = atoms.peek().filter(|atom| atom.start <= at) {
            at = atom.end;
            continue;
        }
        let sign = bytes[at];
        // A mark after a backslash is a character like any other.
        if sign == b'\\' {
            at += 1 + usize::from(bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation));
            continue;
        }
        let kind = match sign {
            b'`' => 3,
            b'*' => 0,
            b'_' => 1,
            b'~' => 2,
            _ => {
                at += 1;
                continue;
            }
        };
        let length = bytes[at..].iter().take_while(|b| **b == sign).count();
        let run = at..at + length;
        at = run.end;
        if kind == 3 {
            if let Some(end) = code_end(bytes, &run) {
                paint(all, run.start..end, Look::CODE);
                paint(all, run.clone(), Look::MARK);
                paint(all, end - length..end, Look::MARK);
                at = end;
            }
            continue;
        }
        let look = match (kind, length) {
            (2, 2) => Look::STRUCK,
            (0 | 1, 1) => Look::EMPHASIS,
            (0 | 1, 2) => Look::STRONG,
            (0 | 1, 3) => Look::STRONG | Look::EMPHASIS,
            _ => continue,
        };
        let before = line[..run.start].chars().next_back();
        let after = line[run.end..].chars().next();
        let is_text = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace());
        // `snake_case` is a word.
        let is_word = |c: Option<char>| kind == 1 && c.is_some_and(char::is_alphanumeric);
        let closes = is_text(before) && !is_word(after);
        let opens = is_text(after) && !is_word(before);
        let start = open[kind][length - 1].filter(|start| closes && start + length < run.start);
        if let Some(start) = start {
            paint(all, start..run.end, look);
            paint(all, start..start + length, Look::MARK);
            paint(all, run, Look::MARK);
            // What was opened inside and not closed is text.
            for other in open.as_flattened_mut() {
                *other = other.filter(|other| *other < start);
            }
        } else if opens {
            open[kind][length - 1] = Some(run.start);
        }
    }
}

/// Where a span of code ends, its closing marks included: as many as those that open it.
fn code_end(bytes: &[u8], run: &Range<usize>) -> Option<usize> {
    let mut at = run.end;
    while at < bytes.len() {
        let length = bytes[at..].iter().take_while(|b| **b == b'`').count();
        if length == run.len() {
            return Some(at + length);
        }
        at += length.max(1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts of a line that have a look, marks left out.
    fn found(line: &str) -> Vec<(&str, Look)> {
        looks(line, &[])
            .into_iter()
            .filter(|(_, look)| *look != Look::PLAIN && !look.has(Look::MARK))
            .map(|(range, look)| (&line[range], look))
            .collect()
    }

    #[test]
    fn marks_in_pairs_change_what_is_between_them() {
        assert_eq!(found("a **é 🦀** b"), [("é 🦀", Look::STRONG)]);
        assert_eq!(
            found("*a* _b_"),
            [("a", Look::EMPHASIS), ("b", Look::EMPHASIS)]
        );
        assert_eq!(found("~~a~~"), [("a", Look::STRUCK)]);
        assert_eq!(found("***a***"), [("a", Look::STRONG | Look::EMPHASIS)]);
        assert_eq!(
            found("**a *b* c**"),
            [
                ("a ", Look::STRONG),
                ("b", Look::STRONG | Look::EMPHASIS),
                (" c", Look::STRONG)
            ]
        );
        assert_eq!(
            found("`a` ``b`c``"),
            [("a", Look::CODE), ("b`c", Look::CODE)]
        );
    }

    #[test]
    fn what_is_not_a_pair_is_text() {
        for line in [
            "",
            "*",
            "**",
            "****",
            "**a",
            "a**",
            "2 * 3 * 4",
            "a * b*",
            "snake_case_name",
            "~a~",
            "`a",
            "``a`",
            r"\*a\*",
            "**a*",
            "*a\u{a0}* b",
            "__init__x",
            "****a****",
        ] {
            assert_eq!(found(line), [], "{line:?}");
        }
        // Marks in code are code, and one left open inside closes nothing outside.
        assert_eq!(found("`*a*`"), [("*a*", Look::CODE)]);
        assert_eq!(found("**a _b** c_"), [("a _b", Look::STRONG)]);
    }

    #[test]
    fn the_parts_cover_the_line_and_cut_no_character() {
        for line in [
            "",
            "é",
            "# é **🦀** `x`",
            "- [x] ~~é~~",
            "1. **a**",
            "> *é*",
            "\\",
        ] {
            let all = looks(line, &[]);
            let text: String = all.iter().map(|(range, _)| &line[range.clone()]).collect();
            assert_eq!(text, line);
        }
    }

    #[test]
    fn a_file_name_keeps_its_signs() {
        let line = "*see @a/_b_*c*d.rs now*";
        let atom = 5..18;
        assert_eq!(&line[atom.clone()], "@a/_b_*c*d.rs");
        let marks = looks(line, &[atom])
            .into_iter()
            .filter(|(_, look)| look.has(Look::MARK))
            .map(|(range, _)| range.start);
        assert_eq!(marks.collect::<Vec<_>>(), [0, line.len() - 1]);
    }

    #[test]
    fn a_line_says_what_it_is() {
        assert_eq!(line_kind(""), (LineKind::Plain, 0));
        assert_eq!(line_kind("# é"), (LineKind::Heading(1), 2));
        assert_eq!(line_kind("###### a"), (LineKind::Heading(6), 7));
        assert_eq!(line_kind("> a"), (LineKind::Quote, 2));
        assert_eq!(line_kind(">>a"), (LineKind::Quote, 2));
        assert_eq!(line_kind("- "), (LineKind::Item(2), 2));
        assert_eq!(line_kind("  12) a"), (LineKind::Item(6), 6));
        assert_eq!(line_kind("> - [ ] a"), (LineKind::Item(8), 8));
        for line in [
            "#12",
            "#",
            "####### a",
            "-a",
            "-",
            "1.",
            "1.5 a",
            "**a**",
            "1234567890. a",
            "é",
        ] {
            assert_eq!(line_kind(line), (LineKind::Plain, 0), "{line:?}");
        }
    }

    #[test]
    fn an_item_is_read_in_full() {
        let item = item_of("> \t10) [x] é").unwrap();
        assert_eq!((item.quote, item.indent), ("> ", "\t"));
        assert_eq!(item.bullet, Bullet::Number(10, ')'));
        assert!(item.has_box);
        assert_eq!(&"> \t10) [x] é"[item.head..], "é");
        // Without a space after it, a box is text.
        assert!(!item_of("- [ ]").unwrap().has_box);
        assert_eq!(item_of("  - a").unwrap().inner_indent(), 4);
        assert_eq!(item_of("10. a").unwrap().inner_indent(), 4);
    }

    #[test]
    fn a_long_line_of_marks_is_read_at_once() {
        let line = "*a _b ".repeat(20_000);
        assert_eq!(looks(&line, &[]).len(), 1);
        let ticks = "`a ``b ".repeat(2_000);
        assert!(!looks(&ticks, &[]).is_empty());
    }
}

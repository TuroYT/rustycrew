//! One line of code on screen: colours, marks and the comments left on it.

use crate::highlight::{Highlighter, Token};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{DiffLine, LineKind, ReviewComment};
use std::ops::Range;

/// A line in pieces of one colour.
pub type Runs = Vec<(Token, String)>;

/// Height of a line that does not wrap. Same as `--code-line` in `styles/diff.css`.
pub const LINE_HEIGHT: usize = 20;
/// Longer lines are cut on screen. They are generated code, and slow the browser down.
const MAX_SHOWN: usize = 2_000;
/// Longest excerpt sent with a comment.
const MAX_EXCERPT: usize = 4_000;

/// The first `max` characters, and how many are left out.
pub fn cut(text: &str, max: usize) -> (&str, usize) {
    match text.char_indices().nth(max) {
        Some((end, _)) => (&text[..end], text[end..].chars().count()),
        None => (text, 0),
    }
}

/// What to call the language of a file: its extension, else its name in lowercase, as
/// for `Makefile`.
pub fn language(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name
        .rsplit_once('.')
        .map_or(name, |(_, extension)| extension);
    extension.to_lowercase()
}

/// Part of a line to stress: a match of the search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// In bytes.
    pub range: Range<usize>,
    /// The match the search is at.
    pub now: bool,
}

/// Splits highlighted runs further where a mark starts or ends.
fn runs(tokens: Runs, marks: &[Mark]) -> Vec<(Token, Option<bool>, String)> {
    let mut out = Vec::with_capacity(tokens.len() + marks.len());
    let mut at = 0;
    for (token, text) in tokens {
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let inside = marks.iter().find(|mark| mark.range.contains(&at));
            let edge = match inside {
                Some(mark) => mark.range.end,
                None => marks
                    .iter()
                    .map(|mark| mark.range.start)
                    .find(|start| *start > at)
                    .unwrap_or(usize::MAX),
            };
            let (head, tail) = rest
                .split_at_checked(edge - at)
                .filter(|(head, _)| !head.is_empty())
                .unwrap_or((rest, ""));
            out.push((token, inside.map(|mark| mark.now), head.to_owned()));
            at += head.len();
            rest = tail;
        }
    }
    out
}

/// The colours of the next line, or of what is shown of it.
pub fn colour(colours: &mut Highlighter, text: &str) -> Runs {
    colours.line(cut(text, MAX_SHOWN).0)
}

/// The colours of the lines of a hunk. Removed and added lines belong to two texts, and
/// a comment opened in one is not open in the other.
pub fn colour_hunk(language: &str, lines: &[DiffLine]) -> Vec<Runs> {
    let mut old = Highlighter::new(language);
    let mut new = old;
    let colour_line = |line: &DiffLine| match line.kind {
        LineKind::Removed => colour(&mut old, &line.text),
        LineKind::Added => colour(&mut new, &line.text),
        LineKind::Context => {
            let same = old == new;
            let runs = colour(&mut new, &line.text);
            if same {
                old = new;
            } else {
                colour(&mut old, &line.text);
            }
            runs
        }
    };
    lines.iter().map(colour_line).collect()
}

/// A line whose colours are known, cut when it is very long.
pub fn code(colours: Runs, text: &str, marks: &[Mark]) -> impl IntoView + use<> {
    let hidden = cut(text, MAX_SHOWN).1;
    let runs = spans(colours, marks);
    let more = (hidden > 0).then(|| {
        view! { <span class="left-out">{t!(format!(" … {hidden} more characters"), format!(" … {hidden} caractères de plus"))}</span> }
    });
    view! { <code>{runs}{more}</code> }
}

/// Like [`code`], never cut.
pub fn whole_line(colours: Runs, marks: &[Mark]) -> impl IntoView + use<> {
    view! { <code>{spans(colours, marks)}</code> }
}

fn spans(colours: Runs, marks: &[Mark]) -> impl IntoView + use<> {
    runs(colours, marks)
        .into_iter()
        .map(|(token, marked, text)| match (token.class(), marked) {
            ("", None) => text.into_any(),
            (class, None) => view! { <span class=class>{text}</span> }.into_any(),
            (class, Some(now)) => {
                view! { <mark class=class class:match-now=now>{text}</mark> }.into_any()
            }
        })
        .collect_view()
}

/// The comment for some lines of a diff, or of a file when all are context.
pub fn comment(path: &str, lines: &[&DiffLine], text: &str) -> Option<ReviewComment> {
    let numbers = |number: fn(&DiffLine) -> Option<u32>| {
        let mut found = lines.iter().filter_map(|line| number(line));
        let first = found.next()?;
        Some((first, found.next_back().unwrap_or(first)))
    };
    // What the file says now is what the agent can look up.
    let (start_line, end_line) = numbers(|line| line.new).or_else(|| numbers(|line| line.old))?;
    let plain = lines.iter().all(|line| line.kind == LineKind::Context);
    let mut excerpt = String::new();
    for line in lines {
        if !excerpt.is_empty() {
            excerpt.push('\n');
        }
        if !plain {
            excerpt.push(sign(line.kind));
        }
        excerpt.push_str(&line.text);
    }
    if let (kept, 1..) = cut(&excerpt, MAX_EXCERPT) {
        excerpt = format!("{kept}…");
    }
    Some(ReviewComment {
        path: path.to_owned(),
        start_line,
        end_line,
        excerpt,
        text: text.trim().to_owned(),
    })
}

pub fn sign(kind: LineKind) -> char {
    match kind {
        LineKind::Context => ' ',
        LineKind::Added => '+',
        LineKind::Removed => '-',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_fall_between_characters() {
        assert_eq!(cut("été🦀", 3), ("été", 1));
        assert_eq!(cut("été", 3), ("été", 0));
        assert_eq!(cut("", 0), ("", 0));
        assert_eq!(cut("a", 0), ("", 1));
    }

    #[test]
    fn languages_come_from_names() {
        assert_eq!(language("src/Main.RS"), "rs");
        assert_eq!(language("a.b/Makefile"), "makefile");
        assert_eq!(language(".gitignore"), "gitignore");
        assert_eq!(language(""), "");
    }

    #[test]
    fn a_comment_opened_on_one_side_stays_on_it() {
        let lines = [
            line(LineKind::Context, None, None, "let a = 1;"),
            line(LineKind::Added, None, None, "/* open"),
            line(LineKind::Removed, None, None, "let b = 2;"),
            line(LineKind::Context, None, None, "let c = 3;"),
            line(LineKind::Removed, None, None, "let d = 4;"),
        ];
        let first: Vec<Token> = colour_hunk("rs", &lines)
            .iter()
            .map(|runs| runs[0].0)
            .collect();
        let (code, comment) = (Token::Keyword, Token::Comment);
        assert_eq!(first, [code, comment, code, comment, code]);
        assert!(colour_hunk("rs", &[]).is_empty());
    }

    fn marks(ranges: &[Range<usize>]) -> Vec<Mark> {
        let mark = |range: &Range<usize>| Mark {
            range: range.clone(),
            now: false,
        };
        ranges.iter().map(mark).collect()
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init)] // One marked range, not its numbers.
    fn marks_split_runs_without_losing_text() {
        let tokens = vec![
            (Token::Keyword, "let".into()),
            (Token::Plain, " été = 1".into()),
        ];
        // From the middle of the first run to the end of `été`.
        let split = runs(tokens, &marks(&[1..9]));
        let expected = [
            (Token::Keyword, None, "l".to_owned()),
            (Token::Keyword, Some(false), "et".to_owned()),
            (Token::Plain, Some(false), " été".to_owned()),
            (Token::Plain, None, " = 1".to_owned()),
        ];
        assert_eq!(split, expected);
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn odd_marks_never_lose_text() {
        for ranges in [
            vec![],
            vec![0..100],
            vec![2..2],
            vec![1..2],
            vec![3..9, 20..30],
        ] {
            // `1..2` ends inside `é`.
            let tokens = vec![
                (Token::Plain, "aéb".to_owned()),
                (Token::Plain, "c".to_owned()),
            ];
            let joined: String = runs(tokens, &marks(&ranges))
                .into_iter()
                .map(|run| run.2)
                .collect();
            assert_eq!(joined, "aébc", "{ranges:?}");
        }
    }

    fn line(kind: LineKind, old: Option<u32>, new: Option<u32>, text: &str) -> DiffLine {
        DiffLine {
            kind,
            old,
            new,
            text: text.into(),
        }
    }

    #[test]
    fn comments_use_new_numbers_and_show_signs() {
        let removed = line(LineKind::Removed, Some(9), None, "a");
        let added = line(LineKind::Added, None, Some(12), "b");
        let both = comment("x", &[&removed, &added], " why \n").unwrap();
        assert_eq!((both.start_line, both.end_line), (12, 12));
        assert_eq!(
            (both.excerpt.as_str(), both.text.as_str()),
            ("-a\n+b", "why")
        );
        let old = comment("x", &[&removed], "").unwrap();
        assert_eq!((old.start_line, old.end_line), (9, 9));
        assert_eq!(comment("x", &[], "t"), None);
    }

    #[test]
    fn plain_lines_have_no_signs_and_long_excerpts_are_cut() {
        let plain = line(LineKind::Context, Some(1), Some(1), "x");
        assert_eq!(comment("x", &[&plain], "").unwrap().excerpt, "x");
        for (length, expected) in [
            (MAX_EXCERPT, MAX_EXCERPT),
            (MAX_EXCERPT + 1, MAX_EXCERPT + 1),
        ] {
            let long = line(LineKind::Context, None, Some(1), &"é".repeat(length));
            let excerpt = comment("x", &[&long], "").unwrap().excerpt;
            assert_eq!(excerpt.chars().count(), expected);
            assert_eq!(excerpt.ends_with('…'), length > MAX_EXCERPT);
        }
    }
}

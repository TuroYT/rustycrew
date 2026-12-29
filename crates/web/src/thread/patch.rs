//! Unified diff text as lines, and a small view of them.

use super::code::runs_view;
use crate::highlight::{Highlighter, Token};
use crate::ui::{InlineButton, InlineTone};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::FileChange;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Context,
    Added,
    Removed,
    /// Between two parts of the file.
    Gap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchLine {
    pub mark: Mark,
    /// In the new file, or in the old one for a removed line.
    pub number: Option<u32>,
    /// Without its marker.
    pub text: String,
}

/// Lines left in the current hunk, and the numbers of the next ones.
#[derive(Default)]
struct Hunk {
    old: u32,
    new: u32,
    next_old: u32,
    next_new: u32,
}

/// `-12,3` or `+12`
fn range(text: &str) -> Option<(u32, u32)> {
    let numbers = text.get(1..)?;
    match numbers.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((numbers.parse().ok()?, 1)),
    }
}

/// `@@ -12,3 +12,4 @@ context`
fn heading(line: &str) -> Option<Hunk> {
    let mut parts = line.strip_prefix("@@ ")?.split(' ');
    let (next_old, old) = range(parts.next()?)?;
    let (next_new, new) = range(parts.next()?)?;
    Some(Hunk {
        old,
        new,
        next_old,
        next_new,
    })
}

/// Reads a patch of one file. Headers and anything outside of a hunk are left out.
pub fn read(patch: &str) -> Vec<PatchLine> {
    let mut out: Vec<PatchLine> = Vec::new();
    let mut hunk = Hunk::default();
    for line in patch.lines() {
        if hunk.old == 0 && hunk.new == 0 {
            if let Some(found) = heading(line) {
                if !out.is_empty() {
                    out.push(PatchLine {
                        mark: Mark::Gap,
                        number: None,
                        text: String::new(),
                    });
                }
                hunk = found;
            }
            continue;
        }
        let (mark, text) = match line.chars().next() {
            Some('+') => (Mark::Added, &line[1..]),
            Some('-') => (Mark::Removed, &line[1..]),
            Some(' ') => (Mark::Context, &line[1..]),
            Some('\\') => continue,
            // Some tools drop the space of an empty line.
            _ => (Mark::Context, line),
        };
        let number = if mark == Mark::Removed {
            hunk.next_old
        } else {
            hunk.next_new
        };
        if mark != Mark::Added {
            hunk.old = hunk.old.saturating_sub(1);
            hunk.next_old = hunk.next_old.saturating_add(1);
        }
        if mark != Mark::Removed {
            hunk.new = hunk.new.saturating_sub(1);
            hunk.next_new = hunk.next_new.saturating_add(1);
        }
        out.push(PatchLine {
            mark,
            number: Some(number),
            text: text.to_owned(),
        });
    }
    out
}

/// Added and removed lines.
pub fn counts(lines: &[PatchLine]) -> (u32, u32) {
    lines
        .iter()
        .fold((0, 0), |(added, removed), line| match line.mark {
            Mark::Added => (added + 1, removed),
            Mark::Removed => (added, removed + 1),
            Mark::Context | Mark::Gap => (added, removed),
        })
}

/// The same for all the files of a call.
pub fn total(changes: &[FileChange]) -> (u32, u32) {
    changes
        .iter()
        .filter_map(|change| change.patch.as_deref())
        .map(|patch| counts(&read(patch)))
        .fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1))
}

/// Lines shown before asking. A whole new file would bury the conversation.
const FIRST: usize = 60;

/// The lines with their colours. Each side of the change is read as a text of its own,
/// so that a comment opened on a removed line does not colour the added ones.
fn paint(lines: &[PatchLine], path: &str) -> Vec<Vec<(Token, String)>> {
    let start = Highlighter::new(path);
    let (mut old, mut new) = (start, start);
    lines
        .iter()
        .map(|line| match line.mark {
            Mark::Removed => old.line(&line.text),
            Mark::Added => new.line(&line.text),
            Mark::Context => {
                old.line(&line.text);
                new.line(&line.text)
            }
            Mark::Gap => {
                (old, new) = (start, start);
                Vec::new()
            }
        })
        .collect()
}

/// A change to one file, as in a conversation: no comments, nothing to fold.
#[component]
pub fn Patch(
    lines: Vec<PatchLine>,
    /// Tells the language.
    path: String,
) -> impl IntoView {
    let more = lines.len().saturating_sub(FIRST);
    // A few lines are not worth a button.
    let more = if more > 10 { more } else { 0 };
    let all = RwSignal::new(more == 0);
    let lines = StoredValue::new(lines);
    let shown = move || {
        lines.with_value(|lines| {
            let lines = if all.get() {
                &lines[..]
            } else {
                &lines[..FIRST]
            };
            let painted = paint(lines, &path);
            lines
                .iter()
                .zip(painted)
                .map(|(line, runs)| line_view(line, &runs))
                .collect_view()
        })
    };
    view! {
        <div class="patch" dir="ltr" tabindex="0">
            <div class="patch-lines">{shown}</div>
        </div>
        <Show when=move || !all.get()>
            <InlineButton tone=InlineTone::Muted on:click=move |_| all.set(true)>
                {t!(format!("Show {more} more lines"), format!("Afficher {more} lignes de plus"))}
            </InlineButton>
        </Show>
    }
}

fn line_view(line: &PatchLine, runs: &[(Token, String)]) -> impl IntoView + use<> {
    let (class, sign) = match line.mark {
        Mark::Context => ("patch-line", " "),
        Mark::Added => ("patch-line line-added", "+"),
        Mark::Removed => ("patch-line line-removed", "-"),
        Mark::Gap => ("patch-gap", ""),
    };
    view! {
        <div class=class>
            <span class="patch-number" aria-hidden="true">{line.number}</span>
            <span class="patch-sign">{sign}</span>
            <code>{runs_view(runs)}</code>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(patch: &str) -> Vec<(Mark, Option<u32>, String)> {
        read(patch)
            .into_iter()
            .map(|line| (line.mark, line.number, line.text))
            .collect()
    }

    #[test]
    fn hunks_are_numbered_and_headers_dropped() {
        let patch = "--- a/x\n+++ b/x\n@@ -2,3 +2,3 @@ fn é\n a\n--- é\n+++ 🦀\n\n\\ No newline at end of file\n@@ -9 +9,0 @@\n-z\n";
        use Mark::*;
        assert_eq!(
            shown(patch),
            [
                (Context, Some(2), "a".into()),
                (Removed, Some(3), "-- é".into()),
                (Added, Some(3), "++ 🦀".into()),
                (Context, Some(4), String::new()),
                (Gap, None, String::new()),
                (Removed, Some(9), "z".into()),
            ]
        );
        assert_eq!(counts(&read(patch)), (1, 2));
    }

    #[test]
    fn anything_else_gives_nothing() {
        for patch in [
            "",
            "\n",
            "é",
            "@@",
            "@@ x",
            "@@ -1 @@",
            "@@ -a,b +c,d @@\n+x",
            "Binary files differ",
        ] {
            assert_eq!(read(patch), [], "{patch}");
        }
    }

    #[test]
    fn a_cut_patch_keeps_what_it_has() {
        assert_eq!(
            shown("@@ -1,9 +1,9 @@\n+é"),
            [(Mark::Added, Some(1), "é".into())]
        );
        assert_eq!(
            shown("@@ -0,0 +1,2 @@\n+a\n+b\n+after"),
            [
                (Mark::Added, Some(1), "a".into()),
                (Mark::Added, Some(2), "b".into()),
            ]
        );
    }

    #[test]
    fn each_side_is_coloured_on_its_own() {
        let lines = read("@@ -1,2 +1,2 @@\n-/* é\n+let a\n b\n@@ -9 +9 @@\n+c");
        let painted = paint(&lines, "src/a.rs");
        assert_eq!(painted.len(), lines.len());
        assert_eq!(painted[0], [(Token::Comment, "/* é".to_owned())]);
        assert_eq!(painted[1][0], (Token::Keyword, "let".to_owned()));
        assert_eq!(painted[2], [(Token::Plain, "b".to_owned())]);
        assert!(painted[3].is_empty());
        assert_eq!(painted[4], [(Token::Plain, "c".to_owned())]);
    }
}

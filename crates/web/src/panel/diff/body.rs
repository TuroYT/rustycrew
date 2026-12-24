//! The changed lines of one file.

use super::align::changed_words;
use super::model::{FileModel, Row, columns};
use crate::app::use_app;
use crate::panel::code::{LINE_HEIGHT, Runs, code, colour_hunk, comment, language, sign};
use crate::panel::lazy::{Block, Lazy};
use crate::panel::notes::{CommentBox, Notes, Side};
use crate::prefs::DiffLayout;
use leptos::prelude::*;
use rustycrew_proto::{DiffLine, LineKind};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

/// Rows mounted together.
const BLOCK: usize = 40;

/// Same as `.hunk` in `styles/diff.css`.
const HUNK_HEIGHT: usize = 28;

fn height(row: &Row) -> usize {
    match row {
        Row::Hunk(_) => HUNK_HEIGHT,
        Row::Line(_) | Row::Pair(..) => LINE_HEIGHT,
    }
}

/// Everything a row needs.
#[derive(Clone)]
struct Lines {
    file: Arc<FileModel>,
    language: Arc<str>,
    /// Of each hunk, once one of its lines was near the visible part.
    colours: Arc<[OnceLock<Vec<Runs>>]>,
    /// `None` where nothing can be commented, as when comparing two versions.
    notes: Option<Notes>,
}

/// The hunks of a file. Mounts only the rows near the visible part of `lazy`.
#[component]
pub fn Hunks(file: Arc<FileModel>, lazy: Lazy, notes: Option<Notes>) -> impl IntoView {
    let app = use_app();
    let layout = app.prefs.memo(|p| p.diff_layout);
    let wrap = app.prefs.memo(|p| p.wrap_code);
    let lines = Lines {
        language: language(&file.path).into(),
        colours: file.hunks.iter().map(|_| OnceLock::new()).collect(),
        file: file.clone(),
        notes,
    };
    // Enough for every line, so that the width does not change while scrolling.
    let width = format!("calc({}ch + 7.5rem)", file.longest.min(2_100));
    let path = StoredValue::new(file.path.clone());
    let blocks = move || {
        let rows: Arc<[Row]> = file.rows(layout.get()).into();
        (0..rows.len())
            .step_by(BLOCK)
            .map(|start| {
                let (rows, lines) = (rows.clone(), lines.clone());
                let range = start..(start + BLOCK).min(rows.len());
                let height = rows[range.clone()].iter().map(height).sum();
                view! {
                    <Block lazy height>
                        {rows[range.clone()].iter().map(|row| lines.row(*row)).collect_view()}
                    </Block>
                }
            })
            .collect_view()
    };
    view! {
        <div
            class="hunks"
            class:wrap=move || wrap.get() || layout.get() == DiffLayout::Split
            on:pointerdown=move |event| {
                if let Some(notes) = notes {
                    path.with_value(|path| notes.on_press(&event, path));
                }
            }
            on:pointerover=move |event| {
                if let Some(notes) = notes {
                    path.with_value(|path| notes.on_hover(&event, path));
                }
            }
        >
            <div class="hunks-lines" style:--code-width=width>{blocks}</div>
        </div>
    }
}

impl Lines {
    fn row(&self, row: Row) -> AnyView {
        match row {
            Row::Hunk(at) => self.hunk(at),
            Row::Line(at) => self.unified(at),
            Row::Pair(old, new) => self.pair(old, new),
        }
    }

    fn hunk(&self, at: usize) -> AnyView {
        let hunk = &self.file.hunks[at];
        let place = if hunk.new_start > 0 {
            format!("Line {}", hunk.new_start)
        } else {
            format!("Old line {}", hunk.old_start)
        };
        let lines = hunk.at..=(hunk.at + hunk.len).saturating_sub(1).max(hunk.at);
        let file = self.file.clone();
        let comment = self
            .notes
            .filter(|notes| hunk.len > 0 && notes.allowed())
            .map(|notes| {
                let pick = move |_| notes.pick(&file.path, None, lines.clone());
                view! {
                    <button type="button" class="hunk-comment" on:click=pick>"Comment"</button>
                }
            });
        view! {
            <div class="hunk">
                <span class="hunk-place">{place}</span>
                <span class="hunk-header mono">{hunk.header.clone()}</span>
                {comment}
            </div>
        }
        .into_any()
    }

    /// The words of a line that its replacement does not share.
    fn marks(&self, at: usize) -> Vec<Range<usize>> {
        let lines = &self.file.lines;
        let Some(other) = self.file.partner[at] else {
            return Vec::new();
        };
        if columns(&lines[at].text).max(columns(&lines[other].text)) > 1_000 {
            return Vec::new();
        }
        if lines[at].kind == LineKind::Removed {
            changed_words(&lines[at].text, &lines[other].text).0
        } else {
            changed_words(&lines[other].text, &lines[at].text).1
        }
    }

    fn code(&self, at: usize) -> impl IntoView + use<> {
        let hunks = &self.file.hunks;
        let of = hunks.partition_point(|hunk| hunk.at <= at) - 1;
        let first = hunks[of].at;
        let colours = self.colours[of].get_or_init(|| {
            let lines = &self.file.lines[first..first + hunks[of].len];
            colour_hunk(&self.language, lines)
        });
        let text = &self.file.lines[at].text;
        code(colours[at - first].clone(), text, &self.marks(at))
    }

    fn picked(&self, side: Option<Side>, at: usize) -> impl Fn() -> bool + Clone + use<> {
        let (notes, file) = (self.notes, self.file.clone());
        move || notes.is_some_and(|notes| notes.has(&file.path, side, at))
    }

    fn unified(&self, at: usize) -> AnyView {
        let line = &self.file.lines[at];
        let number = |number: Option<u32>| number.map(|n| n.to_string());
        view! {
            <div class=row_class(line.kind) class:picked=self.picked(None, at) data-line=at>
                <span class="ln">{number(line.old)}</span>
                <span class="ln">{number(line.new)}</span>
                <span class="sign">{sign(line.kind)}</span>
                {self.code(at)}
            </div>
            {self.comment_box(vec![at])}
        }
        .into_any()
    }

    fn pair(&self, old: Option<usize>, new: Option<usize>) -> AnyView {
        view! {
            <div class="pair">
                {self.half(old, Side::Old, |line| line.old)}
                {self.half(new, Side::New, |line| line.new)}
            </div>
            {self.comment_box(old.into_iter().chain(new.filter(|_| new != old)).collect())}
        }
        .into_any()
    }

    fn half(&self, at: Option<usize>, side: Side, number: fn(&DiffLine) -> Option<u32>) -> AnyView {
        let Some(at) = at else {
            return view! { <div class="code-line nothing"></div> }.into_any();
        };
        let line = &self.file.lines[at];
        view! {
            <div
                class=row_class(line.kind) class:picked=self.picked(Some(side), at)
                data-line=at data-side=side.name()
            >
                <span class="ln">{number(line)}</span>
                <span class="sign">{sign(line.kind)}</span>
                {self.code(at)}
            </div>
        }
        .into_any()
    }

    /// The comment box, once one of these lines is the last one selected.
    fn comment_box(&self, under: Vec<usize>) -> Option<impl IntoView + use<>> {
        let notes = self.notes?;
        let file = self.file.clone();
        let shown = {
            let file = file.clone();
            Memo::new(move |_| {
                under
                    .iter()
                    .any(|at| notes.is_written_under(&file.path, *at))
            })
        };
        let make = Callback::new(move |text: String| {
            let picked = notes.picked.get_untracked()?;
            let hidden = match picked.side {
                Some(Side::Old) => Some(LineKind::Added),
                Some(Side::New) => Some(LineKind::Removed),
                None => None,
            };
            let lines: Vec<&DiffLine> = file
                .lines
                .get(picked.lines())?
                .iter()
                .filter(|line| Some(line.kind) != hidden)
                .collect();
            comment(&file.path, &lines, &text)
        });
        Some(move || shown.get().then(|| view! { <CommentBox notes make/> }))
    }
}

fn row_class(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Context => "code-line",
        LineKind::Added => "code-line added",
        LineKind::Removed => "code-line removed",
    }
}

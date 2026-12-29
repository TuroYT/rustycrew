//! The changed lines of one file.

use super::find::Find;
use super::model::{FileModel, Row};
use crate::app::use_app;
use crate::panel::code::{LINE_HEIGHT, Mark, Runs, code, colour_hunk, comment, language};
use crate::panel::lazy::{Block, Lazy};
use crate::panel::notes::{CommentBox, Notes, Side, Waiting};
use crate::prefs::DiffLayout;
use crate::ui::{Glyph, Icon, scroll_to};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{DiffLine, LineKind, ReviewComment};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use wasm_bindgen::JsCast;

/// Rows mounted together.
pub const BLOCK: usize = 40;

/// Same as `.gap-row` in `styles/diff.css`.
const GAP_HEIGHT: usize = 24;
/// Hidden lines shown by each press on an arrow.
const STEP: u32 = 100;

fn height(row: &Row) -> usize {
    match row {
        Row::Gap(_) => GAP_HEIGHT,
        Row::Line(_) | Row::Pair(..) => LINE_HEIGHT,
    }
}

/// Which lines of a gap to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum More {
    /// The next ones after the hunk above.
    Down(u32),
    /// The ones just before the hunk below.
    Up(u32),
    All,
}

/// How the lines of a file are shown. Copied into every row.
#[derive(Clone, Copy)]
pub struct Look {
    pub lazy: Lazy,
    /// `None` where nothing can be commented, as when comparing two versions.
    pub notes: Option<Notes>,
    pub find: Option<Find>,
    /// Asks for the lines of a gap, by its index. `None` when they cannot be read.
    pub on_more: Option<Callback<(usize, More)>>,
}

/// Comments under a line, with their place among those waiting.
type Comments = Vec<(usize, String)>;

/// Everything a row needs.
#[derive(Clone)]
struct Lines {
    file: Arc<FileModel>,
    language: Arc<str>,
    /// Of each hunk, once one of its lines was near the visible part.
    colours: Arc<[OnceLock<Vec<Runs>>]>,
    look: Look,
    /// By the index of the line they are under.
    comments: Memo<BTreeMap<usize, Comments>>,
}

/// The index of the line a comment belongs under.
fn place(lines: &[DiffLine], comment: &ReviewComment) -> Option<usize> {
    // Only lines that are gone were numbered as in the older version.
    let text = &comment.excerpt;
    let gone = !text.is_empty() && text.lines().all(|line| line.starts_with('-'));
    let number = |line: &DiffLine| if gone { line.old } else { line.new };
    lines
        .iter()
        .position(|line| number(line) == Some(comment.end_line))
}

/// The hunks of a file. Mounts only the rows near the visible part of `look.lazy`.
#[component]
pub fn Hunks(#[prop(into)] file: Signal<Arc<FileModel>>, look: Look) -> impl IntoView {
    let app = use_app();
    let layout = app.prefs.memo(|p| p.diff_layout);
    let wrap = app.prefs.memo(|p| p.wrap_code);
    let notes = look.notes;
    let comments = Memo::new(move |_| {
        let mut under = BTreeMap::<usize, Comments>::new();
        let Some(notes) = notes else { return under };
        file.with(|file| {
            for (at, comment) in notes.waiting(&file.path) {
                if let Some(line) = place(&file.lines, &comment) {
                    under.entry(line).or_default().push((at, comment.text));
                }
            }
        });
        under
    });
    let blocks = move || {
        let file = file.get();
        let rows: Arc<[Row]> = file.rows(layout.get()).into();
        let lines = Lines {
            language: language(&file.path).into(),
            colours: file.hunks.iter().map(|_| OnceLock::new()).collect(),
            file,
            look,
            comments,
        };
        (0..rows.len())
            .step_by(BLOCK)
            .map(|start| {
                let (rows, lines) = (rows.clone(), lines.clone());
                let range = start..(start + BLOCK).min(rows.len());
                let height = rows[range.clone()].iter().map(height).sum();
                view! {
                    <Block lazy=look.lazy height>
                        {rows[range.clone()].iter().map(|row| lines.row(*row)).collect_view()}
                    </Block>
                }
            })
            .collect_view()
    };
    // Enough for every line, so that the width does not change while scrolling.
    // not translated
    let width = move || file.with(|file| format!("calc({}ch + 6rem)", file.longest.min(2_100)));
    let digits = move || file.with(|file| file.last_number().max(100).to_string().len());
    let node = NodeRef::<html::Div>::new();
    let on_key = move |event: web_sys::KeyboardEvent| {
        let split = layout.get_untracked() == DiffLayout::Split;
        let taken = notes.is_some_and(|notes| {
            file.with_untracked(|file| {
                let first = file.first_change().unwrap_or(0);
                let side = split.then_some(Side::New);
                notes.on_key(&event, &file.path, side, first, file.lines.len())
            })
        });
        // Keys typed in a comment are not for the lines.
        if taken && event.target() == event.current_target() {
            event.prevent_default();
            event.stop_propagation();
            show_picked(node, notes);
        }
    };
    view! {
        <div
            class="hunks" node_ref=node tabindex="0" role="group"
            class:wrap=move || wrap.get() || layout.get() == DiffLayout::Split
            class:split=move || layout.get() == DiffLayout::Split
            aria-label=move || file.with(|file| {
                t!(
                    format!("Lines of {}", file.path),
                    format!("Lignes de {}", file.path)
                )
            })
            aria-keyshortcuts=notes.is_some_and(|notes| notes.allowed()).then_some("C")
            on:keydown=on_key
            on:pointerdown=move |event| {
                if let Some(notes) = notes {
                    file.with_untracked(|file| notes.on_press(&event, &file.path));
                }
            }
            on:pointerover=move |event| {
                if let Some(notes) = notes {
                    file.with_untracked(|file| notes.on_hover(&event, &file.path));
                }
            }
        >
            <div
                class="hunks-lines" style:--code-width=width
                style=("--digits", move || digits().to_string())
            >
                {blocks}
            </div>
        </div>
    }
}

/// Scrolls to the line the keyboard selected last.
fn show_picked(node: NodeRef<html::Div>, notes: Option<Notes>) {
    let end = notes.and_then(|notes| notes.picked.with_untracked(|p| p.as_ref().map(|p| p.end())));
    let line = end.and_then(|end| {
        let node = node.get_untracked()?;
        node.query_selector(&format!("[data-line=\"{end}\"]"))
            .ok()?
    });
    if let Some(line) = line {
        scroll_to(&line);
    }
}

impl Lines {
    fn row(&self, row: Row) -> AnyView {
        match row {
            Row::Gap(at) => self.gap(at),
            Row::Line(at) => self.unified(at),
            Row::Pair(old, new) => self.pair(old, new),
        }
    }

    fn gap(&self, at: usize) -> AnyView {
        let gap = self.file.gaps[at].clone();
        let hidden = gap.as_ref().and_then(|gap| gap.hidden());
        let text = match hidden {
            Some(1) => t!("1 unchanged line", "1 ligne inchangée").to_owned(),
            Some(count) => t!(
                format!("{count} unchanged lines"),
                format!("{count} lignes inchangées")
            ),
            None if self.look.on_more.is_some() => {
                t!("Show the lines below", "Voir les lignes suivantes").to_owned()
            }
            // Only a device that may read files can ask for them.
            None => t!("More of the file below", "La suite du fichier est plus bas").to_owned(),
        };
        let Some(on_more) = self.look.on_more else {
            return view! { <div class="gap-row"><span class="gap-text">{text}</span></div> }
                .into_any();
        };
        let arrow = |icon: Icon, label: &'static str, more: More| {
            view! {
                <button
                    type="button" class="gap-arrow" aria-label=label data-tip=label
                    on:click=move |_| on_more.run((at, more))
                ><Glyph icon/></button>
            }
        };
        let large = hidden.is_none_or(|hidden| hidden > STEP);
        let (first, last) = (at == 0, at == self.file.hunks.len());
        let arrows = if large {
            view! {
                {(!first).then(|| arrow(Icon::ChevronDown, t!("Show the next lines", "Voir les lignes suivantes"), More::Down(STEP)))}
                {(!last).then(|| arrow(Icon::ChevronUp, t!("Show the lines before", "Voir les lignes précédentes"), More::Up(STEP)))}
            }
            .into_any()
        } else {
            arrow(
                Icon::ChevronsUpDown,
                t!("Show all these lines", "Voir toutes ces lignes"),
                More::All,
            )
            .into_any()
        };
        let whole = if last && hidden.is_none() {
            More::Down(STEP)
        } else {
            More::All
        };
        view! {
            <div class="gap-row">
                <span class="gap-arrows">{arrows}</span>
                <button
                    type="button" class="gap-text"
                    on:click=move |_| on_more.run((at, whole))
                >{text}</button>
            </div>
        }
        .into_any()
    }

    /// The text of a line, with the matches of the search.
    fn code(&self, at: usize) -> AnyView {
        let hunks = &self.file.hunks;
        let of = hunks.partition_point(|hunk| hunk.at <= at) - 1;
        let first = hunks[of].at;
        let colours = self.colours[of].get_or_init(|| {
            let lines = &self.file.lines[first..first + hunks[of].len];
            colour_hunk(&self.language, lines)
        });
        let colours = colours[at - first].clone();
        let file = self.file.clone();
        let Some(find) = self.look.find else {
            return code(colours, &file.lines[at].text, &[]).into_any();
        };
        let marks = Memo::new({
            let file = file.clone();
            move |_| {
                let found = find.needle.with(|needle| needle.find(&file.lines[at].text));
                let now = if found.is_empty() {
                    None
                } else {
                    find.now.get()
                };
                let now = now.filter(|now| now.line == at && now.path == file.path);
                let mark = |range| Mark {
                    now: now.as_ref().is_some_and(|now| now.range == range),
                    range,
                };
                found.into_iter().map(mark).collect::<Vec<_>>()
            }
        });
        let text = move || marks.with(|marks| code(colours.clone(), &file.lines[at].text, marks));
        text.into_any()
    }

    fn picked(&self, side: Option<Side>, at: usize) -> impl Fn() -> bool + Clone + use<> {
        let (notes, file) = (self.look.notes, self.file.clone());
        move || notes.is_some_and(|notes| notes.has(&file.path, side, at))
    }

    fn unified(&self, at: usize) -> AnyView {
        let line = &self.file.lines[at];
        view! {
            <div class=row_class(line.kind) class:picked=self.picked(None, at) data-line=at>
                <Number kind=line.kind number=line.new.or(line.old)/>
                {self.code(at)}
            </div>
            {self.under(vec![at])}
        }
        .into_any()
    }

    fn pair(&self, old: Option<usize>, new: Option<usize>) -> AnyView {
        view! {
            <div class="pair">
                {self.half(old, Side::Old, |line| line.old)}
                {self.half(new, Side::New, |line| line.new)}
            </div>
            {self.under(old.into_iter().chain(new.filter(|_| new != old)).collect())}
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
                <Number kind=line.kind number=number(line)/>
                {self.code(at)}
            </div>
        }
        .into_any()
    }

    /// Comments left on these lines, and the box when the last selected one is here.
    fn under(&self, lines: Vec<usize>) -> Option<impl IntoView + use<>> {
        let notes = self.look.notes?;
        let file = self.file.clone();
        let comments = self.comments;
        let here = lines.clone();
        let waiting = Memo::new(move |_| {
            comments.with(|under| {
                let of_line = |at: &usize| under.get(at).cloned().unwrap_or_default();
                here.iter().flat_map(of_line).collect::<Comments>()
            })
        });
        let writing = {
            let file = file.clone();
            Memo::new(move |_| {
                let mut lines = lines.iter();
                lines.any(|at| notes.is_written_under(&file.path, *at))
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
        Some(view! {
            {move || waiting.get().into_iter().map(|(at, text)| {
                view! { <Waiting notes at text/> }
            }).collect_view()}
            {move || writing.get().then(|| view! { <CommentBox notes make/> })}
        })
    }
}

/// The number of a line, which says too what happened to it. Press it to comment.
#[component]
fn Number(kind: LineKind, number: Option<u32>) -> impl IntoView {
    let what = match kind {
        LineKind::Context => None,
        LineKind::Added => Some(t!("Added", "Ajoutée")),
        LineKind::Removed => Some(t!("Removed", "Supprimée")),
    };
    view! {
        <span class="ln">
            {what.map(|what| view! { <span class="unseen">{what}" "</span> })}
            {number.map(|number| number.to_string())}
        </span>
    }
}

fn row_class(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Context => "code-line",
        LineKind::Added => "code-line added",
        LineKind::Removed => "code-line removed",
    }
}

/// The element of a line of this file, once its block is on the page.
pub fn line_element(section: &web_sys::Element, line: usize) -> Option<web_sys::Element> {
    let found = section.query_selector(&format!("[data-line=\"{line}\"]"));
    found.ok().flatten()
}

/// The element that holds the row at this index, on the page or not yet.
pub fn block_element(section: &web_sys::Element, row: usize) -> Option<web_sys::Element> {
    let blocks = section.query_selector_all("[data-block]").ok()?;
    let block = blocks.item(u32::try_from(row / BLOCK).ok()?)?;
    block.dyn_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::diff::align::compare;

    #[test]
    fn comments_go_under_the_last_line_they_are_about() {
        let model = FileModel::new(compare("a", "1\n2\n3\n", "1\nx\ny\n3\n"));
        // 1, -2, +x, +y, 3
        let comment = |end_line, excerpt: &str| ReviewComment {
            path: "a".into(),
            start_line: 1,
            end_line,
            excerpt: excerpt.into(),
            text: String::new(),
        };
        assert_eq!(place(&model.lines, &comment(2, "-2")), Some(1));
        assert_eq!(place(&model.lines, &comment(3, "-2\n+x\n+y")), Some(3));
        assert_eq!(place(&model.lines, &comment(1, "1")), Some(0));
        assert_eq!(place(&model.lines, &comment(9, "?")), None);
        assert_eq!(place(&[], &comment(1, "1")), None);
    }
}

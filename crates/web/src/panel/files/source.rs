//! The text of a file with its colours and line numbers. A see-through text field lies over
//! the code, so that the text can be edited where it is read: both must wrap alike, which
//! `styles/files.css` sees to.

use super::edit::File;
use super::text::{from_utf16, indent, indent_lines, margin, to_utf16};
use crate::highlight::Highlighter;
use crate::panel::code::{Mark, comment, language, whole_line};
use crate::panel::diff::find::Needle;
use crate::panel::diff::model::columns;
use crate::panel::find::{FindBar, step};
use crate::panel::lazy::{Block, Lazy};
use crate::panel::notes::{CommentBox, Notes};
use crate::panel::{once_there, to_center};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{DiffLine, LineKind, ThreadId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;
use wasm_bindgen::JsCast;

/// Lines mounted and coloured together.
const PIECE: usize = 50;
/// Matches counted at most, so that a single letter does not hold the page.
const MAX_HITS: usize = 5_000;

/// Some lines of the text.
#[derive(Clone, Debug)]
struct Piece {
    /// Index of its first line.
    first: usize,
    /// Its lines, without the break after the last one.
    text: Arc<str>,
    /// What the lines before it leave open, such as a comment.
    start: Highlighter,
    longest: usize,
    /// Of `text` and `start`.
    hash: u64,
}

impl PartialEq for Piece {
    fn eq(&self, other: &Self) -> bool {
        (self.first, self.hash) == (other.first, other.hash)
    }
}

/// What a piece leaves open and the length of its longest line, by hash.
type Known = HashMap<u64, (Highlighter, usize)>;

/// Cuts a text in pieces. Those that did not change are not read again.
fn pieces(text: &str, language: &str, known: &mut Known) -> Vec<Piece> {
    let mut start = Highlighter::new(language);
    let mut next = Known::new();
    let mut out = Vec::new();
    let mut rest = Some(text);
    while let Some(text) = rest {
        let end = text.match_indices('\n').nth(PIECE - 1).map(|(at, _)| at);
        let piece = &text[..end.unwrap_or(text.len())];
        rest = end.map(|end| &text[end + 1..]);
        let mut hasher = DefaultHasher::new();
        (piece, start).hash(&mut hasher);
        let hash = hasher.finish();
        let (after, longest) = known.get(&hash).copied().unwrap_or_else(|| {
            let mut colours = start;
            let mut longest = 0;
            for line in piece.split('\n') {
                colours.line(line);
                longest = longest.max(columns(line));
            }
            (colours, longest)
        });
        next.insert(hash, (after, longest));
        out.push(Piece {
            first: out.len() * PIECE,
            text: piece.into(),
            start,
            longest,
            hash,
        });
        start = after;
    }
    *known = next;
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Hit {
    line: usize,
    /// In bytes.
    range: Range<usize>,
}

fn hits(text: &str, needle: &Needle) -> Vec<Hit> {
    if needle.is_empty() {
        return Vec::new();
    }
    let lines = text.split('\n').enumerate();
    let of_line = |(line, text): (usize, &str)| {
        let found = needle.find(text).into_iter();
        found.map(move |range| Hit { line, range })
    };
    lines.flat_map(of_line).take(MAX_HITS).collect()
}

/// The search of an open file.
#[derive(Clone, Copy)]
struct Find {
    open: RwSignal<bool>,
    asked: RwSignal<u32>,
    query: RwSignal<String>,
    needle: Memo<Needle>,
    found: Memo<Vec<Hit>>,
    at: RwSignal<Option<usize>>,
}

impl Find {
    fn new(file: File) -> Self {
        let (open, query) = (RwSignal::new(false), RwSignal::new(String::new()));
        let needle = Memo::new(move |_| {
            if open.get() {
                query.with(|query| Needle::new(query))
            } else {
                Needle::default()
            }
        });
        Self {
            open,
            asked: RwSignal::new(0),
            query,
            needle,
            found: Memo::new(move |_| {
                needle.with(|needle| file.draft.with(|draft| hits(&draft.text, needle)))
            }),
            at: RwSignal::new(None),
        }
    }

    fn now(self) -> Option<Hit> {
        let at = self.at.get()?;
        self.found.with(|found| found.get(at).cloned())
    }
}

thread_local! {
    /// How far down each file was left.
    static LEFT: RefCell<HashMap<(ThreadId, String), i32>> = RefCell::default();
}

/// `Copy`: hand it to the rows.
#[derive(Clone, Copy)]
struct Source {
    file: File,
    lazy: Lazy,
    notes: Notes,
    find: Find,
    pieces: Memo<Vec<Piece>>,
    /// Index of the line that was asked for.
    aimed: RwSignal<Option<usize>>,
    field: NodeRef<html::Textarea>,
    lines: NodeRef<html::Div>,
}

impl Source {
    /// Scrolls to a line.
    fn go_to(self, line: usize) {
        self.aimed.set(Some(line));
        let last_block = StoredValue::new(None::<usize>);
        once_there(20, move || {
            let Some(Some(root)) = self.lazy.root.try_get_untracked() else {
                return true;
            };
            let row = root.query_selector(&format!("[data-line=\"{line}\"]"));
            if let Some(row) = row.ok().flatten() {
                to_center(&row);
                return true;
            }
            let blocks = root.query_selector_all("[data-block]").ok();
            let piece = line / PIECE;
            let block = blocks.and_then(|blocks| blocks.item(u32::try_from(piece).ok()?));
            if let Some(block) = block.and_then(|block| block.dyn_into::<web_sys::Element>().ok())
                && last_block.get_value() != Some(piece)
            {
                last_block.set_value(Some(piece));
                block.scroll_into_view();
            }
            false
        });
    }

    fn step(self, forward: bool) {
        let count = self.find.found.with_untracked(Vec::len);
        let at = step(self.find.at.get_untracked(), count, forward);
        self.find.at.set(at);
        if let Some(hit) = untrack(|| self.find.now()) {
            self.go_to(hit.line);
        }
    }

    /// The lines the selection of the field touches.
    fn selected(self) -> Option<(usize, usize)> {
        let field = self.field.get_untracked()?;
        let (from, to) = (field.selection_start().ok()??, field.selection_end().ok()??);
        self.file.draft.with_untracked(|draft| {
            let line = |units: u32| {
                let at = from_utf16(&draft.text, units as usize);
                draft.text[..at].matches('\n').count()
            };
            let (first, last) = (line(from), line(to));
            // A selection that ends before the first letter of a line leaves that line out.
            let at = from_utf16(&draft.text, to as usize);
            let is_past = last > first && draft.text[..at].ends_with('\n');
            Some((first, if is_past { last - 1 } else { last }))
        })
    }

    fn comment_on_selection(self) {
        if let Some((from, to)) = self.selected() {
            self.file
                .path
                .with_value(|path| self.notes.write(path, from, to));
        }
    }

    fn on_key(self, event: &web_sys::KeyboardEvent) {
        if event.is_composing() {
            return;
        }
        let primary = event.ctrl_key() || event.meta_key();
        let plain = !primary && !event.alt_key() && !event.shift_key();
        let editable = untrack(|| self.file.is_editable());
        let taken = match event.key().as_str() {
            "s" | "S" if primary && !event.shift_key() => {
                self.file.save();
                true
            }
            // not translated
            "Tab" if plain && editable => self.indent(),
            "Enter" if plain && editable => self.break_line(),
            _ => false,
        };
        if taken {
            event.prevent_default();
            event.stop_propagation();
        }
    }

    fn indent(self) -> bool {
        let Some(field) = self.field.get_untracked() else {
            return false;
        };
        let Some((from, to)) = selection(&field) else {
            return false;
        };
        let text = field.value();
        let unit = indent(&text);
        let (from, to) = (from_utf16(&text, from), from_utf16(&text, to));
        let Some((start, end, lines)) = indent_lines(&text, from, to, unit) else {
            insert(unit);
            return true;
        };
        let (start, end) = (to_utf16(&text, start), to_utf16(&text, end));
        let _ = field.set_selection_range(start as u32, end as u32);
        insert(&lines);
        let end = start + lines.encode_utf16().count();
        let _ = field.set_selection_range(start as u32, end as u32);
        true
    }

    /// A new line starts where the last one did.
    fn break_line(self) -> bool {
        let Some(field) = self.field.get_untracked() else {
            return false;
        };
        let Some((from, _)) = selection(&field) else {
            return false;
        };
        let text = field.value();
        let margin = margin(&text, from_utf16(&text, from));
        if margin.is_empty() {
            return false;
        }
        insert(&format!("\n{margin}"));
        true
    }
}

fn selection(field: &web_sys::HtmlTextAreaElement) -> Option<(usize, usize)> {
    let from = field.selection_start().ok()??;
    let to = field.selection_end().ok()??;
    Some((from as usize, to as usize))
}

/// Types into the focused field, so that the browser can undo it.
fn insert(text: &str) {
    if let Ok(document) = document().dyn_into::<web_sys::HtmlDocument>() {
        let _ = document.exec_command_with_show_ui_and_value("insertText", false, text);
    }
}

/// The text of a file, to read, edit and comment.
#[component]
pub fn SourceView(
    file: File,
    /// The line to go to, taken once it is on screen. The first one is 1.
    goal: RwSignal<Option<u32>>,
    /// Set to true to comment on the selected lines.
    commenting: RwSignal<bool>,
) -> impl IntoView {
    let app = file.app;
    let lang = file.path.with_value(|path| language(path));
    let known = StoredValue::new(Known::new());
    let source = Source {
        file,
        lazy: Lazy::default(),
        notes: file.thread_id.with_value(|id| Notes::new(app, id)),
        find: Find::new(file),
        pieces: Memo::new(move |_| {
            file.draft.with(|draft| {
                known
                    .try_update_value(|known| pieces(&draft.text, &lang, known))
                    .unwrap_or_default()
            })
        }),
        aimed: RwSignal::new(None),
        field: NodeRef::new(),
        lines: NodeRef::new(),
    };
    let find = source.find;
    scroll(source, goal);
    Effect::new(move || {
        if commenting.get() {
            commenting.set(false);
            source.comment_on_selection();
        }
    });
    // Typing goes to the first match.
    Effect::new(move |before: Option<()>| {
        find.needle.track();
        find.at.set(None);
        if before.is_some() && find.needle.with_untracked(|needle| !needle.is_empty()) {
            source.step(true);
        }
    });
    let on_key = move |event: web_sys::KeyboardEvent| {
        let primary = (event.ctrl_key() || event.meta_key()) && !event.alt_key();
        if primary && !event.shift_key() && event.key().eq_ignore_ascii_case("f") {
            event.prevent_default();
            event.stop_propagation();
            find.open.set(true);
            find.asked.update(|times| *times += 1);
        }
    };
    let remember = move |_| {
        if let Some(root) = source.lazy.root.get_untracked() {
            let key = (file.thread_id.get_value(), file.path.get_value());
            LEFT.with_borrow_mut(|left| left.insert(key, root.scroll_top()));
        }
    };
    view! {
        <div class="source-main" data-keys="find" on:keydown=on_key>
            <Show when=move || find.open.get()>
                <FindBar
                    label={t!("Find in file", "Rechercher dans le fichier")} query=find.query asked=find.asked at=find.at
                    count=Signal::derive(move || find.found.with(Vec::len))
                    on_step=move |forward| source.step(forward)
                    on_close=move |()| find.open.set(false)
                />
            </Show>
            <div class="source" node_ref=source.lazy.root tabindex="-1" on:scroll=remember>
                <Lines source/>
            </div>
        </div>
    }
}

/// Goes to the line asked for, or else to where the file was left.
fn scroll(source: Source, goal: RwSignal<Option<u32>>) {
    let file = source.file;
    let left = LEFT.with_borrow(|left| {
        let key = (file.thread_id.get_value(), file.path.get_value());
        left.get(&key).copied()
    });
    Effect::new(move |before: Option<()>| {
        let asked = goal.get();
        let Some(root) = source.lazy.root.get() else {
            return;
        };
        if let Some(line) = asked {
            goal.set(None);
            let last = source
                .file
                .draft
                .with_untracked(|draft| draft.text.matches('\n').count());
            source.go_to((line.max(1) as usize - 1).min(last));
        } else if let (None, Some(left)) = (before, left) {
            root.set_scroll_top(left);
        }
    });
}

#[component]
fn Lines(source: Source) -> impl IntoView {
    let Source {
        file,
        notes,
        pieces,
        aimed,
        ..
    } = source;
    let wrap = file.app.prefs.memo(|p| p.wrap_code);
    let count = Memo::new(move |_| {
        pieces.with(|pieces| {
            pieces
                .last()
                .map_or(1, |last| last.first + last.text.split('\n').count())
        })
    });
    let width = move || {
        let longest = pieces.with(|pieces| pieces.iter().map(|piece| piece.longest).max());
        // not translated
        format!("calc({}ch + 6rem)", longest.unwrap_or(0))
    };
    let editable = Memo::new(move |_| file.is_editable());
    let path = move || file.path.get_value();
    let field_label = move || {
        t!(
            format!("Text of {}", path()),
            format!("Texte de {}", path())
        )
    };
    view! {
        <div
            class="source-lines hunks-lines" class:wrap=wrap node_ref=source.lines
            style:--code-width=width
            style=("--digits", move || count.get().max(100).to_string().len().to_string())
            on:pointerdown=move |event| {
                aimed.set(None);
                notes.on_press(&event, &path());
            }
            on:pointerover=move |event| notes.on_hover(&event, &path())
        >
            <For each=move || pieces.get() key=|piece| (piece.first, piece.hash) let:piece>
                <PieceView source piece/>
            </For>
            <textarea
                class="source-field" node_ref=source.field aria-label=field_label
                aria-describedby="source-help" spellcheck="false" autocapitalize="none" autocomplete="off"
                readonly=move || !editable.get()
                prop:value=move || file.draft.with(|draft| draft.text.clone())
                on:input=move |event| {
                    aimed.set(None);
                    file.type_in(event_target_value(&event));
                }
                on:keydown=move |event| source.on_key(&event)
            ></textarea>
            <span class="unseen" id="source-help">
                {move || if editable.get() {
                    t!("Edits save on their own. Tab indents, Shift+Tab leaves the text.", "Les modifications s’enregistrent seules. Tab indente, Maj+Tab sort du texte.")
                } else {
                    t!("Read-only.", "Lecture seule.")
                }}
            </span>
            <Comment source/>
        </div>
    }
}

#[component]
fn PieceView(source: Source, piece: Piece) -> impl IntoView {
    // A last empty line would not be drawn without the break after it.
    let far = {
        let text = format!("{}\n", piece.text);
        move || view! { <div class="source-far">{text.clone()}</div> }
    };
    let rows = move || {
        let mut colours = piece.start;
        let lines = piece.text.split('\n').enumerate();
        lines
            .map(|(at, text)| row(source, piece.first + at, text, &mut colours))
            .collect_view()
    };
    view! { <Block lazy=source.lazy far>{rows()}</Block> }
}

fn row(source: Source, at: usize, text: &str, colours: &mut Highlighter) -> impl IntoView + use<> {
    let (file, notes, find) = (source.file, source.notes, source.find);
    let number = u32::try_from(at + 1).unwrap_or(u32::MAX);
    let picked = move || file.path.with_value(|path| notes.has(path, None, at));
    let aimed = move || source.aimed.get() == Some(at);
    let noted = Memo::new(move |_| {
        let waiting = file.path.with_value(|path| notes.waiting(path));
        waiting
            .iter()
            .any(|(_, note)| (note.start_line..=note.end_line).contains(&number))
    });
    let text: Arc<str> = text.into();
    let marks = {
        let text = text.clone();
        Memo::new(move |_| {
            let found = find.needle.with(|needle| needle.find(&text));
            let now = if found.is_empty() { None } else { find.now() };
            let mark = |range| Mark {
                now: now
                    .as_ref()
                    .is_some_and(|now| now.line == at && now.range == range),
                range,
            };
            found.into_iter().map(mark).collect::<Vec<_>>()
        })
    };
    let runs = colours.line(&text);
    view! {
        <div class="code-line" class:picked=picked class:aimed=aimed data-line=at>
            <span
                class="ln" class:noted=noted
                data-tip=move || noted.get().then_some(t!("A comment on this line waits in your message", "Un commentaire sur cette ligne attend dans votre message"))
            >{number}</span>
            {move || marks.with(|marks| whole_line(runs.clone(), marks))}
        </div>
    }
}

/// The comment being written, over the code under its lines: between them it would push the
/// code away from the text of the field.
#[component]
fn Comment(source: Source) -> impl IntoView {
    let (file, notes) = (source.file, source.notes);
    let last = Memo::new(move |_| {
        let is_writing = notes.writing.get();
        notes
            .picked
            .with(|picked| picked.as_ref().filter(|_| is_writing).map(|p| p.last()))
    });
    let top = RwSignal::new(0.0);
    Effect::new(move || {
        let (Some(last), Some(lines)) = (last.get(), source.lines.get_untracked()) else {
            return;
        };
        let row = lines.query_selector(&format!("[data-line=\"{last}\"]"));
        if let Some(row) = row.ok().flatten() {
            let bottom = row.get_bounding_client_rect().bottom();
            top.set(bottom - lines.get_bounding_client_rect().top());
        }
    });
    let make = Callback::new(move |text: String| {
        let picked = notes.picked.get_untracked()?;
        let lines: Vec<DiffLine> = file.draft.with_untracked(|draft| {
            let lines = (1..).zip(draft.text.split('\n'));
            let picked = lines
                .skip(*picked.lines().start())
                .take(picked.lines().count());
            let line = |(number, text): (u32, &str)| DiffLine {
                kind: LineKind::Context,
                old: None,
                new: Some(number),
                text: text.to_owned(),
            };
            picked.map(line).collect()
        });
        let lines: Vec<&DiffLine> = lines.iter().collect();
        file.path.with_value(|path| comment(path, &lines, &text))
    });
    move || {
        last.get().map(|_| {
            view! {
                <div class="source-comment" style:top=move || format!("{}px", top.get())>
                    <CommentBox notes make/>
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str) -> Vec<Piece> {
        pieces(text, "rs", &mut Known::new())
    }

    #[test]
    fn pieces_hold_every_line() {
        for lines in [1, PIECE, PIECE + 1, PIECE * 2, PIECE * 2 + 1] {
            let text = vec!["é"; lines].join("\n");
            let cut = cut(&text);
            assert_eq!(cut.len(), lines.div_ceil(PIECE), "{lines}");
            let joined: Vec<&str> = cut.iter().map(|piece| &*piece.text).collect();
            assert_eq!(joined.join("\n"), text);
        }
        assert_eq!(cut("").len(), 1);
        // The line after the last break belongs to the text field too.
        let ended = cut(&"a\n".repeat(PIECE));
        assert_eq!(
            (ended.len(), ended[1].first, &*ended[1].text),
            (2, PIECE, "")
        );
    }

    #[test]
    fn a_comment_reaches_the_next_pieces() {
        let text = format!("/* open\n{}", "still\n".repeat(PIECE * 2));
        let mut known = Known::new();
        let first = pieces(&text, "rs", &mut known);
        assert_eq!(first[0].start, Highlighter::new("rs"));
        assert!(first[1].start != first[0].start && first[1].start == first[2].start);
        // Closed on the first line, it no longer does, though the others did not change.
        let closed = pieces(&text.replacen("open", "o */", 1), "rs", &mut known);
        assert!(closed[1].start == first[0].start && closed[1] != first[1]);
    }

    #[test]
    fn matches_say_their_line() {
        let hit = |line, range| Hit { line, range };
        let found = hits("été\n\nX été Été", &Needle::new("Été"));
        assert_eq!(found, [hit(0, 0..5), hit(2, 2..7), hit(2, 8..13)]);
        assert!(hits("a", &Needle::default()).is_empty());
    }
}

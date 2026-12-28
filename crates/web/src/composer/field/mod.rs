//! The field a message is written in: text with chips for files and skills, Markdown that
//! shows as it is typed, and blocks of code. Styles: `styles/composer.css`, `styles/markup.css`.
//!
//! The text is a plain `String`, the page only shows it. Typing a letter in a text is left
//! to the browser, with its spelling checker and input methods, and checked afterwards.
//! Whatever changes the shape of the message is prevented, applied to the text and drawn again.

mod dom;
mod draw;
mod glide;
mod history;
mod layout;
mod lists;
mod spot;
mod typing;
mod view;

pub use view::{Completion, FieldView};

use super::text::token_at;
use dom::Reading;
use draw::Drawing;
use history::{Change, History, Moment};
use layout::{Block, Edited, Known};
use leptos::html;
use leptos::prelude::*;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, KeyboardEvent};

#[derive(Default)]
struct Inner {
    /// The text on the page.
    shown: String,
    history: History,
    known: Known,
    composing: bool,
    /// How things were before the composition under way.
    before: Option<(Moment, Change)>,
    /// What the browser was left to write, until it says it did.
    pending: Option<typing::Pending>,
    drawing: Drawing,
    /// `shown` cut into blocks, until it or `known` changes.
    blocks: Option<Rc<Vec<Block>>>,
    /// The last cut that stopped being true, to cut again from: a text, its blocks and the
    /// start of the word typed then.
    stale: Option<(String, Rc<Vec<Block>>, Option<usize>)>,
    /// The page as last read, until it changes.
    reading: Option<Reading>,
    observer: Option<web_sys::MutationObserver>,
}

impl Inner {
    /// The blocks are no more those of `shown`, which was `text` when they were cut.
    fn outdate(&mut self, text: String) {
        if let Some(blocks) = self.blocks.take() {
            self.stale = Some((text, blocks, self.known.typing));
        }
    }
}

/// The field and what can be done to it from outside. `Copy`, made with [`Field::new`] and
/// shown by [`FieldView`].
#[derive(Clone, Copy)]
pub struct Field {
    node: NodeRef<html::Div>,
    pub text: RwSignal<String>,
    /// The selection, as bytes of the text. Stays where it was when the focus leaves.
    pub selection: RwSignal<Range<usize>>,
    pub focused: RwSignal<bool>,
    /// Where the mention being typed starts. A mention that became a chip is not typed any
    /// more, even with the caret next to it.
    pub typing: RwSignal<Option<usize>>,
    inner: StoredValue<Inner, LocalStorage>,
    /// The caret that is drawn over the text.
    glide: glide::Glide,
}

impl Field {
    pub fn new(text: RwSignal<String>) -> Self {
        let end = text.with_untracked(String::len);
        Self {
            node: NodeRef::new(),
            text,
            selection: RwSignal::new(end..end),
            focused: RwSignal::new(false),
            typing: RwSignal::new(None),
            inner: StoredValue::new_local(Inner::default()),
            glide: glide::Glide::new(),
        }
    }

    fn element(&self) -> Option<HtmlElement> {
        self.node
            .try_get_untracked()
            .flatten()
            .map(|div| div.unchecked_into())
    }

    pub fn focus(&self) {
        if let Some(element) = self.element() {
            crate::ui::refocus(Some(&element));
            self.place(&element);
        }
    }

    pub fn blur(&self) {
        if let Some(element) = self.element() {
            let _ = element.blur();
        }
    }

    pub fn is_composing(&self) -> bool {
        self.inner
            .try_with_value(|inner| inner.composing)
            .unwrap_or_default()
    }

    /// Names that are chips although they do not look like a path or are not known yet.
    pub fn know_path(&self, path: &str) {
        self.inner.update_value(|inner| {
            inner.known.paths.insert(path.to_owned());
            // Other chips for the same lines: they are all to be read again.
            inner.blocks = None;
            inner.stale = None;
        });
    }

    pub fn know_skills(&self, names: HashSet<String>) {
        self.inner.update_value(|inner| {
            inner.known.skills = names;
            inner.blocks = None;
            inner.stale = None;
        });
        self.redraw();
    }

    /// Replaces a range of bytes, as a pick or a paste does, and puts the caret after it.
    pub fn edit(&self, range: Range<usize>, with: &str) {
        let edited = self.with_layout(|text, blocks| layout::splice(text, blocks, range, with));
        self.set_typing(None);
        self.commit(edited, Change::Other);
        self.follow_typing();
    }

    /// Replaces everything, as walking through earlier messages does.
    pub fn set(&self, text: String) {
        let caret = text.len();
        self.set_typing(None);
        self.commit(Edited { text, caret }, Change::Other);
    }

    /// Whether Enter belongs to the text here: in a block of code, or right after a fence
    /// that opens one.
    pub fn keeps_enter(&self) -> bool {
        let caret = self.selection.get_untracked().start;
        self.with_layout(|text, blocks| {
            let line = &text[text[..caret].rfind('\n').map_or(0, |at| at + 1)..];
            let line = &line[..line.find('\n').unwrap_or(line.len())];
            layout::code_around(blocks, caret).is_some()
                || (line.starts_with("```") && layout::opening(line).is_some())
        })
    }

    pub fn break_line(&self) {
        let range = self.selection.get_untracked();
        let edited = self.with_layout(|text, blocks| layout::line_break(text, blocks, range));
        self.commit(edited, Change::Other);
        self.follow_typing();
    }

    fn set_typing(&self, typing: Option<usize>) {
        self.inner.update_value(|inner| {
            if inner.known.typing != typing {
                if inner.blocks.is_some() {
                    inner.outdate(inner.shown.clone());
                }
                inner.known.typing = typing;
            }
        });
        if self.typing.get_untracked() != typing {
            self.typing.set(typing);
        }
    }

    fn set_shown(&self, text: &str) {
        self.inner.update_value(|inner| {
            if inner.shown != text {
                let was = std::mem::replace(&mut inner.shown, text.to_owned());
                inner.outdate(was);
            }
        });
    }

    fn blocks(&self) -> Rc<Vec<Block>> {
        self.inner
            .try_update_value(|inner| {
                let cut = inner.blocks.take().unwrap_or_else(|| {
                    Rc::new(match inner.stale.take() {
                        Some((text, blocks, typing)) => {
                            let before = layout::Before {
                                text: &text,
                                blocks: &blocks,
                                typing,
                            };
                            layout::reblocks(&inner.shown, &inner.known, before)
                        }
                        None => layout::blocks(&inner.shown, &inner.known),
                    })
                });
                inner.blocks = Some(cut.clone());
                cut
            })
            .unwrap_or_default()
    }

    fn with_layout<T>(&self, read: impl FnOnce(&str, &[Block]) -> T) -> T {
        let blocks = self.blocks();
        self.inner.with_value(|inner| read(&inner.shown, &blocks))
    }

    /// Reads the page, or takes what was read when it did not change since.
    fn with_reading<T>(&self, element: &Element, f: impl FnOnce(&Reading) -> T) -> T {
        let reading = self.take_reading(element);
        let out = f(&reading);
        self.inner
            .update_value(|inner| inner.reading = Some(reading));
        out
    }

    fn take_reading(&self, element: &Element) -> Reading {
        self.inner
            .try_update_value(|inner| inner.reading.take())
            .flatten()
            .unwrap_or_else(|| dom::read(element))
    }

    fn moment(&self) -> Moment {
        Moment {
            text: self.inner.with_value(|inner| inner.shown.clone()),
            selection: self.selection.get_untracked(),
        }
    }

    fn record(&self, before: Moment, change: Change) {
        self.inner.update_value(|inner| {
            inner.history.record(before, change, crate::clock::now());
        });
    }

    /// Applies a change that can be undone.
    fn commit(&self, edited: Edited, change: Change) {
        let before = self.moment();
        if edited.text != before.text {
            self.record(before, change);
        }
        self.show(edited.text, edited.caret..edited.caret);
    }

    /// Shows a text and puts the selection.
    fn show(&self, text: String, selection: Range<usize>) {
        self.inner.update_value(|inner| inner.pending = None);
        self.set_shown(&text);
        self.redraw();
        self.selection.set(selection);
        if self.text.with_untracked(|now| *now != text) {
            self.text.set(text);
        }
        if let Some(element) = self.element().filter(|_| self.focused.get_untracked()) {
            self.place(&element);
        }
        self.move_caret();
    }

    fn redraw(&self) {
        let Some(element) = self.element() else {
            return;
        };
        if self.is_composing() {
            return;
        }
        let blocks = self.blocks();
        // Taken out: removing a list of languages that has the focus calls back into us.
        let Some((mut drawing, text)) = self
            .inner
            .try_update_value(|inner| (std::mem::take(&mut inner.drawing), inner.shown.clone()))
        else {
            return;
        };
        let changed = drawing.draw(&element, &text, blocks);
        self.inner.update_value(|inner| {
            inner.drawing = drawing;
            if changed {
                inner.reading = None;
            }
        });
        self.forget_mutations();
    }

    /// What we did to the page is no news.
    fn forget_mutations(&self) {
        self.inner.with_value(|inner| {
            if let Some(observer) = &inner.observer {
                observer.take_records();
            }
        });
    }

    /// Puts the caret of the page where ours is, and brings it into view.
    fn place(&self, element: &HtmlElement) {
        let range = self.selection.get_untracked();
        self.with_reading(element, |reading| {
            dom::select(reading, &range);
            dom::reveal(element, reading, range.end);
        });
        if element.scroll_height() > element.client_height() {
            self.reveal_again();
        }
    }

    /// Lines out of sight have a guessed height until they are drawn, after the scroll that
    /// brings them in: the caret may stand out of view by then.
    fn reveal_again(&self) {
        let field = *self;
        request_animation_frame(move || {
            request_animation_frame(move || {
                let element = field.element().filter(|_| !field.is_composing());
                let Some((element, selection)) = element.zip(field.selection.try_get_untracked())
                else {
                    return;
                };
                field.with_reading(&element, |reading| {
                    dom::reveal(&element, reading, selection.end);
                });
            });
        });
    }

    /// A word that begins like a mention stays text while the caret is in it.
    fn follow_typing(&self) {
        let caret = self.selection.get_untracked();
        let typing = self.with_layout(|text, _| {
            token_at(text, caret.start)
                .filter(|token| text[token.start..].starts_with(['@', '$']))
                .map(|token| token.start)
        });
        let was = self.inner.with_value(|inner| inner.known.typing);
        let is_chip = typing.is_some_and(|start| {
            self.with_layout(|_, blocks| layout::whole_chips(blocks, start..start + 1).len() > 1)
        });
        // A chip the caret comes next to stays one.
        let next = typing.filter(|_| was == typing || !is_chip);
        if next != was {
            self.set_typing(next);
        }
    }

    /// Follows the caret of the page.
    fn follow_selection(&self) {
        let Some(element) = self.element().filter(|_| !self.is_composing()) else {
            return;
        };
        let found = self.with_reading(&element, |reading| dom::selection(&element, reading));
        let Some(selection) = found else {
            self.move_caret();
            return;
        };
        let is_new = self.selection.with_untracked(|now| *now != selection);
        if is_new {
            self.selection.set(selection);
        }
        // Between the lines a browser would write a line of its own: into the nearest text.
        if dom::is_between_lines(&element) {
            self.place(&element);
        }
        if is_new {
            self.leave_word();
        }
        self.move_caret();
    }

    /// The caret left the word that was being typed: it can become a chip.
    fn leave_word(&self) {
        let was = self.inner.with_value(|inner| inner.known.typing);
        if was.is_none() {
            return;
        }
        let caret = self.selection.get_untracked();
        let here = self.with_layout(|text, _| token_at(text, caret.start).map(|token| token.start));
        if here == was && self.focused.get_untracked() {
            return;
        }
        self.set_typing(None);
        self.redraw();
        if let Some(element) = self.element().filter(|_| self.focused.get_untracked()) {
            self.place(&element);
        }
    }

    pub fn undo(&self) {
        self.travel(History::undo);
    }

    pub fn redo(&self) {
        self.travel(History::redo);
    }

    fn travel(&self, step: impl FnOnce(&mut History, Moment) -> Option<Moment>) {
        if self.is_composing() {
            return;
        }
        let now = self.moment();
        self.set_typing(None);
        let moment = self
            .inner
            .try_update_value(|inner| step(&mut inner.history, now))
            .flatten();
        if let Some(moment) = moment {
            self.show(moment.text, moment.selection);
        }
    }

    /// The keys that belong to the text itself. True when the key was taken.
    pub fn on_key(&self, event: &KeyboardEvent, mac: bool) -> bool {
        let primary = if mac {
            event.meta_key()
        } else {
            event.ctrl_key()
        };
        let key = event.key().to_lowercase();
        let taken = match key.as_str() {
            _ if event.is_composing() => false,
            "z" if primary && !event.alt_key() => {
                if event.shift_key() {
                    self.redo();
                } else {
                    self.undo();
                }
                true
            }
            "y" if primary && !mac && !event.shift_key() && !event.alt_key() => {
                self.redo();
                true
            }
            "tab" if !primary && !event.alt_key() => self.indent(event.shift_key()),
            "arrowdown" | "arrowup" if !primary && !event.alt_key() && !event.shift_key() => {
                self.leave_code(key == "arrowdown")
            }
            _ => false,
        };
        if taken {
            event.prevent_default();
        }
        taken
    }

    /// Tab in a block of code or in a list.
    fn indent(&self, back: bool) -> bool {
        let range = self.selection.get_untracked();
        let moved = self.with_layout(|text, blocks| {
            let code = layout::code_around(blocks, range.start).and_then(|block| {
                let Block::Code { body, .. } = block else {
                    return None;
                };
                if range.end > body.end {
                    return None;
                }
                let inside = range.start - body.start..range.end - body.start;
                let (code, kept) = layout::indent(&text[body.clone()], inside, back);
                let text = format!("{}{code}{}", &text[..body.start], &text[body.end..]);
                Some((text, kept.start + body.start..kept.end + body.start))
            });
            code.or_else(|| layout::shift(text, blocks, range.clone(), back))
        });
        let Some((text, selection)) = moved else {
            return false;
        };
        let before = self.moment();
        if before.text != text {
            self.record(before, Change::Other);
        }
        self.show(text, selection);
        true
    }

    /// An arrow out of a block of code with nothing on that side makes a line to go to.
    fn leave_code(&self, down: bool) -> bool {
        let caret = self.selection.get_untracked().start;
        let edited = self.with_layout(|text, blocks| {
            let (at, body) = blocks
                .iter()
                .enumerate()
                .find_map(|(at, block)| match block {
                    Block::Code { body, .. } if body.start <= caret && caret <= body.end => {
                        Some((at, body))
                    }
                    _ => None,
                })?;
            if down {
                let last = at + 1 == blocks.len() && !text[caret..body.end].contains('\n');
                last.then(|| Edited {
                    text: format!("{text}\n"),
                    caret: text.len() + 1,
                })
            } else {
                let first = at == 0 && !text[body.start..caret].contains('\n');
                first.then(|| Edited {
                    text: format!("\n{text}"),
                    caret: 0,
                })
            }
        });
        let found = edited.is_some();
        if let Some(edited) = edited {
            self.commit(edited, Change::Other);
        }
        found
    }

    fn selected(&self) -> Option<String> {
        let range = self.selection.get_untracked();
        (!range.is_empty()).then(|| self.with_layout(|text, _| text[range].to_owned()))
    }

    /// Changes the language of the block a list of languages belongs to.
    fn set_language(&self, list: &Element) {
        let Some((root, block)) = self
            .element()
            .zip(list.closest(&format!("[{}]", dom::LANGUAGE)).ok().flatten())
        else {
            return;
        };
        let children = root.children();
        let at = (0..children.length()).find(|at| children.item(*at).as_ref() == Some(&block));
        let language = js_sys::Reflect::get(list, &"value".into())
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_default();
        let edited = self.with_layout(|text, blocks| {
            let Block::Code { range, body, .. } = blocks.get(at? as usize)? else {
                return None;
            };
            let block = layout::fenced(&language, &text[body.clone()]);
            Some(Edited {
                text: format!("{}{block}{}", &text[..range.start], &text[range.end..]),
                caret: range.start + 3 + language.len() + 1 + body.len(),
            })
        });
        if let Some(edited) = edited {
            self.commit(edited, Change::Other);
            self.focus();
        }
    }
}

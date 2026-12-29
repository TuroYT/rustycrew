//! What the keyboard does to the field.

use super::dom::{self, Expected, Reading};
use super::history::{Change, Moment};
use super::layout::{self, Block, Known};
use super::{Field, token_at};
use leptos::prelude::*;
use std::ops::Range;
use std::rc::Rc;
use web_sys::{InputEvent, Node};

/// A change left to the browser, and how things are once it made it.
pub struct Pending {
    expected: Expected,
    /// The page as it was, to take the change over.
    reading: Reading,
    text: String,
    caret: usize,
    blocks: Rc<Vec<Block>>,
    before: Moment,
    change: Change,
}

impl Field {
    pub(super) fn before_input(&self, event: &InputEvent, locked: bool) {
        if locked {
            event.prevent_default();
            return;
        }
        let kind = event.input_type();
        if event.is_composing() || kind.contains("Composition") {
            // not translated
            return;
        }
        // A composition whose end never came would leave the whole field to the browser.
        if self.is_composing() {
            self.end_composition();
        }
        self.inner.update_value(|inner| inner.pending = None);
        let Some(element) = self.element() else {
            return;
        };
        match kind.as_str() {
            "historyUndo" => self.undo(),
            "historyRedo" => self.redo(),
            "insertLineBreak" | "insertParagraph" => self.break_line(),
            _ => {
                let target =
                    self.with_reading(&element, |reading| dom::target(&element, reading, event));
                let node = dom::target_node(event).or_else(dom::anchor_node);
                let selected = self.selection.get_untracked();
                let range = target
                    .filter(|range| !range.is_empty())
                    .unwrap_or_else(|| selected.clone());
                if kind.starts_with("delete") {
                    if self.erase(&kind, range, selected.is_empty(), node) {
                        return;
                    }
                } else if kind.starts_with("insert") {
                    let typed = event.data().or_else(|| {
                        let transfer = event.data_transfer()?;
                        transfer.get_data("text/plain").ok()
                    });
                    let typed = typed.unwrap_or_default().replace("\r\n", "\n");
                    if self.insert(&kind, range, &typed, node) {
                        return;
                    }
                }
            }
        }
        event.prevent_default();
    }

    /// Erases a range. True when the browser can do it.
    fn erase(&self, kind: &str, range: Range<usize>, caret_only: bool, node: Option<Node>) -> bool {
        let caret = self.selection.get_untracked().start;
        let special = caret_only
            .then(|| {
                self.with_layout(|text, blocks| {
                    if kind.ends_with("Backward") {
                        // not translated
                        layout::backspace(text, blocks, caret)
                    } else {
                        layout::delete_forward(text, blocks, caret)
                    }
                })
            })
            .flatten();
        if let Some(edited) = special {
            self.commit(edited, Change::Other);
            return false;
        }
        // The browser gave no range: one character.
        let range = if range.is_empty() {
            self.with_layout(|text, _| {
                if kind.ends_with("Backward") {
                    // not translated
                    let back = text[..caret].chars().next_back().map_or(0, char::len_utf8);
                    caret - back..caret
                } else {
                    let next = text[caret..].chars().next().map_or(0, char::len_utf8);
                    caret..caret + next
                }
            })
        } else {
            range
        };
        let may = kind != "deleteByDrag";
        self.change(range, "", Change::Erase, may, node)
    }

    /// Writes over a range. True when the browser can do it.
    fn insert(&self, kind: &str, range: Range<usize>, typed: &str, node: Option<Node>) -> bool {
        let spaced = range.is_empty()
            && self.with_layout(|_, blocks| layout::needs_space(blocks, range.start, typed));
        if spaced {
            return self.change(range, &format!(" {typed}"), Change::Type, false, node);
        }
        let is_typing = kind == "insertText";
        let change = if is_typing {
            Change::Type
        } else {
            Change::Other
        };
        self.change(range, typed, change, is_typing, node)
    }

    /// Changes the text, or lets the browser do it when it may, would write in the very text
    /// that holds the range, and the drawing stays as it is but for the letters. True when it
    /// was left to the browser.
    fn change(
        &self,
        range: Range<usize>,
        with: &str,
        change: Change,
        may: bool,
        node: Option<Node>,
    ) -> bool {
        let simple = may && !with.contains('\n');
        let edited =
            self.with_layout(|text, blocks| layout::splice(text, blocks, range.clone(), with));
        let before = self.moment();
        let was = self.inner.with_value(|inner| inner.known.clone());
        // Where the word being typed starts decides what is a chip after the change.
        let typing = token_at(&edited.text, edited.caret)
            .filter(|token| edited.text[token.start..].starts_with(['@', '$']))
            .map(|token| token.start);
        let was_chip = typing.is_some_and(|start| {
            was.typing != Some(start)
                && self.with_layout(|_, blocks| {
                    start < before.text.len()
                        && layout::whole_chips(blocks, start..start + 1).len() > 1
                })
        });
        let was_typing = was.typing;
        let known = Known {
            typing: typing.filter(|_| !was_chip),
            ..was
        };
        let now = self.blocks();
        let cut = layout::Before {
            text: &before.text,
            blocks: &now,
            typing: was_typing,
        };
        let after = Rc::new(layout::reblocks(&edited.text, &known, cut));
        let same = simple && super::draw::same_shape((&before.text, &now), (&edited.text, &after));
        self.set_typing(known.typing);
        // The text the browser is about to write in must be the one of the range: anywhere
        // else, as between two lines, what it writes would become a line of its own.
        let found = same.then(|| self.element()).flatten().and_then(|element| {
            let reading = self.take_reading(&element);
            let leaf = (reading.text == before.text)
                .then(|| reading.text_with(node.as_ref(), &range))
                .flatten();
            match leaf {
                Some(leaf) => Some((leaf, reading)),
                None => {
                    self.inner
                        .update_value(|inner| inner.reading = Some(reading));
                    None
                }
            }
        });
        if let Some((leaf, reading)) = found {
            let expected = Expected {
                leaf,
                range,
                with: with.to_owned(),
            };
            self.inner.update_value(|inner| {
                inner.pending = Some(Pending {
                    expected,
                    reading,
                    text: edited.text,
                    caret: edited.caret,
                    blocks: after,
                    before,
                    change,
                });
            });
            return true;
        }
        let fresh = edited.caret.saturating_sub(with.len())..edited.caret;
        self.commit(edited, change);
        if change == Change::Type {
            self.settle(fresh);
        }
        false
    }

    /// The browser says it changed the page.
    pub(super) fn typed(&self) {
        let pending = self
            .inner
            .try_update_value(|inner| inner.pending.take())
            .flatten();
        self.forget_mutations();
        match pending {
            Some(pending) => self.take_over(pending),
            None => self.adopt(),
        }
        self.follow_typing();
    }

    fn take_over(&self, mut pending: Pending) {
        self.record(pending.before, pending.change);
        // The browser did something else than asked: what was meant is what stands.
        if !pending.reading.follow(&pending.expected) {
            self.inner.update_value(|inner| {
                inner.drawing.is_doubtful = true;
                inner.reading = None;
            });
            self.show(pending.text, pending.caret..pending.caret);
            return;
        }
        let text = pending.text;
        self.set_shown(&text);
        self.inner.update_value(|inner| {
            inner.drawing.follow(&text, pending.blocks.clone());
            inner.blocks = Some(pending.blocks);
            inner.reading = Some(pending.reading);
        });
        let fresh = pending.expected.range.start
            ..pending.expected.range.start + pending.expected.with.len();
        self.selection.set(pending.caret..pending.caret);
        if self.text.with_untracked(|now| *now != text) {
            self.text.set(text);
        }
        if pending.change == Change::Type {
            self.settle(fresh);
        }
        self.move_caret();
    }

    /// Takes over what the browser wrote on its own, as an input method does.
    pub(super) fn adopt(&self) {
        let Some(element) = self.element() else {
            return;
        };
        let reading = dom::read(&element);
        let selection =
            dom::selection(&element, &reading).unwrap_or(reading.text.len()..reading.text.len());
        let before = self
            .inner
            .try_update_value(|inner| {
                inner.drawing.is_doubtful = true;
                inner.reading = None;
                inner.before.take()
            })
            .flatten();
        if let Some((before, change)) = before
            && before.text != reading.text
        {
            self.record(before, change);
        }
        self.set_shown(&reading.text);
        self.selection.set(selection);
        if self.text.with_untracked(|now| *now != reading.text) {
            self.text.set(reading.text);
        }
        // Drawing again takes away what the browser made of its own.
        if !self.is_composing() {
            self.redraw();
            if self.focused.get_untracked() {
                self.place(&element);
            }
        }
        self.move_caret();
    }

    /// Takes over a text that came without an input event, as from the voice control of a phone.
    pub(super) fn notice(&self) {
        let waits = self.inner.with_value(|inner| inner.pending.is_some());
        let Some(element) = self.element().filter(|_| !self.is_composing() && !waits) else {
            return;
        };
        let text = dom::read(&element).text;
        self.inner.update_value(|inner| {
            inner.reading = None;
            inner.drawing.is_doubtful = true;
        });
        if self.inner.with_value(|inner| inner.shown != text) {
            self.adopt();
            self.follow_typing();
        }
    }

    pub(super) fn start_composition(&self) {
        let before = (self.moment(), Change::Other);
        self.inner.update_value(|inner| {
            inner.composing = true;
            inner.pending = None;
            inner.before = Some(before);
        });
        self.move_caret();
    }

    pub(super) fn end_composition(&self) {
        self.inner.update_value(|inner| inner.composing = false);
        self.adopt();
        self.follow_typing();
        self.redraw();
        if let Some(element) = self.element().filter(|_| self.focused.get_untracked()) {
            self.place(&element);
        }
    }

    pub(super) fn pasted(&self, text: &str) {
        let range = self.selection.get_untracked();
        self.change(range, text, Change::Other, false, None);
    }

    /// Writes pasted text as it is.
    pub fn paste(&self, text: &str) {
        self.pasted(&text.replace("\r\n", "\n").replace('\r', "\n"));
    }
}

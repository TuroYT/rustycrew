//! The field a message is written in: text with chips for files and skills, and blocks of
//! code. Styles: `styles/composer.css`.
//!
//! The text is a plain `String`, the page only shows it. Typing a letter in a text is left
//! to the browser, with its spelling checker and input methods, and read back. Whatever
//! changes the shape of the message is prevented, applied to the text and drawn again.

mod dom;
mod history;
mod layout;

use super::text::token_at;
use history::{Change, History, Moment};
use layout::{Block, Edited, Known};
use leptos::html;
use leptos::prelude::*;
use std::collections::HashSet;
use std::ops::Range;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{Element, HtmlElement, InputEvent, KeyboardEvent};

#[derive(Default)]
struct Inner {
    /// The text on the page.
    shown: String,
    history: History,
    known: Known,
    composing: bool,
    /// How things were before a change left to the browser.
    before: Option<(Moment, Change)>,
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
        });
    }

    pub fn know_skills(&self, names: HashSet<String>) {
        self.inner.update_value(|inner| inner.known.skills = names);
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
        self.inner.update_value(|inner| inner.known.typing = typing);
        if self.typing.get_untracked() != typing {
            self.typing.set(typing);
        }
    }

    fn with_layout<T>(&self, read: impl FnOnce(&str, &[Block]) -> T) -> T {
        self.inner.with_value(|inner| {
            let blocks = layout::blocks(&inner.shown, &inner.known);
            read(&inner.shown, &blocks)
        })
    }

    fn moment(&self) -> Moment {
        Moment {
            text: self.inner.with_value(|inner| inner.shown.clone()),
            selection: self.selection.get_untracked(),
        }
    }

    /// Applies a change that can be undone.
    fn commit(&self, edited: Edited, change: Change) {
        let before = self.moment();
        if edited.text != before.text {
            self.inner.update_value(|inner| {
                inner.history.record(before, change, crate::clock::now());
            });
        }
        self.show(edited.text, edited.caret..edited.caret);
    }

    /// Shows a text and puts the selection.
    fn show(&self, text: String, selection: Range<usize>) {
        self.inner
            .update_value(|inner| inner.shown.clone_from(&text));
        self.redraw();
        self.selection.set(selection);
        if self.text.with_untracked(|now| *now != text) {
            self.text.set(text);
        }
        if let Some(element) = self.element().filter(|_| self.focused.get_untracked()) {
            self.place(&element);
        }
    }

    fn redraw(&self) {
        let Some(element) = self.element() else {
            return;
        };
        if self.is_composing() {
            return;
        }
        self.with_layout(|text, blocks| dom::draw(&element, text, blocks));
    }

    /// Puts the caret of the page where ours is.
    fn place(&self, element: &HtmlElement) {
        let reading = dom::read(element);
        dom::select(element, &reading, &self.selection.get_untracked());
    }

    /// Takes over what the browser wrote.
    fn adopt(&self) {
        let Some(element) = self.element() else {
            return;
        };
        let reading = dom::read(&element);
        let selection =
            dom::selection(&element, &reading).unwrap_or(reading.text.len()..reading.text.len());
        self.inner.update_value(|inner| {
            if let Some((before, change)) = inner.before.take()
                && before.text != reading.text
            {
                inner.history.record(before, change, crate::clock::now());
            }
            inner.shown.clone_from(&reading.text);
        });
        self.selection.set(selection);
        if self.text.with_untracked(|now| *now != reading.text) {
            self.text.set(reading.text);
        }
    }

    /// Takes over a text that came without an input event, as from the voice control of a phone.
    fn notice(&self) {
        let Some(element) = self.element().filter(|_| !self.is_composing()) else {
            return;
        };
        let text = dom::read(&element).text;
        if self.inner.with_value(|inner| inner.shown != text) {
            self.adopt();
            self.follow_typing();
        }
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
        let reading = dom::read(&element);
        let Some(selection) = dom::selection(&element, &reading) else {
            return;
        };
        if self.selection.with_untracked(|now| *now == selection) {
            return;
        }
        self.selection.set(selection);
        self.leave_word();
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

    fn indent(&self, back: bool) -> bool {
        let range = self.selection.get_untracked();
        let moved = self.with_layout(|text, blocks| {
            let block = layout::code_around(blocks, range.start)?;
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
        let Some((text, selection)) = moved else {
            return false;
        };
        let before = self.moment();
        self.inner.update_value(|inner| {
            inner
                .history
                .record(before, Change::Other, crate::clock::now());
        });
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

    fn before_input(&self, event: &InputEvent, locked: bool) {
        if locked {
            event.prevent_default();
            return;
        }
        let kind = event.input_type();
        if self.is_composing() || event.is_composing() || kind.contains("Composition") {
            return;
        }
        let Some(element) = self.element() else {
            return;
        };
        match kind.as_str() {
            "historyUndo" => self.undo(),
            "historyRedo" => self.redo(),
            "insertLineBreak" | "insertParagraph" => self.break_line(),
            _ => {
                let reading = dom::read(&element);
                let selected = self.selection.get_untracked();
                let range = dom::target(&element, &reading, event)
                    .filter(|range| !range.is_empty())
                    .unwrap_or_else(|| selected.clone());
                if kind.starts_with("delete") {
                    if self.erase(&kind, range, selected.is_empty()) {
                        return;
                    }
                } else if kind.starts_with("insert") {
                    let typed = event.data().or_else(|| {
                        let transfer = event.data_transfer()?;
                        transfer.get_data("text/plain").ok()
                    });
                    let typed = typed.unwrap_or_default().replace("\r\n", "\n");
                    if self.insert(&kind, range, &typed) {
                        return;
                    }
                }
            }
        }
        event.prevent_default();
    }

    /// Erases a range. True when the browser can do it.
    fn erase(&self, kind: &str, range: Range<usize>, caret_only: bool) -> bool {
        let caret = self.selection.get_untracked().start;
        let special = caret_only
            .then(|| {
                self.with_layout(|text, blocks| {
                    if kind.ends_with("Backward") {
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
        self.change(range, "", Change::Erase, kind != "deleteByDrag")
    }

    /// Writes over a range. True when the browser can do it.
    fn insert(&self, kind: &str, range: Range<usize>, typed: &str) -> bool {
        let spaced = range.is_empty()
            && self.with_layout(|_, blocks| layout::needs_space(blocks, range.start, typed));
        if spaced {
            return self.change(range, &format!(" {typed}"), Change::Type, false);
        }
        let is_typing = kind == "insertText";
        let change = if is_typing {
            Change::Type
        } else {
            Change::Other
        };
        self.change(range, typed, change, is_typing)
    }

    /// Changes the text, or lets the browser do it when it may and the drawing stays as it
    /// is but for the letters. True when it was left to the browser.
    fn change(&self, range: Range<usize>, with: &str, change: Change, may: bool) -> bool {
        let simple = may && !with.contains('\n');
        let edited = self.with_layout(|text, blocks| layout::splice(text, blocks, range, with));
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
        let known = Known {
            typing: typing.filter(|_| !was_chip),
            ..was.clone()
        };
        let same = simple
            && dom::same_shape(
                (&before.text, &layout::blocks(&before.text, &was)),
                (&edited.text, &layout::blocks(&edited.text, &known)),
            );
        self.set_typing(known.typing);
        if same {
            self.inner
                .update_value(|inner| inner.before = Some((before, change)));
        }
        if !same {
            self.commit(edited, change);
        }
        same
    }

    fn pasted(&self, text: &str) {
        let range = self.selection.get_untracked();
        self.change(range, text, Change::Other, false);
    }

    /// Writes pasted text as it is.
    pub fn paste(&self, text: &str) {
        self.pasted(&text.replace("\r\n", "\n").replace('\r', "\n"));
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

/// Calls `f` after each change in what the node holds.
fn on_mutation(node: NodeRef<html::Div>, f: impl Fn() + 'static) {
    let changed = Closure::<dyn Fn()>::new(f);
    let observer = web_sys::MutationObserver::new(changed.as_ref().unchecked_ref()).ok();
    let options = web_sys::MutationObserverInit::new();
    options.set_child_list(true);
    options.set_character_data(true);
    options.set_subtree(true);
    // Both live as long as the observation.
    let kept = StoredValue::new_local((observer, changed));
    Effect::new(move || {
        if let Some(node) = node.get() {
            kept.with_value(|(observer, _)| {
                if let Some(observer) = observer {
                    let _ = observer.observe_with_options(&node, &options);
                }
            });
        }
    });
    on_cleanup(move || {
        kept.try_with_value(|(observer, _)| {
            if let Some(observer) = observer {
                observer.disconnect();
            }
        });
    });
}

/// The list that completes the word being typed, for screen readers: its id and the id of
/// the line the keys are on.
pub type Completion = Option<(String, String)>;

/// Shows a [`Field`]. Handlers put on it also hear what bubbles from the text.
#[component]
pub fn FieldView(
    field: Field,
    /// Nothing can be written for a moment. The focus stays.
    #[prop(into)]
    locked: Signal<bool>,
    /// Nothing can be written at all.
    #[prop(into)]
    disabled: Signal<bool>,
    #[prop(into)] placeholder: Signal<String>,
    #[prop(into)] label: Signal<String>,
    #[prop(into)] completion: Signal<Completion>,
    /// What a keyboard on the screen writes on its Enter key.
    #[prop(into)]
    enter: Signal<&'static str>,
) -> impl IntoView {
    Effect::new(move |_| {
        // The draft can be filled or emptied from outside.
        let text = field.text.get();
        if field.node.get().is_none() {
            return;
        }
        let shown = field.inner.with_value(|inner| inner.shown == text);
        if !shown {
            field.inner.update_value(|inner| inner.history.forget());
            field.set_typing(None);
            let end = text.len();
            field.show(text, end..end);
        } else {
            field.redraw();
        }
    });
    crate::ui::on_selection_change(move || {
        if field.focused.try_get_untracked() == Some(true) {
            field.follow_selection();
        }
    });
    on_mutation(field.node, move || field.notice());
    let on_copy = move |event: &web_sys::ClipboardEvent| {
        let (Some(text), Some(data)) = (field.selected(), event.clipboard_data()) else {
            return false;
        };
        let _ = data.set_data("text/plain", &text);
        event.prevent_default();
        true
    };
    view! {
        <div class="message-field">
            <div
                class="field-text" role="textbox" aria-multiline="true"
                aria-label=label
                aria-autocomplete="list" aria-haspopup="listbox"
                aria-expanded=move || if completion.with(Option::is_some) { "true" } else { "false" }
                aria-controls=move || completion.get().map(|(list, _)| list)
                aria-activedescendant=move || completion.get().map(|(_, line)| line)
                enterkeyhint=move || enter.get()
                contenteditable=move || if disabled.get() { "false" } else { "true" }
                aria-disabled=move || disabled.get().then_some("true")
                aria-placeholder=move || placeholder.get()
                autocapitalize="sentences" spellcheck="true"
                node_ref=field.node
                on:beforeinput=move |event| {
                    let event: InputEvent = event.unchecked_into();
                    field.before_input(&event, locked.get_untracked());
                }
                on:input=move |event| {
                    if event.target() == event.current_target() {
                        field.adopt();
                        field.follow_typing();
                    }
                }
                on:change=move |event| {
                    let list = event.target().and_then(|target| target.dyn_into::<Element>().ok());
                    if let Some(list) = list.filter(|_| !locked.get_untracked()) {
                        event.stop_propagation();
                        field.set_language(&list);
                    }
                }
                on:compositionstart=move |_| {
                    let before = (field.moment(), Change::Other);
                    field.inner.update_value(|inner| {
                        inner.composing = true;
                        inner.before = Some(before);
                    });
                }
                on:compositionend=move |_| {
                    field.inner.update_value(|inner| inner.composing = false);
                    field.adopt();
                    field.follow_typing();
                    field.redraw();
                    if let Some(element) = field.element() {
                        field.place(&element);
                    }
                }
                on:copy=move |event| { on_copy(&event); }
                on:cut=move |event| {
                    if on_copy(&event) && !locked.get_untracked() {
                        field.pasted("");
                    }
                }
                on:focus=move |_| field.focused.set(true)
                on:blur=move |_| {
                    let _ = field.focused.try_set(false);
                    if !field.inner.is_disposed() {
                        field.leave_word();
                    }
                }
            ></div>
            <Show when=move || field.text.with(String::is_empty)>
                <div class="field-placeholder" aria-hidden="true">{move || placeholder.get()}</div>
            </Show>
        </div>
    }
}

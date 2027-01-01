//! Commands: what can be done from the keyboard and the palette.
//!
//! [`CATALOG`] lists every command, so that the keyboard settings can show them all.
//! A component gives a command its effect while it is on screen:
//!
//! ```ignore
//! app.commands.on("thread.stop", move || app.run(TurnInterrupt { thread_id: id.clone() }));
//! ```
//!
//! A side conversation shows beside the thread, with a message field and questions of its own.
//! Its commands are apart, see [`Commands::beside`]: the keyboard reaches them while the focus
//! is in it.

pub mod rules;

pub use rustycrew_proto::shortcuts::{CATALOG, Context, NAMES, Spec, When, WhenError};

use crate::keys::{Chord, Stroke};
use leptos::prelude::*;
use rules::Rule;
use rustycrew_proto::{Settings, ThreadId};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;

type Handler = Rc<dyn Fn()>;

struct Entry {
    key: u64,
    id: &'static str,
    /// Of the side conversation, see [`Commands::beside`].
    beside: bool,
    run: Handler,
}

/// The entry that answers a command, in the scope it is asked from. What a side conversation
/// does not answer, the page does; the other way round, never.
fn answering<'a>(entries: &'a [Entry], id: &str, beside: bool) -> Option<&'a Entry> {
    let of = |beside| {
        let mut latest = entries.iter().rev();
        latest.find(move |entry| entry.id == id && entry.beside == beside)
    };
    of(beside).or_else(|| of(false))
}

#[derive(Clone, Copy)]
pub struct Commands {
    rules: Memo<Vec<Rule>>,
    mac: bool,
    /// Runs as an app of its own, or full screen.
    desktop: Signal<bool>,
    handlers: StoredValue<Rc<RefCell<Vec<Entry>>>, LocalStorage>,
    last_key: StoredValue<u64>,
    beside: bool,
}

/// Marks the root of a side conversation, with the id of its thread.
const BESIDE: &str = "data-beside"; // not translated

fn side_around(element: &web_sys::Element) -> Option<String> {
    let root = element.closest("[data-beside]").ok()??;
    root.get_attribute(BESIDE)
}

/// The side conversation that holds the focus.
pub fn side_with_focus() -> Option<ThreadId> {
    let focused = document().active_element()?;
    side_around(&focused).map(Into::into)
}

impl Commands {
    pub fn new(settings: RwSignal<Settings>) -> Self {
        Self {
            rules: Memo::new(move |_| settings.with(rules::in_force)),
            mac: is_mac(),
            desktop: crate::layout::media("(display-mode: standalone), (display-mode: fullscreen)"),
            handlers: StoredValue::new_local(Rc::default()),
            last_key: StoredValue::new(0),
            beside: false,
        }
    }

    /// Those of the side conversation: what is given an effect through them is reached from
    /// there only, and what it does not answer is left to the page.
    #[must_use]
    pub fn beside(self) -> Self {
        Self {
            beside: true,
            ..self
        }
    }

    pub fn is_beside(&self) -> bool {
        self.beside
    }

    /// Whether an element is in the part of the page that these commands are for. Two
    /// conversations listen to the same window: each takes what happens in it, and the main
    /// one what happens nowhere.
    pub fn hold(&self, element: Option<&web_sys::Element>) -> bool {
        element.and_then(side_around).is_some() == self.beside
    }

    /// Same, for what an event happened to.
    pub fn take(&self, event: &web_sys::Event) -> bool {
        let target = event.target();
        self.hold(target.as_ref().and_then(|target| target.dyn_ref()))
    }

    /// Whether the focus is in that part of the page.
    pub fn have_focus(&self) -> bool {
        side_with_focus().is_some() == self.beside
    }

    pub fn is_mac(&self) -> bool {
        self.mac
    }

    /// Gives a command of the [`CATALOG`] its effect until the calling component is
    /// unmounted. When several do, the most recent one runs.
    pub fn on(&self, id: &'static str, run: impl Fn() + 'static) {
        debug_assert!(
            CATALOG.iter().any(|spec| spec.id == id),
            "{id} is not in the command catalog"
        );
        let key = self.last_key.get_value() + 1;
        self.last_key.set_value(key);
        self.handlers.get_value().borrow_mut().push(Entry {
            key,
            id,
            beside: self.beside,
            run: Rc::new(run),
        });
        let handlers = self.handlers;
        on_cleanup(move || {
            if let Some(handlers) = handlers.try_get_value() {
                handlers.borrow_mut().retain(|entry| entry.key != key);
            }
        });
    }

    fn handler(&self, id: &str) -> Option<Handler> {
        let handlers = self.handlers.get_value();
        let handlers = handlers.borrow();
        answering(&handlers, id, self.beside).map(|entry| entry.run.clone())
    }

    /// Runs a command. Returns false when nothing on screen answers it.
    pub fn run(&self, id: &str) -> bool {
        let handler = self.handler(id);
        if let Some(run) = &handler {
            run();
        }
        handler.is_some()
    }

    /// Runs a command of the side conversation alone: false until it is on screen.
    pub fn run_beside(&self, id: &str) -> bool {
        let handlers = self.handlers.get_value();
        let found = {
            let handlers = handlers.borrow();
            let entry = answering(&handlers, id, true).filter(|entry| entry.beside);
            entry.map(|entry| entry.run.clone())
        };
        if let Some(run) = &found {
            run();
        }
        found.is_some()
    }

    /// Whether a command would do something now.
    pub fn answers(&self, id: &str) -> bool {
        self.handler(id).is_some()
    }

    /// Every rule in force, defaults first. Tracks the settings.
    pub fn rules(&self) -> Memo<Vec<Rule>> {
        self.rules
    }

    /// Whether the browser lets every shortcut through. Tracked.
    pub fn is_desktop(&self) -> bool {
        self.desktop.get()
    }

    /// The shortcut as shown on screen, such as `Ctrl+K`. Tracks the settings.
    pub fn shortcut(&self, id: &str) -> Option<String> {
        self.chord(id).map(|chord| chord.label(self.mac))
    }

    fn chord(&self, id: &str) -> Option<Chord> {
        let desktop = self.desktop.get();
        self.rules
            .with(|rules| rules::shown(rules, id, self.mac, desktop).cloned())
    }

    /// Listens to the whole page. `context` is read at each stroke.
    /// `own` gives what the user bound to these keys outside the catalog, which wins.
    pub fn listen<F: FnOnce()>(
        self,
        context: impl Fn() -> Context + 'static,
        own: impl Fn(&Stroke, &Context) -> Option<F> + 'static,
    ) {
        let on_key = move |event: web_sys::KeyboardEvent| {
            // Menus and dialogs handle their own keys.
            if event.default_prevented() || event.is_composing() || layer_is_open() {
                return;
            }
            let stroke = Stroke::from_event(&event);
            let context = Context {
                is_mac: self.mac,
                is_desktop: self.desktop.get_untracked(),
                ..context()
            };
            // What lies over the conversation closes before the agent stops.
            let is_covered = !context.modal_open && crate::layout::is_covered();
            if event.key() == "Escape" && (is_covered || takes_escape()) {
                return;
            }
            // A key held down must not open a terminal at each repeat.
            if let Some(run) = own(&stroke, &context) {
                event.prevent_default();
                event.stop_propagation();
                if !event.repeat() {
                    run();
                }
                return;
            }
            let commands = match side_with_focus() {
                Some(_) => self.beside(),
                None => self,
            };
            let found = self.rules.with_untracked(|rules| {
                rules::find(rules, &stroke, &context, |id| {
                    commands.handler(id).is_some()
                })
                .map(str::to_owned)
            });
            if let Some(id) = found {
                event.prevent_default();
                event.stop_propagation();
                commands.run(&id);
            }
        };
        // Capturing, so that a terminal does not swallow our shortcuts first.
        let on_key = wasm_bindgen::closure::Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(on_key)
            .into_js_value();
        let _ = window().add_event_listener_with_callback_and_bool(
            "keydown",
            on_key.unchecked_ref(),
            true,
        );
    }
}

/// Menus, dialogs and pickers carry `data-layer`.
fn layer_is_open() -> bool {
    matches!(document().query_selector("[data-layer]"), Ok(Some(_)))
}

/// Escape goes back in an area marked `data-takes-escape`, at its start too: pressed once
/// more than needed, it must not stop the agent. One marked `everywhere` ends with the key
/// wherever the focus is.
fn takes_escape() -> bool {
    crate::ui::focused()
        .and_then(|element| element.closest("[data-takes-escape]").ok().flatten())
        .is_some()
        || matches!(
            document().query_selector("[data-takes-escape=everywhere]"),
            Ok(Some(_))
        )
}

fn is_mac() -> bool {
    web_sys::window()
        .and_then(|window| window.navigator().platform().ok())
        // not translated
        .is_some_and(|platform| platform.starts_with("Mac") || platform.starts_with("iP"))
}

/// The part of [`Context`] that the document tells: where the focus is.
pub fn focus() -> Context {
    let mut context = Context {
        question_open: matches!(
            document().query_selector("[data-takes-digits]"),
            Ok(Some(_))
        ),
        ..Context::default()
    };
    let Some(element) = document().active_element() else {
        return context;
    };
    let zone = element
        .closest("[data-keys]")
        .ok()
        .flatten()
        .and_then(|zone| zone.get_attribute("data-keys"));
    let text = typed_text(&element);
    context.terminal_focus = zone.as_deref() == Some("terminal");
    context.browser_focus = zone.as_deref() == Some("browser");
    context.find_focus = zone.as_deref() == Some("find");
    context.composer_focus = zone.as_deref() == Some("composer") && text.is_some();
    context.composer_empty = text.as_ref().is_some_and(|text| text.trim().is_empty());
    context.composer_selection = context.composer_focus && has_selection(&element);
    context.editable_focus = text.is_some();
    context
}

/// What is written in the element, if one can write in it.
fn typed_text(element: &web_sys::Element) -> Option<String> {
    if let Some(area) = element.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        return Some(area.value());
    }
    if let Some(input) = element.dyn_ref::<web_sys::HtmlInputElement>() {
        let types = ["text", "search", "url", "email", "password", "number"];
        return types
            .contains(&input.type_().as_str())
            .then(|| input.value());
    }
    element
        .dyn_ref::<web_sys::HtmlElement>()
        .filter(|element| element.is_content_editable())
        // Not `inner_text`: it lays out the whole element, at every key of a long message.
        .map(|element| element.text_content().unwrap_or_default())
}

fn has_selection(element: &web_sys::Element) -> bool {
    match element.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        Some(area) => area.selection_start() != area.selection_end(),
        None => window()
            .get_selection()
            .ok()
            .flatten()
            .is_some_and(|selection| !selection.is_collapsed()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: u64, id: &'static str, beside: bool) -> Entry {
        Entry {
            key,
            id,
            beside,
            run: Rc::new(|| ()),
        }
    }

    #[test]
    fn a_side_conversation_answers_first_from_within_and_never_from_outside() {
        let entries = [
            entry(1, "composer.focus", false),
            entry(2, "composer.focus", false),
            entry(3, "composer.focus", true),
            entry(4, "palette.open", false),
            entry(5, "queue.edit", true),
        ];
        let found = |id, beside| answering(&entries, id, beside).map(|entry| entry.key);
        // The most recent of the page, although the side came after it.
        assert_eq!(found("composer.focus", false), Some(2));
        assert_eq!(found("composer.focus", true), Some(3));
        // The rest of the page still answers from there.
        assert_eq!(found("palette.open", true), Some(4));
        assert_eq!(found("queue.edit", true), Some(5));
        assert_eq!(found("queue.edit", false), None);
        assert_eq!(found("nope", true), None);
        assert!(answering(&[], "nope", false).is_none());
    }
}

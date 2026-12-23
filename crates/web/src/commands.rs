//! Commands: what can be done from the keyboard and the palette.
//!
//! [`CATALOG`] lists every command, so that the keyboard settings can show them all.
//! A component gives a command its effect while it is on screen:
//!
//! ```ignore
//! app.commands.on("thread.stop", move || app.run(TurnInterrupt { thread_id: id.clone() }));
//! ```

use crate::keys::{Chord, Stroke};
use leptos::prelude::*;
use rustycrew_proto::Settings;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;

/// Where the keyboard focus is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Page,
    /// Inside an element marked `data-keys="terminal"`.
    Terminal,
    /// Inside an element marked `data-keys="composer"`, with text or not.
    Composer { empty: bool },
    /// Any other text field.
    Field,
}

/// The situation a shortcut is pressed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub focus: Focus,
    /// A thread is open.
    pub thread: bool,
    /// Its turn is running.
    pub busy: bool,
}

type When = fn(&Context) -> bool;

const ANYWHERE: When = |_| true;
/// The shell needs its control keys.
const NOT_IN_TERMINAL: When = |c| c.focus != Focus::Terminal;
const IN_THREAD: When = |c| c.thread && c.focus != Focus::Terminal;
const IN_THREAD_OR_TERMINAL: When = |c| c.thread;
/// Escape first belongs to whatever is being typed.
const CAN_STOP: When =
    |c| c.thread && c.busy && matches!(c.focus, Focus::Page | Focus::Composer { empty: true });

#[derive(Debug)]
pub struct Spec {
    /// Key of `Settings::keybindings`.
    pub id: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    /// Default shortcut, empty for none.
    pub keys: &'static str,
    pub when: When,
}

const fn spec(
    id: &'static str,
    group: &'static str,
    title: &'static str,
    keys: &'static str,
    when: When,
) -> Spec {
    Spec {
        id,
        group,
        title,
        keys,
        when,
    }
}

/// Browsers keep Ctrl+N, Ctrl+T, Ctrl+W and Ctrl+1 to 9 for themselves, hence Alt.
pub const CATALOG: &[Spec] = &[
    spec(
        "palette.open",
        "General",
        "Open the command palette",
        "mod+k",
        ANYWHERE,
    ),
    spec(
        "settings.open",
        "General",
        "Open settings",
        "mod+,",
        NOT_IN_TERMINAL,
    ),
    spec(
        "usage.open",
        "General",
        "Open usage",
        "mod+u",
        NOT_IN_TERMINAL,
    ),
    spec(
        "schedules.open",
        "General",
        "Open schedules",
        "",
        NOT_IN_TERMINAL,
    ),
    spec(
        "theme.next",
        "General",
        "Switch between light, dark and system theme",
        "",
        NOT_IN_TERMINAL,
    ),
    spec(
        "sidebar.toggle",
        "Layout",
        "Show or hide the sidebar",
        "mod+b",
        NOT_IN_TERMINAL,
    ),
    spec(
        "sidebar.filter",
        "Layout",
        "Filter the sidebar",
        "mod+shift+f",
        NOT_IN_TERMINAL,
    ),
    spec(
        "panel.toggle",
        "Layout",
        "Show or hide the right panel",
        "mod+shift+b",
        IN_THREAD,
    ),
    spec(
        "panel.diff",
        "Layout",
        "Show changes",
        "mod+shift+d",
        IN_THREAD,
    ),
    spec(
        "panel.files",
        "Layout",
        "Show files",
        "mod+shift+e",
        IN_THREAD,
    ),
    spec("panel.git", "Layout", "Show Git", "mod+shift+g", IN_THREAD),
    spec(
        "drawer.toggle",
        "Layout",
        "Show or hide the terminal",
        "mod+j",
        IN_THREAD_OR_TERMINAL,
    ),
    spec(
        "terminal.new",
        "Layout",
        "Open a new terminal",
        "",
        IN_THREAD_OR_TERMINAL,
    ),
    spec(
        "thread.new",
        "Threads",
        "New thread",
        "alt+n",
        NOT_IN_TERMINAL,
    ),
    spec(
        "project.add",
        "Threads",
        "Add a project",
        "",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.next",
        "Threads",
        "Next thread",
        "alt+arrowdown",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.previous",
        "Threads",
        "Previous thread",
        "alt+arrowup",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.waiting",
        "Threads",
        "Go to the thread that has waited longest",
        "alt+w",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.jump.1",
        "Threads",
        "Go to thread 1",
        "alt+1",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.jump.2",
        "Threads",
        "Go to thread 2",
        "alt+2",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.jump.3",
        "Threads",
        "Go to thread 3",
        "alt+3",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.jump.4",
        "Threads",
        "Go to thread 4",
        "alt+4",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.jump.5",
        "Threads",
        "Go to thread 5",
        "alt+5",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.jump.6",
        "Threads",
        "Go to thread 6",
        "alt+6",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.jump.7",
        "Threads",
        "Go to thread 7",
        "alt+7",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.jump.8",
        "Threads",
        "Go to thread 8",
        "alt+8",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.jump.9",
        "Threads",
        "Go to thread 9",
        "alt+9",
        NOT_IN_TERMINAL,
    ),
    spec(
        "thread.stop",
        "This thread",
        "Stop the turn",
        "escape",
        CAN_STOP,
    ),
    spec("thread.rename", "This thread", "Rename", "f2", IN_THREAD),
    spec("thread.pin", "This thread", "Pin or unpin", "", IN_THREAD),
    spec(
        "thread.settle",
        "This thread",
        "Settle or reopen",
        "",
        IN_THREAD,
    ),
    spec("thread.archive", "This thread", "Archive", "", IN_THREAD),
    spec("thread.delete", "This thread", "Delete", "", IN_THREAD),
    spec(
        "thread.find",
        "This thread",
        "Find in the conversation",
        "mod+f",
        IN_THREAD,
    ),
    spec(
        "composer.focus",
        "Message",
        "Write a message",
        "mod+i",
        ANYWHERE,
    ),
    spec(
        "composer.model",
        "Message",
        "Choose the model",
        "mod+shift+m",
        NOT_IN_TERMINAL,
    ),
    spec(
        "composer.permissions",
        "Message",
        "Choose the permission mode",
        "mod+shift+a",
        NOT_IN_TERMINAL,
    ),
    spec(
        "composer.plan",
        "Message",
        "Plan first, or not",
        "mod+shift+p",
        NOT_IN_TERMINAL,
    ),
    spec(
        "composer.attach",
        "Message",
        "Attach files",
        "",
        NOT_IN_TERMINAL,
    ),
];

/// The shortcut of a command: the user's, else the default. `None` when unbound, or
/// when the default is empty. An unreadable shortcut falls back to the default.
pub fn chord_of(spec: &Spec, overrides: &BTreeMap<String, String>) -> Option<Chord> {
    match overrides.get(spec.id).map(|keys| keys.trim()) {
        Some("") => None,
        Some(keys) => keys.parse().or_else(|_| spec.keys.parse()).ok(),
        None => spec.keys.parse().ok(),
    }
}

/// The first command answering a stroke. Shortcuts the user chose win over defaults.
fn find(
    stroke: &Stroke,
    mac: bool,
    context: &Context,
    overrides: &BTreeMap<String, String>,
    handled: impl Fn(&str) -> bool,
) -> Option<&'static Spec> {
    let answers = |spec: &&'static Spec| {
        chord_of(spec, overrides).is_some_and(|chord| chord.matches(stroke, mac))
            && (spec.when)(context)
            && handled(spec.id)
    };
    let chosen = CATALOG
        .iter()
        .filter(|spec| overrides.contains_key(spec.id));
    let rest = CATALOG
        .iter()
        .filter(|spec| !overrides.contains_key(spec.id));
    chosen.chain(rest).find(answers)
}

type Handler = Rc<dyn Fn()>;

struct Entry {
    key: u64,
    id: &'static str,
    run: Handler,
}

#[derive(Clone, Copy)]
pub struct Commands {
    settings: RwSignal<Settings>,
    mac: bool,
    handlers: StoredValue<Rc<RefCell<Vec<Entry>>>, LocalStorage>,
    last_key: StoredValue<u64>,
}

impl Commands {
    pub fn new(settings: RwSignal<Settings>) -> Self {
        Self {
            settings,
            mac: is_mac(),
            handlers: StoredValue::new_local(Rc::default()),
            last_key: StoredValue::new(0),
        }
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
        let entry = handlers.iter().rev().find(|entry| entry.id == id)?;
        Some(entry.run.clone())
    }

    /// Runs a command. Returns false when nothing on screen answers it.
    pub fn run(&self, id: &str) -> bool {
        let handler = self.handler(id);
        if let Some(run) = &handler {
            run();
        }
        handler.is_some()
    }

    /// Commands that would do something now, for the palette.
    pub fn available(&self, context: &Context) -> Vec<&'static Spec> {
        CATALOG
            .iter()
            .filter(|spec| (spec.when)(context) && self.handler(spec.id).is_some())
            .collect()
    }

    /// The shortcut as shown on screen, such as `Ctrl+K`. Tracks the settings.
    pub fn shortcut(&self, id: &str) -> Option<String> {
        let spec = CATALOG.iter().find(|spec| spec.id == id)?;
        self.settings
            .with(|settings| chord_of(spec, &settings.keybindings))
            .map(|chord| chord.label(self.mac))
    }

    /// Listens to the whole page. `context` is read at each stroke.
    pub fn listen(self, context: impl Fn() -> Context + 'static) {
        let on_key = move |event: web_sys::KeyboardEvent| {
            // Menus and dialogs handle their own keys.
            if event.default_prevented() || event.is_composing() || layer_is_open() {
                return;
            }
            let stroke = Stroke::from_event(&event);
            let found = self.settings.with_untracked(|settings| {
                find(&stroke, self.mac, &context(), &settings.keybindings, |id| {
                    self.handler(id).is_some()
                })
            });
            if let Some(spec) = found {
                event.prevent_default();
                event.stop_propagation();
                self.run(spec.id);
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

fn is_mac() -> bool {
    web_sys::window()
        .and_then(|window| window.navigator().platform().ok())
        .is_some_and(|platform| platform.starts_with("Mac") || platform.starts_with("iP"))
}

/// Reads the focus from the document.
pub fn focus() -> Focus {
    let Some(element) = document().active_element() else {
        return Focus::Page;
    };
    let zone = element
        .closest("[data-keys]")
        .ok()
        .flatten()
        .and_then(|zone| zone.get_attribute("data-keys"));
    let text = if let Some(area) = element.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        Some(area.value())
    } else if let Some(input) = element.dyn_ref::<web_sys::HtmlInputElement>() {
        let types = ["text", "search", "url", "password", "number"];
        types
            .contains(&input.type_().as_str())
            .then(|| input.value())
    } else {
        element
            .dyn_ref::<web_sys::HtmlElement>()
            .filter(|element| element.is_content_editable())
            .map(|element| element.inner_text())
    };
    match (zone.as_deref(), text) {
        (Some("terminal"), _) => Focus::Terminal,
        (Some("composer"), Some(text)) => Focus::Composer {
            empty: text.trim().is_empty(),
        },
        (_, Some(_)) => Focus::Field,
        _ => Focus::Page,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn bound(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(id, keys)| ((*id).to_owned(), (*keys).to_owned()))
            .collect()
    }

    fn press(keys: &str) -> Stroke {
        let chord: Chord = keys.parse().unwrap();
        Stroke {
            key: chord.key.clone(),
            ctrl: chord.primary || chord.ctrl,
            alt: chord.alt,
            shift: chord.shift,
            meta: chord.meta,
            ..Stroke::default()
        }
    }

    fn found(keys: &str, context: Context, overrides: &[(&str, &str)]) -> Option<&'static str> {
        find(&press(keys), false, &context, &bound(overrides), |_| true).map(|spec| spec.id)
    }

    #[test]
    fn the_catalog_is_consistent() {
        let mut ids = HashSet::new();
        let mut chords = HashSet::new();
        for spec in CATALOG {
            assert!(ids.insert(spec.id), "{} is listed twice", spec.id);
            if !spec.keys.is_empty() {
                let chord: Chord = spec.keys.parse().expect(spec.id);
                assert_eq!(chord.to_string(), spec.keys);
                assert!(chords.insert(chord), "{} is bound twice", spec.keys);
            }
        }
    }

    #[test]
    fn users_can_rebind_and_unbind() {
        let page = Context::default();
        assert_eq!(found("mod+k", page, &[]), Some("palette.open"));
        assert_eq!(found("mod+k", page, &[("palette.open", "")]), None);
        assert_eq!(
            found("mod+p", page, &[("palette.open", "mod+p")]),
            Some("palette.open")
        );
        assert_eq!(found("mod+k", page, &[("palette.open", "mod+p")]), None);
        assert_eq!(
            found("mod+k", page, &[("palette.open", "nonsense+")]),
            Some("palette.open")
        );
        assert_eq!(
            found("mod+k", page, &[("usage.open", "mod+k")]),
            Some("usage.open"),
            "the user's choice wins over a default"
        );
        assert_eq!(
            found("mod+k", page, &[("unknown.command", "mod+k")]),
            Some("palette.open")
        );
    }

    #[test]
    fn commands_need_their_context() {
        let terminal = Context {
            focus: Focus::Terminal,
            thread: true,
            busy: true,
        };
        assert_eq!(found("mod+b", terminal, &[]), None);
        assert_eq!(found("mod+j", terminal, &[]), Some("drawer.toggle"));
        assert_eq!(found("mod+k", terminal, &[]), Some("palette.open"));
        assert_eq!(found("escape", terminal, &[]), None);
        for (focus, stops) in [
            (Focus::Page, true),
            (Focus::Composer { empty: true }, true),
            (Focus::Composer { empty: false }, false),
            (Focus::Field, false),
        ] {
            let context = Context {
                focus,
                thread: true,
                busy: true,
            };
            assert_eq!(found("escape", context, &[]).is_some(), stops, "{focus:?}");
        }
    }

    #[test]
    fn commands_without_an_effect_let_the_key_through() {
        let context = Context::default();
        let none = find(&press("mod+k"), false, &context, &bound(&[]), |_| false);
        assert!(none.is_none());
    }
}

//! The app around the page, on Android and on iOS: the machine switcher, the edges of the screen,
//! the back gesture and files. See `docs/ANDROID.md` and `docs/IOS.md`.
//!
//! The app gives the page an object named `rustycrewShell`. Binary messages go to the core and
//! are those of [`frames`]. Text ones are JSON for the shell, [`ToShell`] and [`ToPage`].

mod frames;
mod link;
pub mod notices;
pub mod settings;
pub mod share;
mod switcher;

pub use link::Native;
pub use switcher::Switcher;

use crate::prefs::storage;
use frames::State;
use futures_channel::oneshot;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::ThreadId;
use serde::{Deserialize, Serialize};
use settings::AppState;
use share::Share;
use std::cell::{Cell, RefCell};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::MessageEvent;

const OBJECT: &str = "rustycrewShell";
/// Field of the object that names the system. The shell of Android has none.
const SYSTEM: &str = "system";
/// Holds the key of the machine whose page this is. The shell adds it.
const MACHINE: &str = "meta[name=rustycrew-machine]";

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToShell<'a> {
    /// Connect, or try again right now.
    Connect,
    /// Whether the page has something to close before the screen itself.
    Back {
        closes: bool,
    },
    /// For the icons of the system's bars, and the language of the app's own screens.
    Look {
        dark: bool,
        /// As chosen in the preferences: `system`, `english` or `french`.
        language: &'a str,
    },
    /// Show the list of machines.
    Machines,
    Switch {
        id: &'a str,
    },
    /// Ask for the fingerprint or the PIN when the app opens.
    Lock {
        on: bool,
    },
    /// Look for a new version of the app.
    Check,
    /// Install the version that was found.
    Update,
    /// Notifications while no page is open.
    Watch {
        on: bool,
    },
    WatchOnlyWaiting {
        on: bool,
    },
    /// Ask Android not to limit the battery use of the app.
    Battery,
    /// Open what Android lets the user choose about notifications.
    NoticeSettings,
    /// Send the text of the clipboard, which a web view cannot read.
    Paste,
    /// What is typed is for a program: no suggestions, and each key at once.
    Plain {
        on: bool,
    },
    /// The page has what was shared, or the user did not want it.
    Taken {
        id: &'a str,
    },
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToPage {
    /// What the system draws over the page, in CSS pixels.
    Insets {
        top: f64,
        right: f64,
        bottom: f64,
        left: f64,
    },
    Machines {
        current: String,
        list: Vec<Machine>,
    },
    /// The back gesture, only after [`ToShell::Back`] said that it closes something.
    Back,
    App(AppState),
    /// The answer to [`ToShell::Paste`].
    Pasted {
        text: String,
    },
    /// A notification of this machine was tapped.
    Open {
        thread: ThreadId,
    },
    /// Again at each connection, until [`ToShell::Taken`].
    Shared(Share),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Machine {
    pub id: String,
    pub name: String,
    /// The way to the one on screen, and the address of the others.
    pub address: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machines {
    pub current: String,
    pub list: Vec<Machine>,
}

/// What the app runs on. Apple lets an app do less than Android does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum System {
    #[default]
    Android,
    Ios,
}

impl System {
    fn named(name: Option<&str>) -> Self {
        match name {
            Some("ios") => Self::Ios,
            _ => Self::Android,
        }
    }
}

/// The app around this page.
#[derive(Clone, Copy)]
pub struct Phone {
    pub system: System,
    shell: StoredValue<JsValue, LocalStorage>,
    pub machines: RwSignal<Machines>,
    /// The address of the machine that answered.
    pub address: RwSignal<String>,
    /// How many menus, dialogs and pickers are open.
    layers: RwSignal<usize>,
    /// Whether the screen has something to close, and how it does.
    screen: RwSignal<Option<(Signal<bool>, Callback<()>)>>,
    /// The app's own settings, once it has told them.
    pub app: RwSignal<Option<AppState>>,
    /// The thread of a notification that was tapped.
    wanted: RwSignal<Option<ThreadId>>,
    /// What another app shared and nobody has placed yet.
    offered: RwSignal<Option<Share>>,
    /// The share heard of last: the shell repeats it until the page has it.
    heard: StoredValue<String>,
}

thread_local! {
    /// Who waits for the clipboard.
    static PASTING: RefCell<Option<oneshot::Sender<String>>> = const { RefCell::new(None) };
    static PHONE: Cell<Option<Phone>> = const { Cell::new(None) };
}

/// The app around this page, `None` in a browser.
pub fn get() -> Option<Phone> {
    PHONE.get()
}

/// Counts what carries `data-layer`, for the back gesture. Call it where one is mounted.
pub fn layer() {
    if let Some(Phone { layers, .. }) = get() {
        layers.update(|open| *open += 1);
        on_cleanup(move || {
            let _ = layers.try_update(|open| *open = open.saturating_sub(1));
        });
    }
}

/// Closes the menu, dialog or picker opened last, as Escape does.
fn close_layer() {
    let Ok(layers) = document().query_selector_all("[data-layer]") else {
        return;
    };
    let last = layers.length().checked_sub(1).and_then(|at| layers.get(at));
    let Some(layer) = last.and_then(|node| node.dyn_into::<web_sys::Element>().ok()) else {
        return;
    };
    if layer.tag_name() == "DIALOG" {
        let options = web_sys::EventInit::new();
        options.set_cancelable(true);
        if let Ok(cancel) = web_sys::Event::new_with_event_init_dict("cancel", &options) {
            let _ = layer.dispatch_event(&cancel);
        }
    } else {
        press_escape(&layer);
    }
}

/// For what closes on the key and has no other way.
pub fn press_escape(on: &web_sys::EventTarget) {
    let options = web_sys::KeyboardEventInit::new();
    options.set_key("Escape");
    options.set_bubbles(true);
    options.set_cancelable(true);
    let key = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &options);
    if let Ok(key) = key {
        let _ = on.dispatch_event(&key);
    }
}

/// Looks for the app around this page and starts to listen to it.
pub fn start() -> Option<Native> {
    let shell = js_sys::Reflect::get(&window(), &OBJECT.into()).ok()?;
    if !shell.is_object() {
        return None;
    }
    // Before anything reads what was kept: all machines share the origin of the page.
    let machine = document().query_selector(MACHINE).ok().flatten();
    if let Some(machine) = machine.and_then(|meta| meta.get_attribute("content")) {
        storage::use_scope(&machine);
    }
    let system = js_sys::Reflect::get(&shell, &SYSTEM.into()).ok();
    let system = system.and_then(|name| name.as_string());
    let phone = Phone {
        system: System::named(system.as_deref()),
        shell: StoredValue::new_local(shell.clone()),
        machines: RwSignal::new(Machines::default()),
        address: RwSignal::new(String::new()),
        layers: RwSignal::new(0),
        screen: RwSignal::new(None),
        app: RwSignal::new(None),
        wanted: RwSignal::new(None),
        offered: RwSignal::new(None),
        heard: StoredValue::new(String::new()),
    };
    PHONE.set(Some(phone));
    let closes = Memo::new(move |_| phone.closes());
    Effect::new(move || {
        let closes = closes.get();
        phone.tell(&ToShell::Back { closes });
    });
    let link = Native::new(
        move |frame| phone.post_bytes(&frame),
        move || phone.tell(&ToShell::Connect),
    );
    let core = link.clone();
    let listener = Closure::<dyn Fn(MessageEvent)>::new(move |event: MessageEvent| {
        let data = event.data();
        if let Some(text) = data.as_string() {
            phone.hear(&text);
        } else {
            let bytes = js_sys::Uint8Array::new(&data).to_vec();
            let state = core.receive(&bytes);
            if let Some(State::Open { address, .. } | State::Moved { address }) = state {
                phone.address.set(address);
            }
        }
    });
    let listener = listener.into_js_value();
    js_sys::Reflect::set(&shell, &"onmessage".into(), &listener).ok()?;
    Some(link)
}

impl Phone {
    fn post(&self, message: &JsValue) {
        self.shell.with_value(|shell| {
            let post = js_sys::Reflect::get(shell, &"postMessage".into());
            if let Ok(post) = post.and_then(JsCast::dyn_into::<js_sys::Function>) {
                let _ = post.call1(shell, message);
            }
        });
    }

    fn post_bytes(&self, bytes: &[u8]) {
        self.post(&js_sys::Uint8Array::from(bytes).buffer());
    }

    fn tell(&self, message: &ToShell) {
        if let Ok(text) = serde_json::to_string(message) {
            self.post(&text.into());
        }
    }

    fn hear(&self, text: &str) {
        match serde_json::from_str(text) {
            Ok(ToPage::Insets {
                top,
                right,
                bottom,
                left,
            }) => inset([
                ("--safe-top", top),
                ("--safe-right", right),
                ("--safe-bottom", bottom),
                ("--safe-left", left),
            ]),
            Ok(ToPage::Machines { current, list }) => {
                let known = list.iter().map(|machine| machine.id.as_str());
                storage::keep_machines(known.chain([current.as_str()]));
                self.machines.set(Machines { current, list });
            }
            Ok(ToPage::Back) => self.back(),
            Ok(ToPage::App(app)) => self.app.set(Some(app)),
            Ok(ToPage::Pasted { text }) => {
                if let Some(waiting) = PASTING.take() {
                    let _ = waiting.send(text);
                }
            }
            Ok(ToPage::Open { thread }) => self.wanted.set(Some(thread)),
            Ok(ToPage::Shared(share)) => self.offer(share),
            // From a newer shell, which does without an answer.
            Err(error) => leptos::logging::warn!("unknown message of the app: {error}"),
        }
    }

    /// The machine on screen, as the user knows it. Tracked.
    pub fn machine(&self) -> String {
        self.machines.with(|machines| {
            let current = machines.list.iter().find(|m| m.id == machines.current);
            current.map_or_else(
                || t!("The machine", "La machine").to_owned(),
                |machine| machine.name.clone(),
            )
        })
    }

    pub fn show_machines(&self) {
        self.tell(&ToShell::Machines);
    }

    fn switch(&self, id: &str) {
        self.tell(&ToShell::Switch { id });
    }

    pub fn look(&self, dark: bool) {
        let kept = storage::get_json::<serde_json::Value>(crate::prefs::KEY);
        let language = kept.as_ref().and_then(|kept| kept["language"].as_str());
        self.tell(&ToShell::Look {
            dark,
            language: language.unwrap_or("system"),
        });
    }

    /// The text of the phone's clipboard, empty when it holds none.
    pub async fn clipboard(&self) -> String {
        let (sender, text) = oneshot::channel();
        PASTING.set(Some(sender));
        self.tell(&ToShell::Paste);
        text.await.unwrap_or_default()
    }

    /// Whether what is typed is for a program, such as a shell.
    pub fn type_plainly(&self, on: bool) {
        self.tell(&ToShell::Plain { on });
    }

    /// Keeps a file among the downloads of the phone. The app says how it went.
    pub fn save(&self, name: &str, bytes: &[u8]) {
        self.post_bytes(&frames::save(name, bytes));
    }

    /// Hands the back gesture to `back` while `closes` holds, for the life of the component.
    pub fn on_back(self, closes: Signal<bool>, back: Callback<()>) {
        self.screen.set(Some((closes, back)));
        on_cleanup(move || {
            let _ = self.screen.try_set(None);
        });
    }

    fn closes(&self) -> bool {
        self.layers.get() > 0 || self.screen.get().is_some_and(|(closes, _)| closes.get())
    }

    fn back(&self) {
        if self.layers.get_untracked() > 0 {
            close_layer();
        } else if let Some((_, back)) = self.screen.get_untracked() {
            back.run(());
        }
    }
}

fn inset(edges: [(&str, f64); 4]) {
    let root = document().document_element();
    let Some(root) = root.and_then(|root| root.dyn_into::<web_sys::HtmlElement>().ok()) else {
        return;
    };
    for (name, pixels) in edges {
        let _ = root.style().set_property(name, &format!("{pixels}px"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_the_shell_are_read() {
        let machines = r#"{"type":"machines","current":"a","list":[{"id":"a","name":"é","address":"http://desk:4577"}]}"#;
        assert_eq!(
            serde_json::from_str::<ToPage>(machines).unwrap(),
            ToPage::Machines {
                current: "a".into(),
                list: vec![Machine {
                    id: "a".into(),
                    name: "é".into(),
                    address: "http://desk:4577".into(),
                }],
            }
        );
        let insets = r#"{"type":"insets","top":24,"right":0,"bottom":16.5,"left":0}"#;
        assert!(serde_json::from_str::<ToPage>(insets).is_ok());
        assert_eq!(
            serde_json::from_str::<ToPage>(r#"{"type":"back"}"#).unwrap(),
            ToPage::Back
        );
        assert_eq!(
            serde_json::from_str::<ToPage>(r#"{"type":"open","thread":"t"}"#).unwrap(),
            ToPage::Open { thread: "t".into() }
        );
    }

    #[test]
    fn a_shell_that_names_no_known_system_is_the_one_of_android() {
        assert_eq!(System::named(Some("ios")), System::Ios);
        for other in [None, Some(""), Some("iOS"), Some("android")] {
            assert_eq!(System::named(other), System::Android, "{other:?}");
        }
    }

    #[test]
    fn the_shell_reads_these_words() {
        let json = |message| serde_json::to_string(&message).unwrap();
        assert_eq!(json(ToShell::Connect), r#"{"type":"connect"}"#);
        assert_eq!(
            json(ToShell::Back { closes: true }),
            r#"{"type":"back","closes":true}"#
        );
        assert_eq!(
            json(ToShell::Switch { id: "a" }),
            r#"{"type":"switch","id":"a"}"#
        );
        assert_eq!(
            json(ToShell::Lock { on: true }),
            r#"{"type":"lock","on":true}"#
        );
        assert_eq!(
            json(ToShell::WatchOnlyWaiting { on: true }),
            r#"{"type":"watch_only_waiting","on":true}"#
        );
        assert_eq!(
            json(ToShell::NoticeSettings),
            r#"{"type":"notice_settings"}"#
        );
        assert_eq!(json(ToShell::Paste), r#"{"type":"paste"}"#);
        assert_eq!(
            json(ToShell::Taken { id: "a" }),
            r#"{"type":"taken","id":"a"}"#
        );
    }

    #[test]
    fn a_share_is_read() {
        let json =
            r#"{"type":"shared","id":"a","text":"","files":[{"name":"é.png","mime":"image/png"}]}"#;
        let Ok(ToPage::Shared(share)) = serde_json::from_str(json) else {
            panic!("not a share");
        };
        assert_eq!(share.files[0].name, "é.png");
        let pasted = serde_json::from_str::<ToPage>(r#"{"type":"pasted","text":""}"#);
        assert_eq!(
            pasted.unwrap(),
            ToPage::Pasted {
                text: String::new()
            }
        );
    }
}

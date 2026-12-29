//! Building blocks shared by every screen.

pub mod button;
pub mod confirm;
pub mod dialog;
pub mod field;
pub mod float;
pub mod highlights;
pub mod icon;
pub mod mark;
pub mod menu;
pub mod motion;
pub mod popover;
pub mod select;
pub mod small;
pub mod splitter;
pub mod status;
pub mod toast;
pub mod tooltip;

pub use button::{Button, IconButton, InlineButton, InlineTone, Kind, Size, button_classes};
pub use confirm::{Choice, Question};
pub use dialog::{AlertDialog, Dialog, Sheet};
pub use field::{Checkbox, Segmented, Switch, TextField};
pub use float::{Align, Side};
pub use icon::{AgentLogo, Brand, Glyph, Icon, Logo};
pub use mark::{GEAR, Mark, MarkState};
pub use menu::{MenuButton, MenuEntry, MenuRequest};
pub use motion::moves;
pub use popover::{HoverCard, Popover};
pub use select::{Combobox, Select, SelectOption};
pub use small::{
    Badge, BadgeKind, CollapsibleSectionHeader, HeaderTone, Kbd, ScrollFade, Skeleton, Spinner,
};
pub use splitter::{Axis, Splitter};
pub use status::PrMark;
pub use toast::Toast;

use crate::palette::{CommandPalette, Page};
use crate::panel::git::{GitDialog, GitDialogHost};
use float::Anchor;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{ProjectId, TerminalId, ThreadId};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};

/// Dialogs any part of the app can open, one at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overlay {
    Palette,
    /// The palette where a project is added.
    AddProject,
    /// The palette where the project of a new thread is chosen.
    NewThread,
    /// The palette where a theme is chosen.
    Themes,
    ProjectActions(ProjectId),
    /// Past sessions of the agents to import, those of one project first.
    PastSessions(Option<ProjectId>),
    /// The setup of T3 Code to import, from the folder when one was given.
    ImportT3(Option<String>),
    /// The palette where a thread is chosen for what another app shared.
    Share,
    /// Opens a file by its name.
    GoToFile,
    /// Finds text in the files of the workspace.
    ProjectSearch,
    /// Chooses the project a thread goes on in.
    MoveThread(ThreadId),
    /// A dialog about the repository of a thread.
    Git(ThreadId, GitDialog),
}

/// The sidebar entry whose name is being edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Renaming {
    Thread(ThreadId),
    Project(ProjectId),
}

/// State of the interface that belongs to no screen in particular.
#[derive(Clone, Copy)]
pub struct Ui {
    pub toasts: toast::Toasts,
    pub overlay: RwSignal<Option<Overlay>>,
    /// The context menu.
    pub menu: RwSignal<Option<MenuRequest>>,
    pub question: RwSignal<Option<confirm::Asked>>,
    /// On a small screen, whether the sidebar covers everything.
    pub nav_open: RwSignal<bool>,
    pub renaming: RwSignal<Option<Renaming>>,
    /// Terminal to show in the drawer or the panel.
    pub terminal: RwSignal<Option<TerminalId>>,
    /// Thread marked unread by hand while it was open.
    pub kept_unread: RwSignal<Option<ThreadId>>,
    /// The picker of the composer is open, so its shortcuts apply.
    pub model_picker: RwSignal<bool>,
    /// Words to look for in a conversation, once it is on screen.
    pub find: RwSignal<Option<(ThreadId, String)>>,
    /// The find bar is over the corner of the conversation.
    pub finding: RwSignal<bool>,
}

impl Ui {
    pub fn new() -> Self {
        Self {
            toasts: toast::Toasts::new(),
            overlay: RwSignal::new(None),
            menu: RwSignal::new(None),
            question: RwSignal::new(None),
            nav_open: RwSignal::new(false),
            renaming: RwSignal::new(None),
            terminal: RwSignal::new(None),
            kept_unread: RwSignal::new(None),
            model_picker: RwSignal::new(false),
            find: RwSignal::new(None),
            finding: RwSignal::new(false),
        }
    }

    pub fn show(&self, overlay: Overlay) {
        self.overlay.set(Some(overlay));
    }

    pub fn close_overlay(&self) {
        self.overlay.set(None);
    }

    /// Opens a context menu for a `contextmenu` event, at the pointer, or at the
    /// element when it came from the keyboard. Not for use inside a dialog: put a
    /// [`MenuButton`] there.
    pub fn context_menu(&self, event: &web_sys::MouseEvent, entries: Vec<MenuEntry>) {
        event.prevent_default();
        event.stop_propagation();
        let from_keyboard = event.client_x() == 0 && event.client_y() == 0;
        let anchor = if from_keyboard {
            document().active_element().map(|e| Anchor::of(&e))
        } else {
            None
        };
        let point = Anchor::point(event.client_x().into(), event.client_y().into());
        self.menu.set(Some(MenuRequest {
            anchor: anchor.unwrap_or(point),
            entries,
        }));
    }
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

/// Everything that floats above the page. Mounted once by the root component.
#[component]
pub fn Hosts() -> impl IntoView {
    let ui = crate::app::use_app().ui;
    view! {
        {move || ui.overlay.get().map(|overlay| match overlay {
            Overlay::Palette => view! { <CommandPalette/> }.into_any(),
            Overlay::AddProject => view! { <CommandPalette page=Page::AddProject/> }.into_any(),
            Overlay::NewThread => view! { <CommandPalette page=Page::NewThread/> }.into_any(),
            Overlay::Themes => view! { <CommandPalette page=Page::Themes/> }.into_any(),
            Overlay::Share => view! { <CommandPalette page=Page::Share/> }.into_any(),
            Overlay::ProjectActions(id) => {
                view! { <crate::sidebar::project_actions::ProjectActions id/> }.into_any()
            }
            Overlay::PastSessions(project) => {
                view! { <crate::sessions::PastSessions project/> }.into_any()
            }
            Overlay::ImportT3(folder) => {
                view! { <crate::t3_import::ImportT3 folder/> }.into_any()
            }
            Overlay::GoToFile => view! { <crate::panel::files::finder::FilePicker/> }.into_any(),
            Overlay::ProjectSearch => {
                view! { <crate::panel::files::finder::ProjectSearch/> }.into_any()
            }
            Overlay::MoveThread(id) => view! { <crate::new_thread::moving::MoveThread id/> }.into_any(),
            Overlay::Git(thread_id, dialog) => {
                view! { <GitDialogHost thread_id dialog/> }.into_any()
            }
        })}
        <crate::sidebar::snooze::SnoozeHost/>
        <confirm::QuestionHost/>
        <menu::MenuHost/>
        <toast::ToastHost/>
        <tooltip::TooltipHost/>
    }
}

/// The element that has the focus, to give it back later.
pub fn focused() -> Option<web_sys::HtmlElement> {
    document().active_element()?.dyn_into().ok()
}

/// Runs `run` when other text is selected, until the calling component is unmounted. The
/// browser tells the document about it, and not the window.
pub fn on_selection_change(run: impl Fn() + 'static) {
    const EVENT: &str = "selectionchange";
    let changed = Closure::<dyn Fn()>::new(run);
    let _ = document().add_event_listener_with_callback(EVENT, changed.as_ref().unchecked_ref());
    let changed = StoredValue::new_local(changed);
    on_cleanup(move || {
        changed.try_with_value(|changed| {
            let _ = document()
                .remove_event_listener_with_callback(EVENT, changed.as_ref().unchecked_ref());
        });
    });
}

/// Gives the focus back to an element that may have left the page.
pub fn refocus(element: Option<&web_sys::HtmlElement>) {
    if let Some(element) = element.filter(|element| element.is_connected()) {
        let _ = element.focus();
    }
}

/// Moves the focus by `step` among the elements of the page that match, going round.
pub fn step_focus(selector: &str, step: i32) {
    let Ok(found) = document().query_selector_all(selector) else {
        return;
    };
    let count = found.length() as i32;
    if count == 0 {
        return;
    }
    let element = |at: i32| -> Option<web_sys::HtmlElement> {
        found.item(at.unsigned_abs())?.dyn_into().ok()
    };
    let focused = focused();
    let at = focused.and_then(|now| (0..count).find(|&at| element(at).as_ref() == Some(&now)));
    let next = match at {
        Some(at) => (at + step).rem_euclid(count),
        None if step > 0 => 0,
        None => count - 1,
    };
    refocus(element(next).as_ref());
}

/// Scrolls as little as needed to show an element.
pub fn scroll_to(element: &web_sys::Element) {
    let options = web_sys::ScrollIntoViewOptions::new();
    options.set_block(web_sys::ScrollLogicalPosition::Nearest);
    options.set_inline(web_sys::ScrollLogicalPosition::Nearest);
    element.scroll_into_view_with_scroll_into_view_options(&options);
}

/// Copies text and says so next to the button that did it. Works without HTTPS too, unlike the browser's clipboard API.
pub fn copy(app: crate::app::App, text: String, what: &'static str) {
    leptos::task::spawn_local(async move {
        if write_clipboard(&text).await {
            app.ui
                .toasts
                .at_focus(t!(format!("{what} copied"), format!("Copié : {what}")));
        } else {
            app.ui.toasts.error(
                t!(
                    "The browser refused to copy.",
                    "Le navigateur a refusé la copie."
                )
                .to_owned(),
            );
        }
    });
}

/// Whether [`read_clipboard`] can work here. Browsers offer it on HTTPS and on localhost only.
pub fn can_read_clipboard() -> bool {
    crate::phone::get().is_some()
        || js_sys::Reflect::get(&window().navigator(), &JsValue::from_str("clipboard"))
            .and_then(|clipboard| js_sys::Reflect::get(&clipboard, &JsValue::from_str("readText")))
            .is_ok_and(|read| read.is_function())
}

/// The text of the clipboard. `None` when the browser or the user refused.
pub async fn read_clipboard() -> Option<String> {
    if let Some(phone) = crate::phone::get() {
        return Some(phone.clipboard().await);
    }
    let text = window().navigator().clipboard().read_text();
    let text = wasm_bindgen_futures::JsFuture::from(text).await.ok()?;
    text.as_string()
}

/// Copies text without a word about it. Returns whether the browser let it.
pub async fn write_clipboard(text: &str) -> bool {
    let navigator = window().navigator();
    let has_api = js_sys::Reflect::get(&navigator, &JsValue::from_str("clipboard"))
        .is_ok_and(|clipboard| !clipboard.is_undefined());
    if has_api {
        let written = navigator.clipboard().write_text(text);
        if wasm_bindgen_futures::JsFuture::from(written).await.is_ok() {
            return true;
        }
    }
    copy_through_selection(text).unwrap_or(false)
}

fn copy_through_selection(text: &str) -> Option<bool> {
    let before = focused();
    // Inside an open dialog the rest of the page cannot be selected.
    let host = document()
        .query_selector("dialog:modal")
        .ok()
        .flatten()
        .or_else(|| document().body().map(Into::into))?;
    let area: web_sys::HtmlTextAreaElement = document()
        .create_element("textarea")
        .ok()?
        .dyn_into()
        .ok()?;
    area.set_value(text);
    area.set_class_name("offscreen");
    host.append_child(&area).ok()?;
    area.select();
    let copied = document()
        .dyn_into::<web_sys::HtmlDocument>()
        .ok()?
        .exec_command("copy")
        .unwrap_or(false);
    area.remove();
    refocus(before.as_ref());
    Some(copied)
}

/// A number no other element of the page uses, to build ids.
pub fn unique() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

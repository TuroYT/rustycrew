//! The frame: sidebar, screen, right panel, terminal drawer, and the window that settings
//! and usage open in. Styles: `styles/layout.css`.
//!
//! What is inside each part lives elsewhere: `sidebar`, `thread`, `new_thread`, `panel`,
//! `settings`, `usage`.

mod areas;
mod back;
mod details;
mod drawer;
mod header;
mod modal;
mod panel;
mod sidebar;
pub mod titlebar;

pub use details::{DetailsToggle, StartDetails};
pub use header::{Crumb, WorkspaceHeader};
pub use modal::RouteModal;

use crate::app::{App, use_app};
use crate::connection::Banner;
use crate::panel::Surface;
use crate::router::Route;
use crate::ui::{Kind, Size, button_classes};
use leptos::prelude::*;
use rustycrew_i18n::t;
use wasm_bindgen::{JsCast, closure::Closure};

/// The sidebar is a sheet over the screen. Same width as in `styles/layout.css`.
const PHONE: &str = "(max-width: 767px)";
/// The right panel is a sheet over the conversation.
/// A window where the panel is a sheet over the conversation.
pub const NARROW: &str = "(max-width: 980px)";

/// What every part of the frame asks about the window.
#[derive(Clone, Copy)]
struct Frame {
    app: App,
    phone: Signal<bool>,
    narrow: Signal<bool>,
    /// Width of the window in pixels.
    window: RwSignal<f64>,
    /// How the thread details card is shown, if it is.
    details: RwSignal<Option<details::Details>>,
    /// Whether the card has its place beside the conversation.
    details_fit: RwSignal<bool>,
    /// Whether the card shows on the start screen.
    start_details: RwSignal<bool>,
    /// The sidebar gives its place to the screen. It follows what the user asked for once
    /// everything knows where it slides from.
    sidebar_closed: RwSignal<bool>,
}

/// What gives way when something opens or closes beside it.
// not translated: a selector
const BESIDE: &str = ".main .lane, .main .topbar .crumbs";

impl Frame {
    fn start(app: App) -> Self {
        let width = || {
            let width = window().inner_width().ok();
            width.and_then(|width| width.as_f64()).unwrap_or(1280.0)
        };
        let size = RwSignal::new(width());
        let listener = window_event_listener(leptos::ev::resize, move |_| size.set(width()));
        on_cleanup(move || listener.remove());
        Self {
            app,
            phone: media(PHONE),
            narrow: media(NARROW),
            window: size,
            details: RwSignal::new(None),
            details_fit: RwSignal::new(false),
            start_details: RwSignal::new(true),
            sidebar_closed: RwSignal::new(false),
        }
    }

    /// The threads cover the screen of a phone.
    fn nav_covers(&self) -> bool {
        self.phone.get() && self.app.ui.nav_open.get()
    }

    fn sidebar_shown(&self) -> bool {
        if self.phone.get() {
            self.app.ui.nav_open.get()
        } else {
            self.app.prefs.with(|prefs| prefs.sidebar_open)
        }
    }

    fn panel_shown(&self) -> bool {
        self.app.panels.is_open()
    }

    /// The text makes room for the details card. A screen without one does as the start screen,
    /// so that its text starts where that of the others does.
    fn makes_room(&self) -> bool {
        if self.app.router.workspace.with(has_buttons) {
            self.details.get() == Some(details::Details::Beside)
        } else {
            self.details_fit.get() && self.start_details.get()
        }
    }

    /// The panel floats over the conversation instead of standing beside it.
    fn panel_is_sheet(&self) -> bool {
        self.narrow.get() && !self.app.panels.read(|panel| panel.maximized)
    }

    /// The room that the fixed buttons take at the end of the bar of the screen. They stand
    /// over the panel when it is open beside it.
    fn buttons(&self) -> &'static str {
        let over_panel = self.panel_shown() && !self.panel_is_sheet();
        let shown = self.app.router.workspace.with(has_buttons);
        match (shown && !over_panel, self.app.shell.full_access()) {
            (false, _) => "0rem",
            (true, true) => "calc(2 * var(--titlebar-control) + 2 * var(--titlebar-gap))",
            (true, false) => "calc(var(--titlebar-control) + var(--titlebar-gap))",
        }
    }

    /// Settings or usage are open.
    fn has_modal(&self) -> bool {
        self.app.router.route.with(Route::is_modal)
    }
}

/// The buttons of the panel and the terminal only mean something over a thread, or over a
/// thread to be.
fn has_buttons(screen: &Route) -> bool {
    matches!(screen, Route::New { .. } | Route::Thread(_))
}

/// Whether a media query matches, kept up to date.
pub fn media(query: &str) -> Signal<bool> {
    let list = window().match_media(query).ok().flatten();
    let matches = RwSignal::new(list.as_ref().is_some_and(|list| list.matches()));
    if let Some(list) = list {
        let source = list.clone();
        let listener = Closure::<dyn Fn()>::new(move || {
            let _ = matches.try_set(source.matches());
        });
        let _ = list.add_event_listener_with_callback("change", listener.as_ref().unchecked_ref());
        let kept = StoredValue::new_local((list, listener));
        on_cleanup(move || {
            kept.try_with_value(|(list, listener)| {
                let listener = listener.as_ref().unchecked_ref();
                let _ = list.remove_event_listener_with_callback("change", listener);
            });
        });
    }
    matches.into()
}

/// Runs `then` when Escape is pressed while `active` holds, unless something nearer to the
/// user took it: a menu, a dialog, a field being emptied. A held key counts once.
pub fn on_escape(active: impl Fn() -> bool + 'static, then: impl Fn() + 'static) {
    let listener = window_event_listener(leptos::ev::keydown, move |event| {
        let taken = event.default_prevented() || event.repeat() || event.is_composing();
        if event.key() == "Escape" && !taken && untrack(&active) {
            event.prevent_default();
            then();
        }
    });
    on_cleanup(move || listener.remove());
}

/// Whether a sheet lies over the conversation, which Escape closes before anything else.
pub fn is_covered() -> bool {
    matches!(
        document().query_selector(".scrim, .details-away"),
        Ok(Some(_))
    )
}

/// Everything once connected.
#[component]
pub fn Layout() -> impl IntoView {
    let app = use_app();
    let frame = Frame::start(app);
    frame.sidebar_closed.set(untrack(|| !frame.sidebar_shown()));
    provide_context(frame);
    crate::ui::motion::watch_presses();
    crate::ui::motion::keep_in_step();
    commands(frame);
    back::follow(frame);
    follow_keyboard();
    // A phone opened on the start page shows the threads, not an empty form.
    let has_threads = app
        .shell
        .threads
        .with_untracked(|threads| !threads.is_empty());
    let at_start = matches!(
        app.router.route.get_untracked(),
        Route::New { project: None }
    );
    app.ui.nav_open.set(at_start && has_threads);
    // Settings keep their window when going from one page to the next.
    let modal = Memo::new(move |_| app.router.route.with(std::mem::discriminant));
    let has_thread = Memo::new(move |_| app.router.thread().is_some());
    let maximized = Memo::new(move |_| app.panels.read(|panel| panel.open && panel.maximized));

    view! {
        <div
            class="app"
            class:sidebar-closed=move || !frame.phone.get() && frame.sidebar_closed.get()
            class:sidebar-open=move || frame.nav_covers()
        >
            <sidebar::SidebarFrame/>
            <div
                class="workspace" inert=move || frame.has_modal() || frame.nav_covers()
                style:--titlebar-end=move || frame.buttons()
            >
                <main
                    class="main" class:covered=move || maximized.get()
                    class:details-beside=move || frame.makes_room()
                    // not translated: names the area in the page
                    data-area="Conversation" tabindex="-1"
                    inert=move || frame.panel_shown() && frame.panel_is_sheet()
                >
                    <Banner/>
                    <details::DetailsCanvas/>
                    <Screen/>
                    <details::DetailsSlot/>
                    <drawer::Drawer/>
                </main>
                <panel::PanelFrame/>
            </div>
            <titlebar::Titlebar/>
            {move || has_thread.get().then(|| view! { <ThreadCommands/> })}
            {move || {
                // Reading it, since a memo nobody reads never changes.
                modal.with(|_| ());
                untrack(|| match app.router.route.get() {
                    Route::Settings(_) => Some(view! { <crate::settings::Settings/> }.into_any()),
                    Route::Usage => Some(view! { <crate::usage::Usage/> }.into_any()),
                    _ => None,
                })
            }}
        </div>
    }
}

fn commands(frame: Frame) {
    let app = frame.app;
    app.commands
        .on("area.next", move || areas::cycle(areas::Step::Next));
    app.commands
        .on("area.previous", move || areas::cycle(areas::Step::Previous));
    app.commands.on("nav.back", move || app.router.back());
    app.commands.on("nav.forward", move || app.router.forward());
    // Pairing again mounts the frame anew, so the access never changes underneath it.
    if untrack(|| app.shell.full_access()) {
        app.commands.on("drawer.toggle", move || {
            if untrack(|| app.current_project()).is_some() {
                app.panels.toggle_drawer();
            }
        });
        app.commands.on("terminal.new", move || {
            if let Some(project) = untrack(|| app.current_project()) {
                app.open_terminal(&project, None);
            }
        });
    }
}

/// The commands of the right panel, while there is a thread to show one for.
#[component]
fn ThreadCommands() -> impl IntoView {
    let app = use_app();
    let on = move |id: &'static str, run: fn(App)| app.commands.on(id, move || run(app));
    on("panel.toggle", |app| {
        app.panels.update_current(|panel| panel.open = !panel.open);
    });
    on("panel.maximize", |app| {
        app.panels.update_current(|panel| {
            // From a closed panel, it opens at its full size.
            panel.maximized = !(panel.open && panel.maximized);
            panel.open = true;
        });
    });
    on("panel.reopen", |app| {
        app.panels.update_current(|panel| {
            panel.reopen();
        });
    });
    on("panel.diff", |app| crate::panel::toggle(app, Surface::DIFF));
    on("panel.crew", |app| crate::panel::toggle(app, Surface::Crew));
    if untrack(|| app.shell.full_access()) {
        on("panel.files", |app| {
            crate::panel::toggle(app, Surface::Files)
        });
    }
}

/// Keeps the frame above the on-screen keyboard where it covers the page instead of
/// shrinking it, as on iPhones.
fn follow_keyboard() {
    let Some(viewport) = window().visual_viewport() else {
        return;
    };
    let resized = {
        let viewport = viewport.clone();
        move || {
            let Some(root) = document().document_element() else {
                return;
            };
            let root: web_sys::HtmlElement = root.unchecked_into();
            // Zooming in also makes the viewport smaller.
            let _ = if viewport.scale() > 1.01 {
                root.style().remove_property("--app-height").map(|_| ())
            } else {
                // The browser also scrolls the page to the field.
                window().scroll_to_with_x_and_y(0.0, 0.0);
                let height = format!("{}px", viewport.height());
                root.style().set_property("--app-height", &height)
            };
        }
    };
    let listener = Closure::<dyn Fn()>::new(resized).into_js_value();
    viewport.set_onresize(Some(listener.unchecked_ref()));
}

/// The screen the address asks for. It stays where it was under the settings.
///
/// Every address gets a screen of its own. Drawn over the one before, a component would keep
/// the handlers put on it there next to the new ones (`AnyViewWithAttrs::rebuild` in tachys
/// 0.2), and the first of them reads what went away with the other thread.
#[component]
fn Screen() -> impl IntoView {
    let app = use_app();
    let shown = move || [app.router.workspace.get()];
    view! {
        <For each=shown key=Route::clone let:route>
            {screen(app, route)}
        </For>
    }
}

fn screen(app: App, route: Route) -> AnyView {
    match route {
        Route::New { project } => {
            view! { <crate::new_thread::NewThread project_id=project/> }.into_any()
        }
        Route::Thread(thread_id) => {
            view! { <crate::thread::view::ThreadView thread_id/> }.into_any()
        }
        Route::PullRequests => view! { <crate::pull_requests::PullRequests/> }.into_any(),
        // Those two open over a screen: `Router::workspace` never names them.
        Route::Settings(_) | Route::Usage | Route::NotFound => {
            let home = app.router.href(Route::New { project: None });
            view! {
                <WorkspaceHeader crumbs=|| view! { <Crumb>{t!("Page not found", "Page introuvable")}</Crumb> }/>
                <div class="empty-page lane">
                    <h2>{t!("Nothing lives at this address.", "Il n’y a rien à cette adresse.")}</h2>
                    <p>{t!("The thread may have been deleted, or the link is not complete.", "Le fil a peut-être été supprimé, ou le lien est incomplet.")}</p>
                    <a class=button_classes(Kind::Primary, Size::Normal) href=home>{t!("Start a new thread", "Commencer un nouveau fil")}</a>
                </div>
            }
            .into_any()
        }
    }
}

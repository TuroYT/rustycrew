//! The frame: sidebar, screen, right panel and terminal drawer.

use crate::app::use_app;
use crate::connection::Banner;
use crate::prefs::PrefsData;
use crate::router::{PanelTab, Route};
use crate::ui::{Axis, Glyph, Icon, IconButton, Splitter};
use leptos::prelude::*;
use rustycrew_proto::ThreadId;
use wasm_bindgen::{JsCast, closure::Closure};

/// Everything once connected.
#[component]
pub fn Layout() -> impl IntoView {
    let app = use_app();
    let default = PrefsData::default();
    let sidebar_open = app.prefs.memo(|p| p.sidebar_open);
    let sidebar_width = app.prefs.memo(|p| p.sidebar_width);
    let panel_width = app.prefs.memo(|p| p.panel_width);
    let on_done = move |()| app.prefs.update(|_| {});
    // Pairing again mounts this anew, so the access never changes underneath it.
    let full_access = untrack(|| app.shell.full_access());
    let panel_thread = Memo::new(move |_| {
        let tab = app.router.panel.get()?;
        app.router
            .thread()
            .filter(|_| tab_allowed(tab, full_access))
    });

    app.commands.on("sidebar.toggle", move || {
        if is_phone() {
            app.ui.nav_open.update(|open| *open = !*open);
        } else {
            app.prefs.update(|p| p.sidebar_open = !p.sidebar_open);
        }
    });
    app.commands.on("panel.toggle", move || {
        let last = app.prefs.with_untracked(|p| p.last_panel);
        let last = if tab_allowed(last, full_access) {
            last
        } else {
            PanelTab::Diff
        };
        app.toggle_panel(app.router.panel.get_untracked().unwrap_or(last));
    });
    app.commands
        .on("panel.diff", move || app.toggle_panel(PanelTab::Diff));
    app.commands
        .on("panel.git", move || app.toggle_panel(PanelTab::Git));
    if full_access {
        app.commands
            .on("panel.files", move || app.toggle_panel(PanelTab::Files));
        app.commands.on("drawer.toggle", move || {
            app.prefs.update(|p| p.drawer_open = !p.drawer_open);
        });
        app.commands.on("terminal.new", move || {
            if let Some(project) = untrack(|| app.current_project()) {
                app.open_terminal(&project, None);
            }
        });
    }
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
    follow_keyboard();

    view! {
        <div
            class="app"
            class:nav-open=move || app.ui.nav_open.get()
            class:sidebar-closed=move || !sidebar_open.get()
            class:panel-open=move || panel_thread.get().is_some()
            style:--sidebar-width=move || format!("{}px", sidebar_width.get())
            style:--panel-width=move || format!("{}px", panel_width.get())
        >
            <crate::sidebar::Sidebar/>
            <Splitter
                axis=Axis::Horizontal label="Sidebar width" size=sidebar_width
                min=200.0 max=440.0 default=default.sidebar_width
                on_resize=move |size| app.prefs.preview(|p| p.sidebar_width = size)
                on_done
            />
            <main class="main">
                <Banner/>
                <Screen/>
                <Drawer/>
            </main>
            {move || panel_thread.get().map(|thread_id| view! {
                <Splitter
                    axis=Axis::Horizontal after=true label="Panel width" size=panel_width
                    min=320.0 max=1100.0 default=default.panel_width
                    on_resize=move |size| app.prefs.preview(|p| p.panel_width = size)
                    on_done
                />
                <Panel thread_id/>
            })}
        </div>
    }
}

/// Whether the sidebar is a screen of its own. Same width as in `styles/layout.css`.
fn is_phone() -> bool {
    let query = window().match_media("(max-width: 639px)");
    query.ok().flatten().is_some_and(|query| query.matches())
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

/// The screen the address asks for.
#[component]
fn Screen() -> impl IntoView {
    let app = use_app();
    move || match app.router.route.get() {
        Route::New { project } => {
            view! { <crate::new_thread::NewThread project_id=project/> }.into_any()
        }
        Route::Thread(thread_id) => {
            view! { <crate::thread::view::ThreadView thread_id/> }.into_any()
        }
        Route::Settings(section) => view! { <crate::settings::Settings section/> }.into_any(),
        Route::Usage => view! { <crate::usage::Usage/> }.into_any(),
        Route::Schedules => view! { <crate::schedules::Schedules/> }.into_any(),
        Route::NotFound => view! {
            <TopBar title="Page not found"/>
            <div class="empty">
                <p>"Nothing lives at this address."</p>
                <a class="button" href="/">"Start a new thread"</a>
            </div>
        }
        .into_any(),
    }
}

/// The bar at the top of a screen: a way back to the threads, the title, and what the
/// screen puts on the right.
#[component]
pub fn TopBar(
    #[prop(into)] title: Signal<String>,
    /// Quieter text after the title: project, branch.
    #[prop(optional, into)]
    subtitle: MaybeProp<String>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let app = use_app();
    let sidebar_open = app.prefs.memo(|p| p.sidebar_open);
    view! {
        <header class="topbar">
            // One of the two shows, depending on the width of the window.
            <span class="only-narrow">
                <IconButton icon=Icon::ArrowLeft label="Threads" on:click=move |_| app.ui.nav_open.set(true)/>
            </span>
            <Show when=move || !sidebar_open.get()>
                <span class="only-wide">
                    <IconButton
                        icon=Icon::Sidebar label="Show the sidebar" command="sidebar.toggle"
                        on:click=move |_| app.prefs.update(|p| p.sidebar_open = true)
                    />
                </span>
            </Show>
            <h1 class="topbar-title" dir="auto">{title}</h1>
            {move || subtitle.get().map(|text| view! { <span class="topbar-subtitle">{text}</span> })}
            <div class="topbar-actions">{children.map(|children| children())}</div>
        </header>
    }
}

/// Buttons that show the drawer and the panel, for the top bar of a thread.
#[component]
pub fn PanelToggles() -> impl IntoView {
    let app = use_app();
    let drawer = app.prefs.memo(|p| p.drawer_open);
    view! {
        <Show when=move || app.shell.full_access()>
        <IconButton
            icon=Icon::Drawer label="Terminal" command="drawer.toggle" pressed=Signal::from(drawer)
            on:click=move |_| { app.commands.run("drawer.toggle"); }
        />
        </Show>
        <IconButton
            icon=Icon::Panel label="Panel" command="panel.toggle"
            pressed=Signal::derive(move || app.router.panel.get().is_some())
            on:click=move |_| { app.commands.run("panel.toggle"); }
        />
    }
}

/// The right panel of a thread. To add a tab, add a variant to [`PanelTab`], an icon
/// and a line in the `match` below.
#[component]
fn Panel(thread_id: ThreadId) -> impl IntoView {
    let app = use_app();
    let tabs = PanelTab::ALL
        .iter()
        .filter(|tab| tab_allowed(**tab, untrack(|| app.shell.full_access())))
        .map(|&tab| {
            let chosen = move || app.router.panel.get() == Some(tab);
            let icon = match tab {
                PanelTab::Diff => Icon::Diff,
                PanelTab::Files => Icon::Folder,
                PanelTab::Git => Icon::Branch,
                PanelTab::Terminal => Icon::Terminal,
            };
            view! {
                <button
                    type="button" role="tab" class="tab"
                    id=format!("tab-{}", tab.slug())
                    aria-controls="panel-body"
                    aria-selected=move || if chosen() { "true" } else { "false" }
                    tabindex=move || if chosen() { "0" } else { "-1" }
                    on:click=move |_| show_tab(app, tab)
                >
                    <Glyph icon/>
                    <span>{tab.label()}</span>
                </button>
            }
        })
        .collect_view();
    let on_key = move |event: web_sys::KeyboardEvent| {
        let step = match event.key().as_str() {
            "ArrowRight" => 1,
            "ArrowLeft" => -1,
            _ => return,
        };
        event.prevent_default();
        let full_access = untrack(|| app.shell.full_access());
        if let Some(tab) = app
            .router
            .panel
            .get_untracked()
            .map(|tab| neighbour_tab(tab, step, full_access))
        {
            show_tab(app, tab);
            let tab = document().get_element_by_id(&format!("tab-{}", tab.slug()));
            crate::ui::refocus(tab.map(JsCast::unchecked_into).as_ref());
        }
    };
    view! {
        <aside class="panel" aria-label="Panel">
            <div class="panel-head">
                <div class="tabs" role="tablist" on:keydown=on_key>{tabs}</div>
                <IconButton
                    icon=Icon::Close label="Close the panel" command="panel.toggle"
                    on:click=move |_| app.router.set_panel(None)
                />
            </div>
            <div class="panel-body" id="panel-body" role="tabpanel">
                {move || {
                    let thread_id = thread_id.clone();
                    app.router.panel.get().map(|tab| match tab {
                        PanelTab::Diff => view! { <crate::panel::diff::DiffPanel thread_id/> }.into_any(),
                        PanelTab::Files => view! { <crate::panel::files::FilesPanel thread_id/> }.into_any(),
                        PanelTab::Git => view! { <crate::panel::git::GitPanel thread_id/> }.into_any(),
                        PanelTab::Terminal => {
                            view! { <crate::panel::terminal::TerminalDeck in_drawer=false/> }.into_any()
                        }
                    })
                }}
            </div>
        </aside>
    }
}

fn show_tab(app: crate::app::App, tab: PanelTab) {
    app.prefs.update(|p| p.last_panel = tab);
    app.router.set_panel(Some(tab));
}

/// Files and terminals show more of the machine than a read-only device may see.
fn tab_allowed(tab: PanelTab, full_access: bool) -> bool {
    full_access || matches!(tab, PanelTab::Diff | PanelTab::Git)
}

fn neighbour_tab(tab: PanelTab, step: isize, full_access: bool) -> PanelTab {
    let mut allowed = PanelTab::ALL.to_vec();
    allowed.retain(|tab| tab_allowed(*tab, full_access));
    let at = allowed.iter().position(|other| *other == tab).unwrap_or(0) as isize;
    allowed[(at + step).rem_euclid(allowed.len() as isize) as usize]
}

/// Terminals under the conversation, or under the new thread form of a project.
#[component]
fn Drawer() -> impl IntoView {
    let app = use_app();
    let height = app.prefs.memo(|p| p.drawer_height);
    let open = app.prefs.memo(|p| p.drawer_open);
    let shown = Memo::new(move |_| {
        open.get() && app.shell.full_access() && app.current_project().is_some()
    });
    view! {
        <Show when=move || shown.get()>
            <Splitter
                axis=Axis::Vertical after=true label="Terminal height" size=height
                min=120.0 max=800.0 default=PrefsData::default().drawer_height
                on_resize=move |size| app.prefs.preview(|p| p.drawer_height = size)
                on_done=move |()| app.prefs.update(|_| {})
            />
            <section class="drawer" aria-label="Terminal" style:height=move || format!("{}px", height.get())>
                <crate::panel::terminal::TerminalDeck in_drawer=true/>
            </section>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_go_round_and_skip_what_is_not_allowed() {
        assert_eq!(neighbour_tab(PanelTab::Diff, 1, true), PanelTab::Files);
        assert_eq!(neighbour_tab(PanelTab::Diff, -1, true), PanelTab::Terminal);
        assert_eq!(neighbour_tab(PanelTab::Terminal, 1, true), PanelTab::Diff);
        assert_eq!(neighbour_tab(PanelTab::Diff, 1, false), PanelTab::Git);
        assert_eq!(neighbour_tab(PanelTab::Git, 1, false), PanelTab::Diff);
        assert_eq!(neighbour_tab(PanelTab::Files, 1, false), PanelTab::Git);
    }
}

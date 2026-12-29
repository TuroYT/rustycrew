//! The buttons that stay in place whatever opens or closes under them.

use super::Frame;
use crate::ui::{Icon, IconButton, Kind};
use leptos::prelude::*;
use rustycrew_i18n::t;

/// Ids of the buttons that get the focus back when what they opened closes.
pub const SIDEBAR_TOGGLE: &str = "sidebar-toggle";
pub const PANEL_TOGGLE: &str = "panel-toggle";

/// Gives the focus to one of the buttons, if nothing else has it.
pub fn focus(id: &str) {
    let button = document().get_element_by_id(id);
    let button = button.and_then(|button| wasm_bindgen::JsCast::dyn_into(button).ok());
    crate::ui::refocus(button.as_ref());
}

/// Whether the focus fell back to the page because its element went away.
pub fn focus_is_lost() -> bool {
    let active = document().active_element();
    active.is_none_or(|element| element.tag_name() == "BODY")
}

/// Whether the focus is inside what the selector finds.
pub fn has_focus(within: &str) -> bool {
    let active = document().active_element();
    active.is_some_and(|element| matches!(element.closest(within), Ok(Some(_))))
}

#[component]
pub fn Titlebar() -> impl IntoView {
    let frame = expect_context::<Frame>();
    let app = frame.app;
    let sidebar = Memo::new(move |_| frame.sidebar_shown());
    let toggle_sidebar = move || {
        if frame.phone.get_untracked() {
            app.ui.nav_open.update(|open| *open = !*open);
        } else {
            app.prefs.update(|p| p.sidebar_open = !p.sidebar_open);
        }
    };
    app.commands.on("sidebar.toggle", toggle_sidebar);
    let has_buttons = Memo::new(move |_| app.router.workspace.with(super::has_buttons));
    view! {
        <div class="titlebar-start" inert=move || frame.has_modal()>
            <IconButton
                icon=Signal::derive(move || {
                    if sidebar.get() { Icon::PanelLeftClose } else { Icon::PanelLeft }
                })
                label={t!("Toggle main sidebar", "Afficher ou masquer la barre latérale")} command="sidebar.toggle" attr:id=SIDEBAR_TOGGLE
                attr:aria-expanded=move || if sidebar.get() { "true" } else { "false" }
                on:click=move |_| toggle_sidebar()
            />
        </div>
        <Show when=move || has_buttons.get()>
            <Controls/>
        </Show>
    }
}

#[component]
fn Controls() -> impl IntoView {
    let frame = expect_context::<Frame>();
    let app = frame.app;
    let run = move |id: &'static str| {
        app.commands.run(id);
    };
    let open = Memo::new(move |_| frame.panel_shown());
    let maximized = Memo::new(move |_| app.panels.read(|panel| panel.maximized));
    let drawer = Memo::new(move |_| app.panels.drawer());
    let no_thread = Memo::new(move |_| app.router.thread().is_none());
    let no_project = Memo::new(move |_| app.current_project().is_none());
    view! {
        <div class="titlebar-end" inert=move || frame.has_modal() || frame.nav_covers()>
            <Show when=move || open.get()>
                <IconButton
                    icon=Signal::derive(move || {
                        if maximized.get() { Icon::Minimize2 } else { Icon::Maximize2 }
                    })
                    label=Signal::derive(move || {
                        let label = if maximized.get() {
                            t!("Restore panel size", "Rétablir la taille du panneau")
                        } else {
                            t!("Maximize panel", "Agrandir le panneau")
                        };
                        label.to_owned()
                    })
                    command="panel.maximize" kind=Kind::GhostMuted
                    on:click=move |_| run("panel.maximize")
                />
            </Show>
            <Show when=move || app.shell.full_access()>
                <IconButton
                    icon=Icon::PanelBottom label={t!("Toggle terminal drawer", "Afficher ou masquer le terminal")} command="drawer.toggle"
                    kind=Kind::GhostMuted
                    pressed=Signal::derive(move || drawer.get() && !no_project.get())
                    disabled=no_project
                    on:click=move |_| run("drawer.toggle")
                />
            </Show>
            <span
                data-tip=move || no_thread.get().then_some(t!("The panel opens once the thread has started.", "Le panneau s’ouvre une fois le fil commencé."))
            >
                <IconButton
                    icon=Icon::PanelRight label={t!("Toggle right panel", "Afficher ou masquer le panneau de droite")} command="panel.toggle"
                    kind=Kind::GhostMuted
                    pressed=open disabled=no_thread attr:id=PANEL_TOGGLE
                    on:click=move |_| run("panel.toggle")
                />
            </span>
        </div>
    }
}

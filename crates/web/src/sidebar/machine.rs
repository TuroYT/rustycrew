//! The name of the machine on screen, which opens the menu of the others. For the app and for
//! the pages of a Connect server.

use crate::app::use_app;
use crate::net::Connection;
use crate::ui::{Glyph, Icon, MenuButton, MenuEntry};
use leptos::prelude::*;
use rustycrew_i18n::t;

#[component]
pub fn MachineButton(
    name: Signal<String>,
    entries: impl Fn() -> Vec<MenuEntry> + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let status = use_app().net.status;
    // The list of threads hides the banner of the conversation, which says more.
    let lost = Memo::new(move |_| status.with(|status| *status != Connection::Live));
    view! {
        <MenuButton
            label=Signal::derive(move || t!(format!("Machine: {}", name.get()), format!("Machine : {}", name.get())))
            entries class="brand machine-switcher"
        >
            <img src=crate::router::file("icon.svg") alt="" width="16" height="16"/>
            <span class="truncate" dir="auto">{move || name.get()}</span>
            <Glyph icon=Icon::ChevronsUpDown/>
            {move || lost.get().then(|| view! { <span class="machine-lost">{t!("Not connected", "Non connecté")}</span> })}
        </MenuButton>
    }
}

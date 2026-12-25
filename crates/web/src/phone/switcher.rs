//! The machine on screen, and the way to the others.

use super::Phone;
use crate::app::use_app;
use crate::net::Connection;
use crate::ui::{Glyph, Icon, MenuButton, MenuEntry};
use leptos::prelude::*;

/// Stands where the name of the product is in a browser.
#[component]
pub fn Switcher(phone: Phone) -> impl IntoView {
    let status = use_app().net.status;
    // The list of threads hides the banner of the conversation, which says more.
    let lost = Memo::new(move |_| status.with(|status| *status != Connection::Live));
    let entries = move || {
        let machines = phone.machines.get_untracked();
        let mut entries: Vec<MenuEntry> = machines
            .list
            .into_iter()
            .map(|machine| {
                let current = machine.id == machines.current;
                let choose = move || {
                    if !current {
                        phone.switch(&machine.id);
                    }
                };
                MenuEntry::item(machine.name, choose)
                    .hint(machine.address)
                    .checked(Signal::stored(current))
                    .into()
            })
            .collect();
        entries.push(MenuEntry::Separator);
        let manage = MenuEntry::item("Add or remove machines", move || phone.show_machines());
        entries.push(manage.icon(Icon::Plus).into());
        entries
    };
    view! {
        <MenuButton
            label=Signal::derive(move || format!("Machine: {}", phone.machine()))
            entries class="brand machine-switcher"
        >
            <img src="/icon.svg" alt="" width="16" height="16"/>
            <span class="truncate" dir="auto">{move || phone.machine()}</span>
            <Glyph icon=Icon::ChevronsUpDown/>
            {move || lost.get().then(|| view! { <span class="machine-lost">"Not connected"</span> })}
        </MenuButton>
    }
}

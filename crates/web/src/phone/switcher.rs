//! The machine on screen, and the way to the others.

use super::Phone;
use crate::sidebar::machine::MachineButton;
use crate::ui::{Icon, MenuEntry};
use leptos::prelude::*;
use rustycrew_i18n::t;

/// Stands where the name of the product is in a browser.
#[component]
pub fn Switcher(phone: Phone) -> impl IntoView {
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
        let manage = MenuEntry::item(
            t!("Add or remove machines", "Ajouter ou retirer des machines"),
            move || phone.show_machines(),
        );
        entries.push(manage.icon(Icon::Plus).into());
        entries
    };
    view! { <MachineButton name=Signal::derive(move || phone.machine()) entries/> }
}

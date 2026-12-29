//! The machine on screen, and the way to the others of the account.

use super::{Remote, path_of};
use crate::sidebar::machine::MachineButton;
use crate::ui::{Icon, MenuEntry};
use leptos::prelude::*;
use rustycrew_i18n::t;

/// Another machine is another page: nothing of this one stays behind.
fn leave(path: &str) {
    let _ = location().assign(path);
}

/// Stands where the name of the product is on a page that the machine itself sent.
#[component]
pub fn Switcher(remote: Remote) -> impl IntoView {
    let entries = move || {
        let current = remote.id.get_value();
        let machines = remote.list.machines.get_untracked().unwrap_or_default();
        let mut entries: Vec<MenuEntry> = machines
            .into_iter()
            .map(|named| {
                let machine = named.machine;
                let is_current = machine.id == current;
                let choose = move || {
                    if !is_current {
                        leave(&path_of(&machine.id));
                    }
                };
                MenuEntry::item(named.title, choose)
                    .hint(if machine.online {
                        t!("Online", "En ligne")
                    } else {
                        t!("Offline", "Hors ligne")
                    })
                    .checked(Signal::stored(is_current))
                    .into()
            })
            .collect();
        entries.push(MenuEntry::Separator);
        let all = MenuEntry::item(t!("All machines", "Toutes les machines"), || leave("/"));
        entries.push(all.icon(Icon::Server).into());
        entries
    };
    view! { <MachineButton name=Signal::derive(move || remote.name()) entries/> }
}

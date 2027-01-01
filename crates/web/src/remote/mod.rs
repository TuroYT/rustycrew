//! A machine opened through the Connect server that sent this page, at `/m/{id}/`. The server
//! carries what passes and cannot read it: see `docs/CONNECT.md`.

mod line;
mod link;
mod switcher;
pub mod vault;

pub use link::approve;
pub use switcher::Switcher;

use crate::app::{Hosted, Machine as MachineApp};
use crate::connect::list::{Follow, Named};
use crate::connection::{Late, Standalone};
use crate::net::{Connection, Net};
use crate::prefs::storage;
use crate::router;
use crate::ui::{Button, Kind, Size, button_classes};
use leptos::prelude::*;
use link::Peer;
use rustycrew_connect_api::Machine;
use rustycrew_i18n::{common, t};
use rustycrew_proto::ThreadId;
use std::cell::Cell;

/// The machine that this page shows.
#[derive(Clone, Copy)]
pub struct Remote {
    id: StoredValue<String>,
    list: Follow,
    /// As it was when it was last in the list.
    last: Memo<Option<Named>>,
    /// Another key answers under the name that this browser was approved for.
    changed: RwSignal<bool>,
    /// The machine has just said that it does not know this browser any more.
    revoked: RwSignal<bool>,
}

thread_local! {
    static REMOTE: Cell<Option<Remote>> = const { Cell::new(None) };
}

/// The machine behind this page, `None` when the page comes from the machine itself or from the
/// app.
pub fn get() -> Option<Remote> {
    REMOTE.get()
}

/// How a device that may only watch gets to do more.
pub fn more_access() -> &'static str {
    match get() {
        None => t!(
            "Pair it again with full access.",
            "Associez-le à nouveau avec un accès complet."
        ),
        // The page is not told which of the two holds it back.
        Some(_) => t!(
            "Look at its pairing and the machine's rule for browsers.",
            "Vérifiez son association et la règle de la machine pour les navigateurs."
        ),
    }
}

/// Where a machine opens on its Connect server.
pub fn path_of(id: &str) -> String {
    format!("{}/", base_of(id))
}

fn base_of(id: &str) -> String {
    format!("/m/{}", router::encode(id))
}

/// Where a thread of a machine opens.
pub fn thread_path(id: &str, thread: &ThreadId) -> String {
    format!("{}t/{}", path_of(id), router::encode(thread.as_str()))
}

/// What is kept in this browser for a machine goes by its key, which stays the same when the
/// machine is removed and added again.
pub fn scope_of(machine: &Machine) -> String {
    match machine.key.is_empty() {
        true => machine.id.clone(),
        false => machine.key.clone(),
    }
}

/// The id of the machine in a path such as `/m/mac_1/t/thr_1`.
fn id_of(path: &str) -> Option<String> {
    let id = path.strip_prefix("/m/")?.split('/').next()?;
    (!id.is_empty()).then(|| router::decode(id))
}

/// The machine that the address bar asks for.
pub fn asked_for() -> Option<String> {
    id_of(&location().pathname().ok()?)
}

impl Remote {
    /// The machine `id`, on screen or beside it.
    pub fn new(id: String, list: Follow) -> Self {
        let wanted = id.clone();
        Self {
            id: StoredValue::new(id),
            list,
            last: Memo::new(move |last: Option<&Option<Named>>| {
                let found = list.machines.with(|machines| {
                    let mut machines = machines.as_ref()?.iter();
                    machines.find(|named| named.machine.id == wanted).cloned()
                });
                found.or_else(|| last.cloned().flatten())
            }),
            changed: RwSignal::new(false),
            revoked: RwSignal::new(false),
        }
    }

    pub fn link(self) -> Peer {
        Peer::new(self)
    }

    pub fn id(&self) -> String {
        self.id.get_value()
    }

    /// Where this browser keeps what belongs to the machine, once the list has it.
    pub fn scope(&self) -> Option<String> {
        self.machine_untracked().map(|machine| scope_of(&machine))
    }

    /// The machines of the account.
    pub fn list(&self) -> Follow {
        self.list
    }

    /// As the list calls it. Tracked.
    pub fn name(&self) -> String {
        self.last.with(|named| {
            let title = named.as_ref().map(|named| named.title.clone());
            title.unwrap_or_else(|| t!("The machine", "La machine").to_owned())
        })
    }

    fn name_untracked(&self) -> String {
        untrack(|| self.name())
    }

    fn machine_untracked(&self) -> Option<Machine> {
        let id = self.id.get_value();
        self.list.machines.with_untracked(|machines| {
            let mut machines = machines.as_ref()?.iter();
            let found = machines.find(|named| named.machine.id == id);
            found.map(|named| named.machine.clone())
        })
    }

    /// `None` when the server says that the machine is there, else when it was last. Tracked.
    pub fn away(&self) -> Option<Option<rustycrew_proto::Millis>> {
        self.last.with(|named| {
            let machine = &named.as_ref()?.machine;
            (!machine.online).then_some(machine.last_seen_at)
        })
    }

    pub fn changed(&self) -> bool {
        self.changed.get()
    }

    pub fn revoked(&self) -> bool {
        self.revoked.get()
    }

    fn set_changed(&self, changed: bool) {
        self.changed.set(changed);
    }

    fn set_revoked(&self) {
        self.revoked.set(true);
    }

    fn ask_again(&self) {
        self.list.ask();
    }

    /// Connects again as soon as the machine is back, and not at the next try.
    pub fn follow(self, net: Net) {
        Effect::new(move |before: Option<bool>| {
            let away = self.away().is_some();
            if before == Some(true) && !away && !net.is_live() {
                net.wake();
            }
            away
        });
        Effect::new(move || {
            if net.status.with(|status| *status == Connection::Live) {
                self.revoked.set(false);
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Loading,
    Down,
    SignedOut,
    Missing,
    Ready,
}

/// The page of the machine `id`, from the first look at the list.
#[component]
pub fn Open(id: String) -> impl IntoView {
    let signed_out = RwSignal::new(false);
    let opened = StoredValue::new(false);
    let list = Follow::begin(Callback::new(move |()| {
        if opened.get_value() {
            // Signing in again belongs to a page that knows nothing of the machine.
            let _ = location().reload();
        }
        signed_out.set(true);
    }));
    let remote = Remote::new(id, list);
    let stage = Memo::new(move |before: Option<&Stage>| {
        if before == Some(&Stage::Ready) {
            return Stage::Ready;
        }
        if signed_out.get() {
            return Stage::SignedOut;
        }
        let listed = list.machines.with(Option::is_some);
        match remote.last.with(Option::is_some) {
            true => Stage::Ready,
            false if listed => Stage::Missing,
            false if list.problem.with(Option::is_some) => Stage::Down,
            false => Stage::Loading,
        }
    });
    move || {
        match stage.get() {
        Stage::Loading => view! { <Late>{t!("Connecting to the server", "Connexion au serveur")}</Late> }.into_any(),
        Stage::Down => view! {
            <Standalone title={t!("Connect does not answer", "Connect ne répond pas")}>
                <p class="muted" role="status">{move || list.problem.get()}</p>
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm on:click=move |_| list.ask()>{common::RETRY_NOW.get()}</Button>
                </div>
            </Standalone>
        }
        .into_any(),
        Stage::SignedOut => {
            list.stop();
            view! { <Hosted/> }.into_any()
        }
        Stage::Missing => view! {
            <Standalone title={t!("That machine is not in your list", "Cette machine n’est pas dans votre liste")}>
                <p class="muted">{t!("It was removed, or it belongs to another account.", "Elle a été retirée, ou elle appartient à un autre compte.")}</p>
                <div class="standalone-actions"><AllMachines/></div>
            </Standalone>
        }
        .into_any(),
        Stage::Ready => {
            opened.set_value(true);
            enter(remote);
            view! { <MachineApp/> }.into_any()
        }
    }
    }
}

/// Makes the rest of the page work for this machine.
fn enter(remote: Remote) {
    let id = remote.id.get_value();
    router::use_base(base_of(&id));
    let scope = remote.machine_untracked().map(|machine| scope_of(&machine));
    storage::use_scope(&scope.unwrap_or(id));
    REMOTE.set(Some(remote));
}

/// Leaves the machine for the list, which is another page.
#[component]
pub fn AllMachines() -> impl IntoView {
    view! { <a class=button_classes(Kind::Outline, Size::Sm) href="/">{t!("All machines", "Toutes les machines")}</a> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_names_its_machine() {
        assert_eq!(id_of("/m/mac_1").as_deref(), Some("mac_1"));
        assert_eq!(id_of("/m/mac_1/t/thr_1").as_deref(), Some("mac_1"));
        assert_eq!(id_of(&path_of("a/b é")).as_deref(), Some("a/b é"));
        assert_eq!(thread_path("mac_1", &"a/b".into()), "/m/mac_1/t/a%2Fb");
        for other in ["", "/", "/m", "/m/", "/m//t/a", "/machines/mac_1"] {
            assert_eq!(id_of(other), None, "{other}");
        }
    }
}

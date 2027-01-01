//! The machines of the account side by side: their threads in one list, one search over all of
//! them, and how things stand with each. For the pages of a Connect server, the only ones that
//! can reach several machines.
//!
//! The machine on screen keeps its own connection. Each of the others that is there gets one more,
//! made as a page of that machine makes it: with the key that this browser was approved with, and
//! with no more rights than it was given. What another machine says stays with that machine, and
//! opening one of its threads loads the page of that machine. See `docs/CONNECT.md`.
//! Styles: `styles/fleet.css`.

pub mod rows;
pub mod search;
mod view;

pub use view::{All, FoundElsewhere, Home, Notes, Scope};

use crate::app::App;
use crate::connect::list::Follow;
use crate::net::link::Running;
use crate::net::{self, Connection, Listener, Net};
use crate::prefs::storage;
use crate::remote::{self, Remote};
use crate::router::Route;
use crate::state::put;
use crate::state::shell::Shell;
use leptos::prelude::*;
use rows::{Glimpse, Standing, Threads, to_keep};
use rustycrew_proto::*;
use std::cell::Cell;
use std::time::Duration;

/// Where the latest threads of a machine are remembered, among what is kept for it.
const KEPT: &str = "fleet.threads";
/// How long after a change they are written again.
const KEEP_AFTER: Duration = Duration::from_secs(5);
/// A page that nobody looks at lets go of the other machines after this.
const REST_AFTER: Duration = Duration::from_secs(60);
/// What belonged to a machine that left is dropped once nothing on screen can still read it.
const DROP_AFTER: Duration = Duration::from_secs(1);

/// One machine of the list.
#[derive(Clone, Copy)]
pub struct Machine {
    id: StoredValue<String>,
    pub name: Signal<String>,
    pub standing: Memo<Standing>,
    glimpses: Memo<Vec<Glimpse>>,
    net: Net,
    /// Its threads open on this page.
    pub is_here: bool,
}

impl Machine {
    pub fn id(&self) -> String {
        self.id.get_value()
    }

    fn threads(&self) -> Threads {
        Threads {
            machine: self.id(),
            name: self.name.get(),
            glimpses: self.glimpses.get(),
        }
    }
}

/// The machines of the list. `Copy`.
#[derive(Clone, Copy)]
pub struct Fleet {
    here: Option<Machine>,
    others: RwSignal<Vec<Machine>>,
    /// The list shows this machine alone.
    only: RwSignal<Option<String>>,
    /// How many threads it shows.
    most: RwSignal<usize>,
}

thread_local! {
    static FLEET: Cell<Option<Fleet>> = const { Cell::new(None) };
}

/// The machines beside the one on screen. `None` where the page cannot reach any.
pub fn get() -> Option<Fleet> {
    FLEET.get()
}

/// Opens a thread of another machine, which is another page.
pub fn open(machine: &str, thread: &ThreadId) {
    let _ = location().assign(&remote::thread_path(machine, thread));
}

/// Forgets what this browser remembers of the threads of every machine.
pub fn forget() {
    storage::remove_elsewhere(KEPT, &[]);
}

impl Fleet {
    fn new(here: Option<Machine>) -> Self {
        Self {
            here,
            others: RwSignal::new(Vec::new()),
            only: RwSignal::new(None),
            most: RwSignal::new(rows::FIRST),
        }
    }

    /// Whether there is another machine than the one on screen. Tracked.
    pub fn has_others(self) -> bool {
        self.others.with(|others| !others.is_empty())
    }

    /// The machine on screen, then the others. Tracked.
    fn machines(self) -> Vec<Machine> {
        self.here.into_iter().chain(self.others.get()).collect()
    }

    fn machine(self, id: &str) -> Option<Machine> {
        self.machines()
            .into_iter()
            .find(|machine| machine.id.with_value(|known| known == id))
    }

    /// The threads of the machines the list shows. Tracked.
    fn shown(self) -> Vec<Threads> {
        let only = self.only.get();
        let machines = self.machines().into_iter();
        let all = machines.filter(|machine| only.as_ref().is_none_or(|only| *only == machine.id()));
        all.map(|machine| machine.threads()).collect()
    }

    /// The threads of the other machines. Tracked.
    pub fn elsewhere(self) -> Vec<Threads> {
        let others = self.others.get();
        others.iter().map(Machine::threads).collect()
    }

    /// How many threads wait for the user on the other machines. Tracked.
    pub fn waiting_elsewhere(self) -> usize {
        let others = self.others.get();
        let waiting = others.iter().map(|machine| {
            let glimpses = machine.glimpses.read();
            glimpses
                .iter()
                .filter(|glimpse| glimpse.needs_user())
                .count()
        });
        waiting.sum()
    }
}

/// The threads of a machine as far as this page knows them. Tracked.
fn glimpses_of(shell: Shell, live: bool) -> Vec<Glimpse> {
    let projects = shell.projects.read();
    let threads = shell.threads.get();
    let threads = threads.values().filter_map(|thread| {
        thread.with(|thread| {
            let mut projects = projects.iter();
            let project = projects.find(|project| project.id == thread.project_id);
            Glimpse::of(thread, project.map(|project| project.name.as_str()), live)
        })
    });
    threads.collect()
}

/// Whether the machine keeps this browser out.
fn is_refused(connection: &Connection) -> bool {
    matches!(connection, Connection::Unpaired | Connection::Barred)
}

/// Remembers the threads of a machine, for when it is away.
fn keep(net: Net, scope: StoredValue<String>, glimpses: Memo<Vec<Glimpse>>) {
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let written = StoredValue::new(None::<Vec<Glimpse>>);
    let write = move || {
        timer.try_set_value(None);
        // What an unapproved or a lost machine shows is not news.
        if !net.is_live() {
            return;
        }
        let Some(all) = glimpses.try_get_untracked() else {
            return;
        };
        let now = Some(to_keep(all));
        if written.with_value(|written| *written != now) {
            scope.with_value(|scope| storage::set_of(scope, KEPT, &now));
            written.set_value(now);
        }
    };
    Effect::new(move || {
        glimpses.track();
        // A thread at work changes all the time: written now and then, not once it rests.
        if net.status.with(|status| *status == Connection::Live)
            && timer.with_value(Option::is_none)
        {
            timer.set_value(set_timeout_with_handle(write, KEEP_AFTER).ok());
        }
    });
    on_cleanup(move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    });
}

/// What listens to the connection of another machine: its list of threads and nothing else.
#[derive(Clone, Copy)]
struct Beside {
    net: Net,
    shell: Shell,
}

impl Listener for Beside {
    fn net(self) -> Net {
        self.net
    }

    fn greet(self, hello: Hello) {
        let access = hello.access;
        self.shell.hello(hello);
        self.net.greeted(access);
    }

    fn receive(self, frame: ServerFrame) {
        match frame {
            ServerFrame::Reply { id, outcome } => self.net.settle(id, outcome),
            ServerFrame::Shell { change } => self.shell.apply(change),
            ServerFrame::Hello(hello) => self.greet(*hello),
            // This page subscribed to nothing else there.
            _ => {}
        }
    }
}

/// Another machine of the account, connected while it is there and `awake` says that somebody
/// looks. Everything it needs belongs to the current owner.
fn beside(remote: Remote, scope: String, awake: RwSignal<bool>) -> Machine {
    // The connection starts below, and has its own wake-ups then.
    let (net, _) = Net::new(remote.link());
    let listener = Beside {
        net,
        shell: Shell::default(),
    };
    let shell = listener.shell;
    let kept: Option<Vec<Glimpse>> = storage::get_json_of(&scope, KEPT);
    let kept = RwSignal::new(kept.unwrap_or_default());
    let scope = StoredValue::new(scope);
    let glimpses = Memo::new(move |_| {
        if shell.server.with(Option::is_none) {
            return kept.get();
        }
        glimpses_of(shell, net.status.with(|status| *status == Connection::Live))
    });
    keep(net, scope, glimpses);
    Effect::new(move || {
        if net.status.with(is_refused) {
            scope.with_value(|scope| storage::remove_of(scope, KEPT));
            put(&kept, Vec::new());
            shell.server.set(None);
            shell.threads.set(Default::default());
            shell.projects.set(Vec::new());
        }
    });
    let wanted = Memo::new(move |_| awake.get() && remote.away().is_none());
    let running = StoredValue::new_local(None::<Running>);
    Effect::new(move || {
        if wanted.get() {
            let task = net::stay_connected(listener, net.listen());
            running.set_value(Some(Running::start(task)));
        } else if running.try_update_value(Option::take).flatten().is_some() {
            net.hang_up(Connection::Connecting);
        }
    });
    Machine {
        id: StoredValue::new(remote.id()),
        name: Signal::derive(move || remote.name()),
        standing: standing(net, move || remote.away()),
        glimpses,
        net,
        is_here: false,
    }
}

fn standing(
    net: Net,
    away: impl Fn() -> Option<Option<Millis>> + Send + Sync + 'static,
) -> Memo<Standing> {
    Memo::new(move |_| {
        let problem = net.problem.get();
        let status = net.status.read();
        Standing::of(&status, away(), problem.as_deref())
    })
}

/// True while somebody looks at the page, and for a while after.
fn awake() -> RwSignal<bool> {
    let awake = RwSignal::new(!document().hidden());
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let stop = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    let listener = window_event_listener(leptos::ev::visibilitychange, move |_| {
        stop();
        if document().hidden() {
            let rest = move || {
                awake.try_set(false);
            };
            timer.set_value(set_timeout_with_handle(rest, REST_AFTER).ok());
        } else {
            put(&awake, true);
        }
    });
    on_cleanup(move || {
        listener.remove();
        stop();
    });
    awake
}

/// Follows every machine of the list but the one on screen, for the life of the component.
pub fn begin(list: Follow, here: Option<Machine>) -> Fleet {
    let fleet = Fleet::new(here);
    let awake = awake();
    let owner = Owner::current();
    let owners = StoredValue::new(Vec::<(String, Owner)>::new());
    let current = here.map(|machine| machine.id());
    Effect::new(move || {
        let Some(named) = list.machines.get() else {
            return;
        };
        let scopes: Vec<String> = named
            .iter()
            .map(|named| remote::scope_of(&named.machine))
            .collect();
        storage::remove_elsewhere(KEPT, &scopes);
        let wanted: Vec<(String, String)> = named
            .into_iter()
            .map(|named| named.machine.id)
            .zip(scopes)
            .filter(|(id, _)| Some(id) != current.as_ref())
            .collect();
        let known = fleet.others.get_untracked();
        let machines: Vec<Machine> = wanted
            .iter()
            .filter_map(|(id, scope)| {
                let found = known.iter().find(|machine| machine.id() == *id);
                found.copied().or_else(|| {
                    // Its signals outlive this run of the effect.
                    let owner = owner.as_ref()?.child();
                    let machine = owner.with(|| {
                        untrack(|| beside(Remote::new(id.clone(), list), scope.clone(), awake))
                    });
                    owners.update_value(|owners| owners.push((id.clone(), owner)));
                    Some(machine)
                })
            })
            .collect();
        let ids = |machines: &[Machine]| machines.iter().map(Machine::id).collect::<Vec<_>>();
        if ids(&machines) != ids(&known) {
            fleet.others.set(machines);
        }
        let is_gone = |id: &String| !wanted.iter().any(|(wanted, _)| wanted == id);
        for gone in known.iter().filter(|machine| is_gone(&machine.id())) {
            gone.net.hang_up(Connection::Connecting);
        }
        if fleet.only.with_untracked(|only| {
            only.as_ref()
                .is_some_and(|only| is_gone(only) && Some(only) != current.as_ref())
        }) {
            fleet.only.set(None);
        }
        let mut left = Vec::new();
        owners.update_value(|owners| {
            left = owners.extract_if(.., |(id, _)| is_gone(id)).collect();
        });
        if !left.is_empty() {
            set_timeout(
                move || left.iter().for_each(|(_, owner)| owner.cleanup()),
                DROP_AFTER,
            );
        }
    });
    let wake = move || {
        for machine in fleet.others.try_get_untracked().unwrap_or_default() {
            if !machine.net.is_live() {
                machine.net.wake();
            }
        }
    };
    let network = window_event_listener(leptos::ev::online, move |_| wake());
    // A machine may have approved this browser from another tab meanwhile.
    let back = window_event_listener(leptos::ev::visibilitychange, move |_| {
        if !document().hidden() {
            wake();
        }
    });
    on_cleanup(move || {
        network.remove();
        back.remove();
    });
    fleet
}

/// The machine on screen as one of the list.
fn here(app: App, remote: Remote) -> Machine {
    let net = app.net;
    let glimpses = Memo::new(move |_| {
        glimpses_of(
            app.shell,
            net.status.with(|status| *status == Connection::Live),
        )
    });
    if let Some(scope) = remote.scope() {
        let scope = StoredValue::new(scope);
        keep(net, scope, glimpses);
        // The screen of this machine goes when it does not take this browser any more.
        on_cleanup(move || {
            if net.status.try_with_untracked(is_refused) == Some(true) {
                scope.try_with_value(|scope| storage::remove_of(scope, KEPT));
            }
        });
    }
    Machine {
        id: StoredValue::new(remote.id()),
        name: Signal::derive(move || remote.name()),
        standing: standing(net, move || remote.away()),
        glimpses,
        net,
        is_here: true,
    }
}

/// Follows the other machines of the account beside the one on screen.
pub fn follow(app: App) {
    #[cfg(any(debug_assertions, feature = "demo"))]
    if remote::get().is_none() {
        if let Some(fleet) = crate::demo::fleet(app) {
            install(fleet);
        }
        return;
    }
    if let Some(remote) = remote::get() {
        install(begin(remote.list(), Some(here(app, remote))));
    }
}

fn install(fleet: Fleet) {
    FLEET.set(Some(fleet));
    on_cleanup(|| FLEET.set(None));
}

/// Where a row leads. A thread of the machine on screen opens without loading another page.
fn address(app: App, machine: &str, is_here: bool, thread: &ThreadId) -> String {
    match is_here {
        true => app.router.href(Route::Thread(thread.clone())),
        false => remote::thread_path(machine, thread),
    }
}

/// Made-up machines, to look at the list without a Connect server.
#[cfg(any(debug_assertions, feature = "demo"))]
pub fn pretend(app: App, others: Vec<(&'static str, Standing, Vec<Glimpse>)>) -> Fleet {
    let pretended =
        |name: &'static str, standing: Standing, glimpses: Memo<Vec<Glimpse>>, net| Machine {
            id: StoredValue::new(name.to_lowercase()),
            name: Signal::stored(name.to_owned()),
            standing: Memo::new(move |_| standing.clone()),
            glimpses,
            net,
            is_here: false,
        };
    let own = Memo::new(move |_| glimpses_of(app.shell, true));
    let fleet = Fleet::new(Some(Machine {
        is_here: true,
        ..pretended("desk", Standing::Live, own, app.net)
    }));
    let others = others.into_iter().map(|(name, standing, glimpses)| {
        let (net, _) = Net::new(net::Direct);
        if standing == Standing::Live {
            // Nothing is found in messages that do not exist.
            net.start_demo(|_, reply| reply(Ok(serde_json::json!([]))));
        }
        pretended(name, standing, Memo::new(move |_| glimpses.clone()), net)
    });
    fleet.others.set(others.collect());
    fleet
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::{project, thread};

    fn with_beside(test: impl FnOnce(Beside)) {
        Owner::new().with(|| {
            let (net, _) = Net::new(net::Direct);
            test(Beside {
                net,
                shell: Shell::default(),
            });
        });
    }

    #[test]
    fn another_machine_fills_a_list_of_its_own() {
        with_beside(|beside| {
            let change = |change| beside.receive(ServerFrame::Shell { change });
            change(ShellChange::Project {
                project: project("p", 1),
            });
            let mut asks = thread("a", "p");
            asks.status = ThreadStatus::NeedsApproval;
            change(ShellChange::Thread { thread: asks });
            change(ShellChange::Thread {
                thread: thread("b", "elsewhere"),
            });
            let glimpses = untrack(|| glimpses_of(beside.shell, true));
            let shown: Vec<_> = glimpses
                .iter()
                .map(|g| (g.id.as_str(), g.project.as_str(), g.needs_user()))
                .collect();
            assert_eq!(shown, [("a", "Project p", true), ("b", "", false)]);
            let lost = untrack(|| glimpses_of(beside.shell, false));
            assert!(lost.iter().all(|glimpse| glimpse.label.is_none()));
            change(ShellChange::ThreadRemoved { id: "a".into() });
            assert_eq!(untrack(|| glimpses_of(beside.shell, true)).len(), 1);
        });
    }

    #[test]
    fn frames_that_nobody_asked_for_change_nothing() {
        with_beside(|beside| {
            beside.receive(ServerFrame::Lagged);
            beside.receive(ServerFrame::Unknown);
            beside.receive(ServerFrame::Reply {
                id: 7,
                outcome: Outcome::Ok(serde_json::Value::Null),
            });
            assert!(untrack(|| glimpses_of(beside.shell, true)).is_empty());
            assert!(!beside.net.is_live());
        });
    }

    #[test]
    fn a_browser_that_is_kept_out_keeps_nothing() {
        for refused in [Connection::Unpaired, Connection::Barred] {
            assert!(is_refused(&refused));
        }
        for other in [
            Connection::Live,
            Connection::Connecting,
            Connection::Retrying,
            Connection::Offline,
            Connection::Incompatible(Side::Server),
        ] {
            assert!(!is_refused(&other));
        }
    }
}

//! The machines of the account.

use super::api;
use super::use_connect;
use crate::app::use_app;
use crate::clock::{AgoLong, Timestamp};
use crate::settings::controls::Block;
use crate::ui::{Button, Choice, Glyph, Icon, Kind, Question, Size, Skeleton, copy};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::{Machine, Me, Millis};
use std::collections::HashMap;
use std::time::Duration;

/// How often the list is read again while the page is visible.
const REFRESH: Duration = Duration::from_secs(10);

/// A machine as it is called here: the second one with the same name is "desk (2)".
#[derive(Clone, Debug, PartialEq, Eq)]
struct Named {
    machine: Machine,
    title: String,
    /// Another one has the same name, so the row says when each was added.
    shared: bool,
}

/// Numbers the machines that call themselves the same, the oldest first.
fn named(mut machines: Vec<Machine>) -> Vec<Named> {
    machines.sort_by(|a, b| {
        let key = |m: &Machine| (m.name.to_lowercase(), m.added_at, m.id.clone());
        key(a).cmp(&key(b))
    });
    let mut count: HashMap<String, usize> = HashMap::new();
    for machine in &machines {
        *count.entry(machine.name.to_lowercase()).or_default() += 1;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    machines
        .into_iter()
        .map(|machine| {
            let name = machine.name.to_lowercase();
            let number = seen.entry(name.clone()).or_default();
            *number += 1;
            let title = match *number {
                1 => machine.name.clone(),
                number => format!("{} ({number})", machine.name),
            };
            Named {
                title,
                shared: count.get(&name).is_some_and(|count| *count > 1),
                machine,
            }
        })
        .collect()
}

#[component]
pub fn Machines(me: Signal<Option<Me>>) -> impl IntoView {
    let app = use_app();
    let connect = use_connect();
    let machines = RwSignal::new(None::<Vec<Named>>);
    let problem = RwSignal::new(None::<String>);
    // Only the newest request may fill the list: an older one may answer late.
    let latest = StoredValue::new(0u32);
    let load = move || {
        let Some(ticket) = latest.try_get_value().map(|last| last + 1) else {
            return;
        };
        latest.set_value(ticket);
        spawn_local(async move {
            let answer = api::machines().await;
            if latest.try_get_value() != Some(ticket) {
                return;
            }
            match answer {
                Ok(list) => {
                    let list = Some(named(list));
                    if machines.with_untracked(|now| *now != list) {
                        machines.set(list);
                    }
                    problem.set(None);
                }
                Err(failed) => problem.set(Some(connect.explain(failed))),
            }
        });
    };
    load();
    if let Ok(timer) = set_interval_with_handle(
        move || {
            if !document().hidden() {
                load();
            }
        },
        REFRESH,
    ) {
        on_cleanup(move || timer.clear());
    }
    let visible = window_event_listener(leptos::ev::visibilitychange, move |_| {
        if !document().hidden() {
            load();
        }
    });
    on_cleanup(move || visible.remove());

    let remove = move |id: String, title: String| {
        app.ui.ask(
            Question::new(
                format!("Remove {title}?"),
                "It cannot be reached through Connect any more, until you add it again from the machine. Its projects and threads stay on it, and your network still reaches it.",
            ),
            vec![Choice::danger("Remove machine", move || {
                let id = id.clone();
                spawn_local(async move {
                    match api::remove_machine(&id).await {
                        Ok(()) => app.ui.toasts.info("Machine removed"),
                        Err(problem) => app.ui.toasts.error(connect.explain(problem)),
                    }
                    load();
                });
            })],
        );
    };
    let is_empty = Memo::new(move |_| machines.with(|list| list.as_ref().map(Vec::is_empty)));
    view! {
        <Restored me/>
        {move || problem.get().map(|text| view! {
            <p class="connect-problem" role="alert">
                <span>{text}</span>
                <Button size=Size::Xs on:click=move |_| load()>"Try again"</Button>
            </p>
        })}
        {move || match is_empty.get() {
            None if problem.with(Option::is_some) => ().into_any(),
            None => view! { <Waiting/> }.into_any(),
            Some(true) => view! { <NoMachine/> }.into_any(),
            Some(false) => view! {
                <Block title="Machines">
                    <For
                        each=move || machines.get().unwrap_or_default()
                        key=|named| named.machine.id.clone()
                        children=move |named| view! { <MachineRow first=named machines remove/> }
                    />
                </Block>
                <Block title="Add a machine" description="Run this command on the machine to add.">
                    <div class="srow-plain"><LinkCommand/></div>
                </Block>
            }.into_any(),
        }}
    }
}

/// The place of the list until it is there.
#[component]
fn Waiting() -> impl IntoView {
    view! {
        <Block title="Machines">
            <div class="connect-machine" role="status" aria-label="Loading machines">
                <Skeleton width="1rem"/>
                <div class="connect-machine-text">
                    <Skeleton width="8rem"/>
                    <Skeleton width="12rem" height="0.75rem"/>
                </div>
            </div>
        </Block>
    }
}

/// One machine. It stays in place while the list is read again, so it keeps the focus.
#[component]
fn MachineRow(
    first: Named,
    machines: RwSignal<Option<Vec<Named>>>,
    remove: impl Fn(String, String) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let id = first.machine.id.clone();
    let named = Memo::new(move |last: Option<&Named>| {
        let id = &first.machine.id;
        let found = machines.with(|list| {
            let list = list.as_ref()?;
            list.iter().find(|named| named.machine.id == *id).cloned()
        });
        found
            .or_else(|| last.cloned())
            .unwrap_or_else(|| first.clone())
    });
    let title = Memo::new(move |_| named.with(|named| named.title.clone()));
    let state = move || {
        let Named {
            machine, shared, ..
        } = named.get();
        view! {
            <Presence online=machine.online last_seen_at=machine.last_seen_at/>
            {format!(" · Version {}", machine.version)}
            {shared.then(|| view! { " · Added " <AgoLong at=machine.added_at/> })}
        }
    };
    view! {
        <div class="connect-machine" role="group" aria-label=title>
            <Glyph icon=Icon::Laptop/>
            <div class="connect-machine-text">
                <p class="device-name" dir="auto">{title}</p>
                <p class="note">{state}</p>
            </div>
            <Button
                kind=Kind::DestructiveOutline size=Size::Xs
                attr:aria-label=move || format!("Remove {}", title.get())
                on:click=move |_| remove(id.clone(), title.get_untracked())
            >
                "Remove"
            </Button>
        </div>
    }
}

#[component]
fn Presence(online: bool, last_seen_at: Option<Millis>) -> impl IntoView {
    match last_seen_at {
        _ if online => view! { <span class="connected">"Online"</span> }.into_any(),
        Some(at) => view! { "Offline, last seen " <Timestamp at/> }.into_any(),
        None => "Offline, not seen yet".into_any(),
    }
}

/// Before the first machine.
#[component]
fn NoMachine() -> impl IntoView {
    view! {
        <section class="connect-empty">
            <h1>"No machine yet"</h1>
            <p class="muted">"Your agents run on your own computers. Add one to reach it from here."</p>
            <p>"Run on your computer:"</p>
            <LinkCommand/>
            <p class="note" role="status">"Waiting for your computer. It shows up here by itself."</p>
        </section>
    }
}

/// The command that adds a machine to this server.
#[component]
fn LinkCommand() -> impl IntoView {
    let app = use_app();
    let origin = location().origin().unwrap_or_default();
    let command = format!("rustycrew connect link {origin}");
    let to_copy = command.clone();
    view! {
        <div class="connect-command">
            <pre class="command" tabindex="0">{command}</pre>
            <Button icon=Icon::Copy on:click=move |_| copy(app, to_copy.clone(), "Command")>"Copy"</Button>
        </div>
    }
}

/// Tells the owner once that a backup was put back.
#[component]
fn Restored(me: Signal<Option<Me>>) -> impl IntoView {
    let app = use_app();
    let connect = use_connect();
    let busy = RwSignal::new(false);
    let restored_at = Memo::new(move |_| me.get().and_then(|me| me.restored_at));
    let done = move |_| {
        busy.set(true);
        spawn_local(async move {
            match api::forget_restore().await {
                Ok(()) => connect.load(),
                Err(problem) => app.ui.toasts.error(connect.explain(problem)),
            }
            let _ = busy.try_set(false);
        });
    };
    move || {
        restored_at.get().map(|at| {
            view! {
                <section class="connect-notice" aria-label="A backup was put back">
                    <Glyph icon=Icon::History/>
                    <div>
                        <p class="device-name">"A backup was put back "<AgoLong at/></p>
                        <p class="note">
                            "Members and machines removed after that backup are back too. Check the list, and remove those that should not be here."
                        </p>
                    </div>
                    <Button size=Size::Xs busy on:click=done>"I have checked"</Button>
                </section>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(id: &str, name: &str, added_at: Millis) -> Machine {
        Machine {
            id: id.into(),
            name: name.into(),
            version: "0.1.0".into(),
            online: false,
            added_at,
            last_seen_at: None,
        }
    }

    #[test]
    fn machines_with_one_name_are_numbered_by_age() {
        let list = named(vec![
            machine("c", "desk", 30),
            machine("b", "Desk", 20),
            machine("a", "attic", 40),
            machine("d", "desk", 10),
        ]);
        let shown: Vec<_> = list
            .iter()
            .map(|named| {
                (
                    named.machine.id.as_str(),
                    named.title.as_str(),
                    named.shared,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("a", "attic", false),
                ("d", "desk", true),
                ("b", "Desk (2)", true),
                ("c", "desk (3)", true),
            ]
        );
        assert!(named(Vec::new()).is_empty());
    }
}

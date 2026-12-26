//! The machines of the account.

use super::list::{Follow, Named};
use super::page::{Page, PageLink};
use super::{api, use_connect};
use crate::app::use_app;
use crate::clock::{AgoLong, Timestamp};
use crate::settings::controls::Block;
use crate::ui::{
    Button, Choice, Glyph, Icon, Kind, Question, Size, Skeleton, button_classes, copy,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::{Me, Millis};

#[component]
pub fn Machines(me: Signal<Option<Me>>) -> impl IntoView {
    let app = use_app();
    let connect = use_connect();
    let follow = Follow::begin(Callback::new(move |()| connect.load()));
    let Follow {
        machines, problem, ..
    } = follow;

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
                <Button size=Size::Xs on:click=move |_| follow.ask()>"Try again"</Button>
            </p>
        })}
        {move || match is_empty.get() {
            None if problem.with(Option::is_some) => ().into_any(),
            None => view! { <Waiting/> }.into_any(),
            Some(true) => view! { <NoMachine/> }.into_any(),
            Some(false) => view! {
                <h1 class="cut-lg">"Machines"</h1>
                <Block>
                    <For
                        each=move || machines.get().unwrap_or_default()
                        key=|named| named.machine.id.clone()
                        children=move |named| view! { <MachineRow first=named machines remove/> }
                    />
                </Block>
                <Block title="Add a machine" description="Run this command on the machine to add.">
                    <div class="srow-plain connect-form">
                        <LinkCommand/>
                        <TypeCode/>
                    </div>
                </Block>
            }.into_any(),
        }}
    }
}

/// The place of the list until it is there.
#[component]
fn Waiting() -> impl IntoView {
    view! {
        <h1 class="cut-lg">"Machines"</h1>
        <Block>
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
            <div class="connect-machine-actions">
            <a
                class=button_classes(Kind::Outline, Size::Xs) href=crate::remote::path_of(&id)
                aria-label=move || format!("Open {}", title.get())
            >
                "Open"
            </a>
            <Button
                kind=Kind::DestructiveOutline size=Size::Xs
                attr:aria-label=move || format!("Remove {}", title.get())
                on:click=move |_| remove(id.clone(), title.get_untracked())
            >
                "Remove"
            </Button>
            </div>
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
            <h1 class="cut-lg">"No machine yet"</h1>
            <p class="muted">"Your agents run on your own computers. Add one to reach it from here."</p>
            <p>"Run on your computer:"</p>
            <LinkCommand/>
            <TypeCode/>
            <p class="note" role="status">"Waiting for your computer. It shows up here by itself."</p>
        </section>
    }
}

/// For someone who has the code of the command and not its link.
#[component]
fn TypeCode() -> impl IntoView {
    view! {
        <p class="note">
            "Then open the link that it prints, or "
            <PageLink to=Page::Add class="connect-link">"type its code"</PageLink>"."
        </p>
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

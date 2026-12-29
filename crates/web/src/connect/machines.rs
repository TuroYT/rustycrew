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
use rustycrew_i18n::t;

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
                t!(format!("Remove {title}?"), format!("Retirer {title} ?")),
                t!("It cannot be reached through Connect any more, until you add it again from the machine. Its projects and threads stay on it, and your network still reaches it.", "Elle ne sera plus accessible par Connect tant que vous ne l’ajoutez pas à nouveau depuis la machine. Ses projets et ses fils y restent, et votre réseau y accède toujours."),
            ),
            vec![Choice::danger(t!("Remove machine", "Retirer la machine"), move || {
                let id = id.clone();
                spawn_local(async move {
                    match api::remove_machine(&id).await {
                        Ok(()) => app.ui.toasts.info(t!("Machine removed", "Machine retirée")),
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
                <Button size=Size::Xs on:click=move |_| follow.ask()>{t!("Try again", "Réessayer")}</Button>
            </p>
        })}
        {move || match is_empty.get() {
            None if problem.with(Option::is_some) => ().into_any(),
            None => view! { <Waiting/> }.into_any(),
            Some(true) => view! { <NoMachine/> }.into_any(),
            Some(false) => view! {
                <h1 class="cut-lg">{t!("Machines", "Machines")}</h1>
                <Block>
                    <For
                        each=move || machines.get().unwrap_or_default()
                        key=|named| named.machine.id.clone()
                        children=move |named| view! { <MachineRow first=named machines remove/> }
                    />
                </Block>
                <Block title={t!("Add a machine", "Ajouter une machine")} description={t!("Run this command on the machine to add.", "Lancez cette commande sur la machine à ajouter.")}>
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
        <h1 class="cut-lg">{t!("Machines", "Machines")}</h1>
        <Block>
            <div class="connect-machine" role="status" aria-label={t!("Loading machines", "Chargement des machines")}>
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
            {t!(
                format!(" · Version {}", machine.version),
                format!(" · Version {}", machine.version)
            )}
            {shared.then(|| view! { {t!(" · Added ", " · Ajoutée ")} <AgoLong at=machine.added_at/> })}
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
                aria-label=move || t!(
                    format!("Open {}", title.get()),
                    format!("Ouvrir {}", title.get())
                )
            >
                {t!("Open", "Ouvrir")}
            </a>
            <Button
                kind=Kind::DestructiveOutline size=Size::Xs
                attr:aria-label=move || t!(
                    format!("Remove {}", title.get()),
                    format!("Retirer {}", title.get())
                )
                on:click=move |_| remove(id.clone(), title.get_untracked())
            >
                {t!("Remove", "Retirer")}
            </Button>
            </div>
        </div>
    }
}

#[component]
fn Presence(online: bool, last_seen_at: Option<Millis>) -> impl IntoView {
    match last_seen_at {
        _ if online => view! { <span class="connected">{t!("Online", "En ligne")}</span> }.into_any(),
        Some(at) => view! { {t!("Offline, last seen ", "Hors ligne, dernière connexion : ")} <Timestamp at/> }.into_any(),
        None => t!("Offline, not seen yet", "Hors ligne, jamais connectée").into_any(),
    }
}

/// Before the first machine.
#[component]
fn NoMachine() -> impl IntoView {
    view! {
        <section class="connect-empty">
            <h1 class="cut-lg">{t!("No machine yet", "Aucune machine")}</h1>
            <p class="muted">{t!("Your agents run on your own computers. Add one to reach it from here.", "Vos agents tournent sur vos propres ordinateurs. Ajoutez-en un pour y accéder d’ici.")}</p>
            <p>{t!("Run on your computer:", "Lancez sur votre ordinateur :")}</p>
            <LinkCommand/>
            <TypeCode/>
            <p class="note" role="status">{t!("Waiting for your computer. It shows up here by itself.", "En attente de votre ordinateur. Il apparaîtra ici tout seul.")}</p>
        </section>
    }
}

/// For someone who has the code of the command and not its link.
#[component]
fn TypeCode() -> impl IntoView {
    view! {
        <p class="note">
            {t!("Then open the link that it prints, or ", "Ouvrez ensuite le lien affiché, ou ")}
            <PageLink to=Page::Add class="connect-link">{t!("type its code", "saisissez son code")}</PageLink>"."
        </p>
    }
}

/// The command that adds a machine to this server.
#[component]
fn LinkCommand() -> impl IntoView {
    let app = use_app();
    let origin = location().origin().unwrap_or_default();
    // not translated
    let command = format!("rustycrew connect link {origin}");
    let to_copy = command.clone();
    view! {
        <div class="connect-command">
            <pre class="command" tabindex="0">{command}</pre>
            <Button icon=Icon::Copy on:click=move |_| copy(app, to_copy.clone(), t!("Command", "Commande"))>{t!("Copy", "Copier")}</Button>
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
                <section class="connect-notice" aria-label={t!("A backup was put back", "Une sauvegarde a été restaurée")}>
                    <Glyph icon=Icon::History/>
                    <div>
                        <p class="device-name">{t!("A backup was put back ", "Une sauvegarde a été restaurée ")}<AgoLong at/></p>
                        <p class="note">
                            {t!("Members and machines removed after that backup are back too. Check the list, and remove those that should not be here.", "Les membres et les machines retirés après cette sauvegarde sont revenus aussi. Vérifiez la liste et retirez ce qui ne doit plus y être.")}
                        </p>
                    </div>
                    <Button size=Size::Xs busy on:click=done>{t!("I have checked", "J’ai vérifié")}</Button>
                </section>
            }
        })
    }
}

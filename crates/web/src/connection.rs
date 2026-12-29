//! What the user sees while the server cannot be reached.

use crate::app::use_app;
use crate::clock::Timestamp;
use crate::net::Connection;
use crate::remote::AllMachines;
use crate::ui::{Button, Glyph, Icon, Kind, Size, Spinner};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{Millis, PRODUCT, Side};
use std::time::Duration;

/// What is wrong, and what is done about it.
type Trouble = (String, Option<String>);

fn mismatch(old: Side) -> String {
    match old {
        Side::Client => t!(
            format!("This page and {PRODUCT} do not match"),
            format!("Cette page et {PRODUCT} ne sont pas compatibles")
        ),
        Side::Server => t!(
            format!("{PRODUCT} is too old on this server"),
            format!("{PRODUCT} est trop ancien sur ce serveur")
        ),
    }
}

/// `None` when all is well.
fn describe(connection: &Connection, now: Millis) -> Option<Trouble> {
    let reconnecting = |next: String| {
        Some((
            t!("Reconnecting to the server", "Reconnexion au serveur").to_owned(),
            Some(next),
        ))
    };
    match connection {
        Connection::Live | Connection::Unpaired => None,
        Connection::Connecting => Some((
            t!("Connecting to the server", "Connexion au serveur").into(),
            None,
        )),
        Connection::Retrying => reconnecting(t!("Trying again", "Nouvel essai").into()),
        Connection::Waiting { retry_at } => match (retry_at - now).max(0) / 1000 {
            0 => reconnecting(t!("Trying again", "Nouvel essai").into()),
            seconds => reconnecting(t!(
                format!("Trying again in {seconds} s"),
                format!("Nouvel essai dans {seconds} s")
            )),
        },
        Connection::Offline => Some((
            t!("This device is offline", "Cet appareil est hors ligne").into(),
            Some(
                t!(
                    "The conversation goes on once the network is back.",
                    "La conversation reprendra au retour du réseau."
                )
                .into(),
            ),
        )),
        Connection::Incompatible(old) => Some((mismatch(*old), None)),
        Connection::Barred => Some((
            t!(
                "No browsers through Connect",
                "Aucun navigateur via Connect"
            )
            .into(),
            None,
        )),
    }
}

/// The name of the machine, where the page can show several.
fn machine() -> Option<Signal<String>> {
    match (crate::phone::get(), crate::remote::get()) {
        (Some(phone), _) => Some(Signal::derive(move || phone.machine())),
        (None, Some(remote)) => Some(Signal::derive(move || remote.name())),
        (None, None) => None,
    }
}

/// Whether the Connect server says that the machine is not there. Waiting for it then has no
/// end that could be counted down to.
fn is_away() -> bool {
    crate::remote::get().is_some_and(|remote| remote.away().is_some())
}

/// The state of the connection in words, counting down to the next attempt.
fn trouble() -> Memo<Option<Trouble>> {
    let status = use_app().net.status;
    let now = RwSignal::new(crate::clock::now());
    Effect::new(move || {
        if !matches!(status.get(), Connection::Waiting { .. }) {
            return;
        }
        let tick = move || now.set(crate::clock::now());
        tick();
        if let Ok(timer) = set_interval_with_handle(tick, Duration::from_millis(500)) {
            on_cleanup(move || timer.clear());
        }
    });
    let machine = machine();
    Memo::new(move |_| {
        let waits = status
            .with(|status| matches!(status, Connection::Waiting { .. } | Connection::Retrying));
        match machine {
            Some(name) if waits && is_away() => Some((
                t!(
                    format!("{} is offline", name.get()),
                    format!("{} est hors ligne", name.get())
                ),
                Some(
                    t!(
                        "The conversation goes on once it is back.",
                        "La conversation reprendra à son retour."
                    )
                    .into(),
                ),
            )),
            _ => status.with(|status| describe(status, now.get())),
        }
    })
}

/// Over the conversation while the connection is down. It floats, so that nothing moves, and
/// what is on screen stays readable.
#[component]
pub fn Banner() -> impl IntoView {
    let app = use_app();
    let trouble = trouble();
    // Short cuts, such as a server restart, are not worth a word.
    let shown = RwSignal::new(false);
    Effect::new(move || {
        let down = app.net.status.with(|status| *status != Connection::Live);
        if !down {
            shown.set(false);
        } else if !shown.get_untracked()
            && let Ok(timer) =
                set_timeout_with_handle(move || shown.set(true), Duration::from_millis(800))
        {
            on_cleanup(move || timer.clear());
        }
    });
    let title = move || trouble.get().map(|(title, _)| title);
    let next = move || trouble.get().and_then(|(_, next)| next);
    view! {
        <Show when=move || shown.get()>
            <div class="banner">
                <Glyph icon=Icon::Unplug/>
                // Only the title is read out: the count changes every second.
                <strong role="status">{title}</strong>
                <span class="muted tabular truncate">{next}</span>
                <Button kind=Kind::Ghost size=Size::Xs on:click=move |_| app.net.wake()>{t!("Retry now", "Réessayer")}</Button>
            </div>
        </Show>
    }
}

/// A page of its own, for what comes before the app.
#[component]
pub fn Standalone(#[prop(into)] title: Signal<String>, children: Children) -> impl IntoView {
    view! {
        <main class="standalone">
            <section class="standalone-card">
                <div class="standalone-brand">
                    <img src=crate::router::file("icon.svg") alt="" width="20" height="20"/>
                    <span class="cut">{PRODUCT}</span>
                </div>
                <h1 class="cut-lg">{title}</h1>
                {children()}
            </section>
        </main>
    }
}

/// Words that show only when the wait is long enough to read them.
#[component]
pub fn Late(children: ChildrenFn) -> impl IntoView {
    let late = RwSignal::new(false);
    if let Ok(timer) = set_timeout_with_handle(move || late.set(true), Duration::from_millis(400)) {
        on_cleanup(move || timer.clear());
    }
    view! {
        <Show when=move || late.get()>
            <main class="standalone" role="status">
                <span class="standalone-wait"><Spinner/>{children()}</span>
            </main>
        </Show>
    }
}

/// Where there are other machines, the way out of one that cannot be used.
#[component]
pub fn MachinesButton() -> impl IntoView {
    if let Some(phone) = crate::phone::get() {
        view! {
            <Button kind=Kind::Outline size=Size::Sm on:click=move |_| phone.show_machines()>{t!("Machines", "Machines")}</Button>
        }
        .into_any()
    } else if crate::remote::get().is_some() {
        view! { <AllMachines/> }.into_any()
    } else {
        ().into_any()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Connecting,
    Down,
    Mismatch(Side),
    Barred,
}

/// The whole page, before the first connection or when page and server cannot talk.
#[component]
pub fn Splash() -> impl IntoView {
    let app = use_app();
    let trouble = trouble();
    let state = Memo::new(move |_| match app.net.status.get() {
        Connection::Incompatible(old) => Page::Mismatch(old),
        Connection::Barred => Page::Barred,
        Connection::Connecting => Page::Connecting,
        _ => Page::Down,
    });
    let next = move || trouble.get().and_then(|(_, next)| next);
    let machine = machine();
    let on_phone = crate::phone::get().is_some();

    move || {
        match state.get() {
        Page::Connecting => view! { <Late>{t!("Connecting to the server", "Connexion au serveur")}</Late> }.into_any(),
        Page::Barred => view! { <Barred name=machine.unwrap_or_else(|| Signal::stored(PRODUCT.to_owned()))/> }.into_any(),
        Page::Down if let Some(name) = machine => view! {
            <Standalone title=Signal::derive(move || {
                if is_away() {
                    t!(
                        format!("{} is offline", name.get()),
                        format!("{} est hors ligne", name.get())
                    )
                } else {
                    t!(
                        format!("{} is not connected", name.get()),
                        format!("{} n’est pas connecté", name.get())
                    )
                }
            })>
                {move || match crate::remote::get().and_then(|remote| remote.away()) {
                    Some(last_seen) => view! { <Away last_seen/> }.into_any(),
                    None => view! {
                        <p class="muted" role="status">{move || app.net.problem.get()}</p>
                    }.into_any(),
                }}
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm on:click=move |_| app.net.wake()>{t!("Retry now", "Réessayer")}</Button>
                    <MachinesButton/>
                    <span class="muted tabular">{move || (!is_away()).then(next)}</span>
                </div>
            </Standalone>
        }
        .into_any(),
        Page::Mismatch(Side::Client) if on_phone => view! {
            <Standalone title={t!("This app is too old", "Cette application est trop ancienne")}>
                <p class="muted">
                    {PRODUCT}{t!(" on ", " sur ")}{machine}{t!(" is newer than this app. Update the app, then open it again.", " est plus récent que cette application. Mettez-la à jour, puis rouvrez-la.")}
                </p>
                <div class="standalone-actions"><MachinesButton/></div>
            </Standalone>
        }
        .into_any(),
        Page::Down => view! {
            <Standalone title=t!(
                format!("{PRODUCT} does not answer"),
                format!("{PRODUCT} ne répond pas")
            )>
                <p class="muted">{t!("Start it on the computer that runs your agents. This page goes on by itself.", "Lancez-le sur l’ordinateur qui exécute vos agents. Cette page reprendra toute seule.")}</p>
                // not translated
                <pre class="command">"rustycrew"</pre>
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm on:click=move |_| app.net.wake()>{t!("Retry now", "Réessayer")}</Button>
                    <span class="muted tabular">{next}</span>
                </div>
            </Standalone>
        }
        .into_any(),
        Page::Mismatch(old @ Side::Server) => view! {
            <Standalone title=mismatch(old)>
                <p class="muted">{t!("This page is newer than the server. Update ", "Cette page est plus récente que le serveur. Mettez à jour ")}{PRODUCT}{t!(" on the server's machine, then try again.", " sur la machine du serveur, puis réessayez.")}</p>
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm on:click=move |_| app.net.wake()>{t!("Try again", "Réessayer")}</Button>
                    <MachinesButton/>
                </div>
            </Standalone>
        }
        .into_any(),
        Page::Mismatch(old @ Side::Client) => view! {
            <Standalone title=mismatch(old)>
                <p class="muted">{match machine {
                    Some(name) => view! {
                        {PRODUCT}{t!(" on ", " sur ")}{name}{t!(" is newer than this page. Reload the page. If that changes nothing, the Connect server has to be updated.", " est plus récent que cette page. Rechargez la page. Si rien ne change, le serveur Connect doit être mis à jour.")}
                    }.into_any(),
                    None => t!(
                        "The server was updated. Reload the page to get the version that matches.",
                        "Le serveur a été mis à jour. Rechargez la page pour avoir la version correspondante."
                    )
                    .into_any(),
                }}</p>
                <div class="standalone-actions">
                    <Button
                        kind=Kind::Primary size=Size::Sm
                        on:click=|_| {
                            let _ = location().reload();
                        }
                    >{t!("Reload the page", "Recharger la page")}</Button>
                    <MachinesButton/>
                </div>
            </Standalone>
        }
        .into_any(),
    }
    }
}

/// The machine is off, or has no network.
#[component]
fn Away(last_seen: Option<Millis>) -> impl IntoView {
    view! {
        <p class="muted" role="status">
            {match last_seen {
                Some(at) => view! { {t!("Last seen ", "Dernière connexion : ")}<Timestamp at/>". " }.into_any(),
                None => ().into_any(),
            }}
            {t!("Check that the computer is on and that ", "Vérifiez que l’ordinateur est allumé et que ")}{PRODUCT}{t!(" runs on it. This page goes on by itself.", " y tourne. Cette page reprendra toute seule.")}
        </p>
    }
}

/// The machine knows this browser and keeps it out.
#[component]
fn Barred(name: Signal<String>) -> impl IntoView {
    let app = use_app();
    view! {
        <Standalone title=Signal::derive(move || t!(
            format!("{} is closed to browsers through Connect", name.get()),
            format!("{} refuse les navigateurs via Connect", name.get())
        ))>
            <p class="muted">
                {t!("Its settings say so. The Android app and your own network still reach it. To let browsers in, run this on it:", "Ses réglages le demandent. L’application Android et votre réseau y accèdent toujours. Pour laisser entrer les navigateurs, lancez ceci dessus :")}
            </p>
            // not translated
            <pre class="command">"rustycrew connect browsers full"</pre>
            <div class="standalone-actions">
                <Button kind=Kind::Primary size=Size::Sm on:click=move |_| app.net.wake()>{t!("Try again", "Réessayer")}</Button>
                <MachinesButton/>
            </div>
        </Standalone>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_countdown_never_goes_below_zero() {
        let waiting = Connection::Waiting { retry_at: 5_000 };
        let at = |now| describe(&waiting, now).unwrap().1.unwrap();
        assert_eq!(at(1_500), "Trying again in 3 s");
        assert_eq!(at(4_000), "Trying again in 1 s");
        assert_eq!(at(4_001), "Trying again");
        assert_eq!(at(60_000), "Trying again");
        assert_eq!(describe(&Connection::Live, 0), None);
    }

    #[test]
    fn a_mismatch_says_which_side_is_too_old() {
        let title = |old| describe(&Connection::Incompatible(old), 0).unwrap().0;
        assert_eq!(title(Side::Client), "This page and RustyCrew do not match");
        assert_eq!(title(Side::Server), "RustyCrew is too old on this server");
    }
}

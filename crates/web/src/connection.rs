//! What the user sees while the server cannot be reached.

use crate::app::use_app;
use crate::net::Connection;
use crate::phone::Phone;
use crate::ui::{Button, Glyph, Icon, Kind, Size, Spinner};
use leptos::prelude::*;
use rustycrew_proto::{Millis, PRODUCT, Side};
use std::time::Duration;

/// What is wrong, and what is done about it.
type Trouble = (String, Option<String>);

fn mismatch(old: Side) -> String {
    match old {
        Side::Client => format!("This page and {PRODUCT} do not match"),
        Side::Server => format!("{PRODUCT} is too old on this server"),
    }
}

/// `None` when all is well.
fn describe(connection: &Connection, now: Millis) -> Option<Trouble> {
    let reconnecting = |next: String| Some(("The server is reconnecting".to_owned(), Some(next)));
    match connection {
        Connection::Live | Connection::Unpaired => None,
        Connection::Connecting => Some(("Connecting to the server".into(), None)),
        Connection::Retrying => reconnecting("Trying again".into()),
        Connection::Waiting { retry_at } => match (retry_at - now).max(0) / 1000 {
            0 => reconnecting("Trying again".into()),
            seconds => reconnecting(format!("Trying again in {seconds} s")),
        },
        Connection::Offline => Some((
            "This device is offline".into(),
            Some("The conversation goes on once the network is back.".into()),
        )),
        Connection::Incompatible(old) => Some((mismatch(*old), None)),
    }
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
    Memo::new(move |_| status.with(|status| describe(status, now.get())))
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
                <Button kind=Kind::Ghost size=Size::Xs on:click=move |_| app.net.wake()>"Retry now"</Button>
            </div>
        </Show>
    }
}

/// A page of its own, for what comes before the app.
#[component]
pub fn Standalone(#[prop(into)] title: Signal<String>, children: Children) -> impl IntoView {
    view! {
        <main class="standalone">
            <section class="standalone-card dialog-glass">
                <div class="standalone-brand">
                    <img src="/icon.svg" alt="" width="20" height="20"/>
                    <span>{PRODUCT}</span>
                </div>
                <h1>{title}</h1>
                {children()}
            </section>
        </main>
    }
}

/// In the app, the way out of a machine that cannot be used.
#[component]
pub fn MachinesButton(phone: Phone) -> impl IntoView {
    view! {
        <Button kind=Kind::Outline size=Size::Sm on:click=move |_| phone.show_machines()>"Machines"</Button>
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Connecting,
    Down,
    Mismatch(Side),
}

/// The whole page, before the first connection or when page and server cannot talk.
#[component]
pub fn Splash() -> impl IntoView {
    let app = use_app();
    let trouble = trouble();
    // An answer usually comes before anyone could read a page about it.
    let late = RwSignal::new(false);
    if let Ok(timer) = set_timeout_with_handle(move || late.set(true), Duration::from_millis(400)) {
        on_cleanup(move || timer.clear());
    }
    let state = Memo::new(move |_| match app.net.status.get() {
        Connection::Incompatible(old) => Page::Mismatch(old),
        Connection::Connecting => Page::Connecting,
        _ => Page::Down,
    });
    let next = move || trouble.get().and_then(|(_, next)| next);
    let phone = crate::phone::get();

    move || {
        match state.get() {
        Page::Connecting if !late.get() => ().into_any(),
        Page::Connecting => view! {
            <main class="standalone" role="status">
                <span class="standalone-wait"><Spinner/>"Connecting to the server"</span>
            </main>
        }
        .into_any(),
        Page::Down if let Some(phone) = phone => view! {
            <Standalone title=Signal::derive(move || format!("{} is not connected", phone.machine()))>
                <p class="muted" role="status">{move || app.net.problem.get()}</p>
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm on:click=move |_| app.net.wake()>"Retry now"</Button>
                    <MachinesButton phone/>
                    <span class="muted tabular">{next}</span>
                </div>
            </Standalone>
        }
        .into_any(),
        Page::Mismatch(Side::Client) if let Some(phone) = phone => view! {
            <Standalone title="This app is too old">
                <p class="muted">
                    {PRODUCT}" on "{move || phone.machine()}" is newer than this app. Update the app, then open it again."
                </p>
                <div class="standalone-actions"><MachinesButton phone/></div>
            </Standalone>
        }
        .into_any(),
        Page::Down => view! {
            <Standalone title=format!("{PRODUCT} does not answer")>
                <p class="muted">"Start it on the computer that runs your agents. This page goes on by itself."</p>
                <pre class="command">"rustycrew"</pre>
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm on:click=move |_| app.net.wake()>"Retry now"</Button>
                    <span class="muted tabular">{next}</span>
                </div>
            </Standalone>
        }
        .into_any(),
        Page::Mismatch(old @ Side::Server) => view! {
            <Standalone title=mismatch(old)>
                <p class="muted">"This page is newer than the server. Update "{PRODUCT}" on the server's machine, then try again."</p>
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm on:click=move |_| app.net.wake()>"Try again"</Button>
                    {phone.map(|phone| view! { <MachinesButton phone/> })}
                </div>
            </Standalone>
        }
        .into_any(),
        Page::Mismatch(old @ Side::Client) => view! {
            <Standalone title=mismatch(old)>
                <p class="muted">"The server was updated. Reload the page to get the version that matches."</p>
                <div class="standalone-actions">
                    <Button
                        kind=Kind::Primary size=Size::Sm
                        on:click=|_| {
                            let _ = location().reload();
                        }
                    >"Reload the page"</Button>
                </div>
            </Standalone>
        }
        .into_any(),
    }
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

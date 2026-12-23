//! What the user sees while the server cannot be reached.

use crate::app::use_app;
use crate::net::Connection;
use crate::ui::{Button, Glyph, Icon, Kind};
use leptos::prelude::*;
use rustycrew_proto::{Millis, PRODUCT};
use std::time::Duration;

/// `None` when all is well.
fn describe(connection: &Connection, now: Millis) -> Option<String> {
    Some(match connection {
        Connection::Live | Connection::Unpaired => return None,
        Connection::Connecting => "Connecting to the server".into(),
        Connection::Retrying => "Connecting again".into(),
        Connection::Waiting { retry_at } => match (retry_at - now).max(0) / 1000 {
            0 => "Connection lost. Trying again".into(),
            seconds => format!("Connection lost. Trying again in {seconds} s"),
        },
        Connection::Offline => "This device has no network".into(),
        Connection::Incompatible { .. } => format!("This page and {PRODUCT} do not match"),
    })
}

/// The state of the connection in words, counting down to the next attempt.
fn status_line() -> Memo<Option<String>> {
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

/// Over the conversation while the connection is down. What is on screen stays readable.
#[component]
pub fn Banner() -> impl IntoView {
    let app = use_app();
    let line = status_line();
    // Short cuts, such as a server restart, are not worth a jump of the page.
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
    view! {
        <Show when=move || shown.get()>
            <div class="banner" role="status">
                <Glyph icon=Icon::Unplug/>
                <span>{line}</span>
                <Button kind=Kind::Quiet on:click=move |_| app.net.wake()>"Try now"</Button>
            </div>
        </Show>
    }
}

/// The whole page, before the first connection or when page and server cannot talk.
#[component]
pub fn Splash() -> impl IntoView {
    let app = use_app();
    let line = status_line();
    let state = Memo::new(move |_| match app.net.status.get() {
        Connection::Incompatible { .. } => 2,
        Connection::Connecting => 0,
        _ => 1,
    });
    view! {
        <main class="splash">
            <h1>{move || line.get().unwrap_or_else(|| "Connecting to the server".into())}</h1>
            {move || match state.get() {
                0 => ().into_any(),
                1 => view! {
                    <p>
                        {format!("{PRODUCT} does not answer at this address. Start it on the computer that runs your agents:")}
                    </p>
                    <pre class="command">"rustycrew"</pre>
                    <Button kind=Kind::Primary on:click=move |_| app.net.wake()>"Try now"</Button>
                }.into_any(),
                _ => view! {
                    <p>"One of them was updated. Reload the page to get the version that matches."</p>
                    <Button kind=Kind::Primary on:click=|_| {
                        let _ = location().reload();
                    }>"Reload the page"</Button>
                }.into_any(),
            }}
        </main>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_countdown_never_goes_below_zero() {
        let waiting = Connection::Waiting { retry_at: 5_000 };
        let at = |now| describe(&waiting, now).unwrap();
        assert_eq!(at(1_500), "Connection lost. Trying again in 3 s");
        assert_eq!(at(4_500), "Connection lost. Trying again");
        assert_eq!(at(60_000), "Connection lost. Trying again");
        assert_eq!(describe(&Connection::Live, 0), None);
    }
}

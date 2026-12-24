//! The screen of a browser that has no session yet.

use crate::app::use_app;
use crate::connection::Standalone;
use crate::router::take_pairing_code;
use crate::ui::{Button, Kind, Size, TextField};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::PRODUCT;

/// Pairs with the code of a `#pair=…` link, or with one typed by hand.
#[component]
pub fn Pairing() -> impl IntoView {
    let app = use_app();
    let code = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let typed = code.get_untracked();
        if typed.trim().is_empty() {
            error.set(Some("Type the pairing code first.".into()));
            return;
        }
        error.set(None);
        busy.set(true);
        spawn_local(async move {
            let paired = app.net.pair(&typed).await;
            // On success this screen is replaced, and its signals with it.
            let _ = busy.try_set(false);
            if let Err(failed) = paired {
                let _ = error.try_set(Some(failed.message));
            }
        });
    };
    if let Some(linked) = take_pairing_code() {
        code.set(linked);
        submit();
    }

    view! {
        <Standalone title=format!("Pair this browser with {PRODUCT}")>
            <p class="muted">
                "Pairing gives this browser full control of your agents, and through them of the computer they run on."
            </p>
            <form class="standalone-form" on:submit=move |event| {
                event.prevent_default();
                submit();
            }>
                <TextField label="Pairing code" value=code error mono=true autofocus=true disabled=busy
                    hint="It works once and expires after 15 minutes."/>
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm busy attr:r#type="submit">
                        {move || if busy.get() { "Pairing..." } else { "Continue" }}
                    </Button>
                </div>
            </form>
            <div class="standalone-note">
                "Get a code from a device that is already paired, under Settings, Sharing & access. Or run this on the computer:"
                <pre class="command">"rustycrew pair"</pre>
            </div>
        </Standalone>
    }
}

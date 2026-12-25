//! The screen of a browser that has no session yet.

use crate::app::{App, use_app};
use crate::connection::{MachinesButton, Standalone};
use crate::phone::Phone;
use crate::remote::Remote;
use crate::router::{encode, take_pairing_code};
use crate::ui::{Button, Kind, Size, TextField, button_classes};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::PRODUCT;

/// Where the app is published.
const RELEASES: &str = "https://github.com/TuroYT/rustycrew/releases";
/// Builds for work on it install next to the released app.
const PACKAGE: &str = if cfg!(debug_assertions) {
    "app.rustycrew.debug"
} else {
    "app.rustycrew"
};

/// Opens the app with a code. It names the package, so that no other app receives it.
fn app_link(address: &str, code: &str) -> String {
    format!(
        "intent://pair#address={}&code={}#Intent;scheme=rustycrew;package={PACKAGE};S.browser_fallback_url={};end",
        encode(address),
        encode(code),
        encode(RELEASES),
    )
}

/// Whether the Android app could take the code instead of this browser.
fn may_have_the_app() -> bool {
    let agent = window().navigator().user_agent().unwrap_or_default();
    agent.contains("Android")
}

#[component]
pub fn Pairing() -> impl IntoView {
    match (crate::phone::get(), crate::remote::get()) {
        (Some(phone), _) => view! { <Revoked phone/> }.into_any(),
        (None, Some(remote)) => view! { <PairRemote remote/> }.into_any(),
        (None, None) => view! { <PairBrowser/> }.into_any(),
    }
}

/// In the app, which is paired before it opens a machine.
#[component]
fn Revoked(phone: Phone) -> impl IntoView {
    view! {
        <Standalone title=Signal::derive(move || format!("This phone is no longer approved on {}", phone.machine()))>
            <p class="muted">
                "Someone removed it from the devices there. To use this machine again, run this on it and scan the new code from the list of machines."
            </p>
            <pre class="command">"rustycrew pair"</pre>
            <div class="standalone-actions">
                <MachinesButton/>
            </div>
        </Standalone>
    }
}

/// The code that is typed, and what becomes of it.
#[derive(Clone, Copy)]
struct Attempt {
    app: App,
    code: RwSignal<String>,
    error: RwSignal<Option<String>>,
    busy: RwSignal<bool>,
}

impl Attempt {
    fn new() -> Self {
        Self {
            app: use_app(),
            code: RwSignal::new(String::new()),
            error: RwSignal::new(None),
            busy: RwSignal::new(false),
        }
    }

    fn submit(self) {
        let Self {
            app,
            code,
            error,
            busy,
        } = self;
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
    }
}

/// The field for the code. The children come after the button.
#[component]
fn CodeForm(attempt: Attempt, children: Children) -> impl IntoView {
    let Attempt {
        code, error, busy, ..
    } = attempt;
    view! {
        <form class="standalone-form" on:submit=move |event| {
            event.prevent_default();
            attempt.submit();
        }>
            <TextField label="Pairing code" value=code error mono=true autofocus=true disabled=busy
                hint="It works once and expires after 15 minutes."/>
            <div class="standalone-actions">
                <Button kind=Kind::Primary size=Size::Sm busy attr:r#type="submit">
                    {move || if busy.get() { "Pairing..." } else { "Continue" }}
                </Button>
                {children()}
            </div>
        </form>
    }
}

/// Through a Connect server, which shows the machine and cannot let anybody in.
#[component]
fn PairRemote(remote: Remote) -> impl IntoView {
    let attempt = Attempt::new();
    if let Some(linked) = take_pairing_code() {
        attempt.code.set(linked);
        attempt.submit();
    }
    let title = move || {
        let no_longer = if remote.revoked() { "no longer" } else { "not" };
        format!("This browser is {no_longer} approved on {}", remote.name())
    };
    view! {
        <Standalone title=Signal::derive(title)>
            {move || remote.changed().then(|| view! {
                <p class="form-error" role="alert">
                    {remote.name()}" had another key when this browser was approved. That is normal if "{PRODUCT}
                    " was installed again on it. If not, do not type a code here."
                </p>
            })}
            <p class="muted">
                "Being signed in to Connect does not open your machines. Each one approves the browsers it lets in."
            </p>
            <CodeForm attempt><MachinesButton/></CodeForm>
            <div class="standalone-note">
                {move || format!("Run this on {}, or get a code in Settings, Sharing & access on a device that has access:", remote.name())}
                <pre class="command">"rustycrew pair"</pre>
            </div>
        </Standalone>
    }
}

/// Pairs with the code of a `#pair=…` link, or with one typed by hand.
#[component]
fn PairBrowser() -> impl IntoView {
    let attempt = Attempt::new();
    let code = attempt.code;
    if let Some(linked) = take_pairing_code() {
        code.set(linked);
        // The code works once: on Android the user first says who takes it.
        if !may_have_the_app() {
            attempt.submit();
        }
    }
    let to_app = move || {
        let address = location().origin().unwrap_or_default();
        code.with(|code| (!code.trim().is_empty()).then(|| app_link(&address, code.trim())))
    };

    view! {
        <Standalone title=format!("Pair this browser with {PRODUCT}")>
            <p class="muted">
                "Pairing gives this browser full control of your agents, and through them of the computer they run on."
            </p>
            <CodeForm attempt>
                {may_have_the_app().then_some(move || to_app().map(|link| view! {
                    <a class=button_classes(Kind::Outline, Size::Sm) href=link>"Open in the app"</a>
                }))}
            </CodeForm>
            <div class="standalone-note">
                "Get a code from a device that is already paired, under Settings, Sharing & access. Or run this on the computer:"
                <pre class="command">"rustycrew pair"</pre>
            </div>
        </Standalone>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_to_the_app_carries_both_and_nothing_can_leave_its_place() {
        let link = app_link("http://192.168.1.4:4577", "7K2M;end&x#");
        let start = "intent://pair#address=http%3A%2F%2F192.168.1.4%3A4577&code=7K2M%3Bend%26x%23#Intent;scheme=rustycrew;package=app.rustycrew";
        assert!(link.starts_with(start), "{link}");
        assert!(link.ends_with("releases;end"));
    }
}

//! The screen of a browser that has no session yet.

use crate::app::{App, use_app};
use crate::connection::{MachinesButton, Standalone};
use crate::phone::Phone;
use crate::remote::Remote;
use crate::router::{encode, take_pairing_code};
use crate::ui::{Button, Kind, Size, TextField, button_classes};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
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
    agent.contains("Android") // not translated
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
        <Standalone title=Signal::derive(move || t!(
            format!("This phone is no longer approved on {}", phone.machine()),
            format!("Ce téléphone n’est plus autorisé sur {}", phone.machine())
        ))>
            <p class="muted">
                {t!("Someone removed it from the devices there. To use this machine again, run this on it and scan the new code from the list of machines.", "Quelqu’un l’a retiré des appareils de cette machine. Pour l’utiliser à nouveau, lancez ceci dessus, puis scannez le nouveau code depuis la liste des machines.")}
            </p>
            // not translated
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
            error.set(Some(
                t!(
                    "Type the pairing code first.",
                    "Saisissez d’abord le code d’association."
                )
                .into(),
            ));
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
            <TextField label={t!("Pairing code", "Code d’association")} value=code error mono=true autofocus=true disabled=busy
                hint={t!("It works once and expires after 15 minutes.", "Il ne sert qu’une fois et expire après 15 minutes.")}/>
            <div class="standalone-actions">
                <Button kind=Kind::Primary size=Size::Sm busy attr:r#type="submit">
                    {move || if busy.get() { t!("Pairing...", "Association…") } else { t!("Continue", "Continuer") }}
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
        if remote.revoked() {
            t!(
                format!("This browser is no longer approved on {}", remote.name()),
                format!("Ce navigateur n’est plus autorisé sur {}", remote.name())
            )
        } else {
            t!(
                format!("This browser is not approved on {}", remote.name()),
                format!("Ce navigateur n’est pas autorisé sur {}", remote.name())
            )
        }
    };
    view! {
        <Standalone title=Signal::derive(title)>
            {move || remote.changed().then(|| view! {
                <p class="form-error" role="alert">
                    {remote.name()}{t!(" had another key when this browser was approved. That is normal if ", " avait une autre clé quand ce navigateur a été autorisé. C’est normal si ")}{PRODUCT}
                    {t!(" was installed again on it. If not, do not type a code here.", " y a été réinstallé. Sinon, ne saisissez pas de code ici.")}
                </p>
            })}
            <p class="muted">
                {t!("Being signed in to Connect does not open your machines. Each one approves the browsers it lets in.", "Être connecté à Connect n’ouvre pas vos machines. Chacune autorise les navigateurs qu’elle laisse entrer.")}
            </p>
            <CodeForm attempt><MachinesButton/></CodeForm>
            <div class="standalone-note">
                {move || t!(
                    format!("Run this on {}, or get a code in Settings, Sharing & access on a device that has access:", remote.name()),
                    format!("Lancez ceci sur {}, ou obtenez un code dans Réglages, Partage et accès, sur un appareil qui a accès :", remote.name())
                )}
                // not translated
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
        <Standalone title=t!(
            format!("Pair this browser with {PRODUCT}"),
            format!("Associer ce navigateur à {PRODUCT}")
        )>
            <p class="muted">
                {t!("Pairing gives this browser full control of your agents, and through them of the computer they run on.", "L’association donne à ce navigateur le contrôle total de vos agents, et à travers eux de l’ordinateur qui les exécute.")}
            </p>
            <CodeForm attempt>
                {may_have_the_app().then_some(move || to_app().map(|link| view! {
                    <a class=button_classes(Kind::Outline, Size::Sm) href=link>{t!("Open in the app", "Ouvrir dans l’application")}</a>
                }))}
            </CodeForm>
            <div class="standalone-note">
                {t!("Get a code from a device that is already paired, under Settings, Sharing & access. Or run this on the computer:", "Obtenez un code sur un appareil déjà associé, dans Réglages, Partage et accès. Ou lancez ceci sur l’ordinateur :")}
                // not translated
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

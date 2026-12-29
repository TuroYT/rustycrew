//! Using a link of the owner: `/join#CODE` makes an account, or gives a member a new password.

use super::api;
use super::entry::{Form, Place, Submit, password_rule, text};
use super::field::{Field, Purpose};
use crate::connection::Standalone;
use crate::net::http::device_name;
use crate::settings::controls::Block;
use crate::ui::{Button, Kind, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::{self as wire, Joining, Me, check_name, check_password};
use rustycrew_i18n::t;
use rustycrew_proto::PRODUCT;

/// Longer than any code, so that nothing hostile fills the field.
const MOST_CODE_CHARS: usize = 32;

/// The code that the address carries, `#7K2M-9QXD-0HTR`.
fn code_of_hash(hash: &str) -> String {
    let code = hash.strip_prefix('#').unwrap_or(hash);
    let kept = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-');
    kept.take(MOST_CODE_CHARS).collect()
}

/// For someone who is signed out: the code, then what it is for.
#[component]
pub fn Join() -> impl IntoView {
    let hash = location().hash().unwrap_or_default();
    let code = RwSignal::new(code_of_hash(&hash));
    let joining = RwSignal::new(None::<Joining>);
    move || match joining.get() {
        Some(joining) => view! { <Choose code=code.get_untracked() joining/> }.into_any(),
        None => view! { <Ask code joining/> }.into_any(),
    }
}

/// Looks at the code, at once when the address has it.
#[component]
fn Ask(code: RwSignal<String>, joining: RwSignal<Option<Joining>>) -> impl IntoView {
    let busy = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let look = move || {
        if busy.get_untracked() {
            return;
        }
        let typed = code.get_untracked();
        if typed.trim().is_empty() {
            problem.set(Some(
                t!(
                    "Type the code of your link.",
                    "Saisissez le code de votre lien."
                )
                .into(),
            ));
            return;
        }
        problem.set(None);
        busy.set(true);
        spawn_local(async move {
            match api::join_look(&typed).await {
                Ok(found) => {
                    let _ = joining.try_set(Some(found));
                }
                Err(failed) => {
                    let _ = problem.try_set(Some(failed.message));
                    let _ = busy.try_set(false);
                }
            }
        });
    };
    if !code.get_untracked().is_empty() {
        look();
    }
    view! {
        <Standalone title=t!(
            format!("Join {PRODUCT} Connect"),
            format!("Rejoindre {PRODUCT} Connect")
        )>
            <p class="muted">
                {t!("The owner of this server sent you a link. Open it, or type its code here.", "Le propriétaire de ce serveur vous a envoyé un lien. Ouvrez-le ou saisissez son code ici.")}
            </p>
            <form class="standalone-form" novalidate on:submit=move |event| {
                event.prevent_default();
                look();
            }>
                <Field
                    label={t!("Code of the link", "Code du lien")} purpose=Purpose::Code value=code autofocus=true
                    disabled=busy error=problem
                />
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm busy attr:r#type="submit">
                        {move || if busy.get() { t!("Checking the link", "Vérification du lien") } else { t!("Continue", "Continuer") }}
                    </Button>
                </div>
            </form>
        </Standalone>
    }
}

/// A name and a password, or only a password.
#[component]
fn Choose(code: String, joining: Joining) -> impl IntoView {
    let (name, password) = (text(), text());
    let form = Form::new();
    let new_account = joining == Joining::Account;
    let (title, intro) = match &joining {
        Joining::Account => (
            t!("Create your account", "Créez votre compte").to_owned(),
            t!("The owner of this server invited you. Choose a name and a password.", "Le propriétaire de ce serveur vous a invité. Choisissez un nom et un mot de passe.").to_owned(),
        ),
        Joining::Password { name } => (
            t!(
                format!("Choose a new password for {name}"),
                format!("Choisissez un nouveau mot de passe pour {name}")
            ),
            t!("The owner of this server made this link for you. Every browser signed in to your account is signed out.", "Le propriétaire de ce serveur a créé ce lien pour vous. Tous les navigateurs connectés à votre compte sont déconnectés.")
                .to_owned(),
        ),
    };
    let submit = move || {
        let filled = wire::Join {
            code: code.clone(),
            name: name.get_untracked().trim().to_owned(),
            password: password.get_untracked(),
            browser: device_name(),
        };
        let mut checks = Vec::new();
        if new_account {
            checks.push((Place::Name, check_name(&filled.name)));
        }
        checks.push((Place::Password, check_password(&filled.password)));
        form.send(checks, async move { api::join(&filled).await });
    };
    view! {
        <Standalone title>
            <p class="muted">{intro}</p>
            <form class="standalone-form" novalidate on:submit=move |event| {
                event.prevent_default();
                submit();
            }>
                {new_account.then(|| view! {
                    <Field
                        label={t!("Name", "Nom")} purpose=Purpose::Name value=name autofocus=true disabled=form.busy
                        error=form.error(Place::Name)
                        hint={t!("Letters from A to Z, digits, dots, dashes and underscores.", "Lettres de A à Z, chiffres, points, tirets et tirets bas.")}
                    />
                })}
                <Field
                    label={t!("Password", "Mot de passe")} purpose=Purpose::NewPassword value=password
                    autofocus=!new_account disabled=form.busy
                    error=form.error(Place::Password) hint=password_rule()
                />
                <Submit
                    form label=if new_account { t!("Create account", "Créer le compte") } else { t!("Save password", "Enregistrer le mot de passe") }
                    busy_label=if new_account { t!("Creating account", "Création du compte") } else { t!("Saving password", "Enregistrement") }
                />
            </form>
        </Standalone>
    }
}

/// A link opened in a browser that is signed in already.
#[component]
pub fn SignedInAlready(me: Signal<Option<Me>>) -> impl IntoView {
    let name = move || me.get().map(|me| me.name).unwrap_or_default();
    view! {
        <Block title={t!("This link is for someone who is signed out", "Ce lien s’ouvre en étant déconnecté")}>
            <p class="srow-plain">
                {t!("You are signed in as ", "Vous êtes connecté en tant que ")} <strong>{name}</strong>
                {t!(". Use Sign out above, then open the link again.", ". Utilisez « Se déconnecter » en haut, puis rouvrez le lien.")}
            </p>
        </Block>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_is_what_the_address_carries() {
        assert_eq!(code_of_hash("#7K2M-9QXD-0HTR"), "7K2M-9QXD-0HTR");
        assert_eq!(code_of_hash("7k2m"), "7k2m");
        assert_eq!(code_of_hash(""), "");
        assert_eq!(code_of_hash("#"), "");
        // Nothing but a code is kept, and not too much of it.
        assert_eq!(code_of_hash("#7K2M 9Q/XD%20é"), "7K2M9QXD20");
        let long = format!("#{}", "A".repeat(MOST_CODE_CHARS + 1));
        assert_eq!(code_of_hash(&long).len(), MOST_CODE_CHARS);
        let exact = format!("#{}", "A".repeat(MOST_CODE_CHARS));
        assert_eq!(code_of_hash(&exact).len(), MOST_CODE_CHARS);
    }
}

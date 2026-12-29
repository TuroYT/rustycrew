//! Settings: who is signed in, and the password.

use super::api;
use super::field::{Field, Purpose};
use super::settings::words;
use super::use_connect;
use crate::app::use_app;
use crate::settings::controls::{Block, Row};
use crate::ui::{Button, Dialog, Kind, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::{ChangePassword, Me, Role, check_password};
use rustycrew_i18n::t;

#[component]
pub fn Account(me: Signal<Option<Me>>, #[prop(into)] on_password: Callback<()>) -> impl IntoView {
    let changing = RwSignal::new(false);
    let name = Memo::new(move |_| me.get().map(|me| me.name).unwrap_or_default());
    let role = move || match me.get().map(|me| me.role) {
        Some(Role::Owner) => t!("Owner of this server", "Propriétaire de ce serveur"),
        _ => t!("Member", "Membre"),
    };
    view! {
        <Block title={t!("Account", "Compte")}>
            <Row words=words(t!("Name", "Nom"), "")>
                <span class="connect-value">{name}<span class="muted">{role}</span></span>
            </Row>
            <Row words=words(t!("Password", "Mot de passe"), t!("It gives the list of your machines. Each machine approves its devices itself.", "Il donne accès à la liste de vos machines. Chaque machine autorise elle-même ses appareils."))>
                <Button size=Size::Sm on:click=move |_| changing.set(true)>{t!("Change password", "Changer le mot de passe")}</Button>
            </Row>
        </Block>
        <Show when=move || changing.get()>
            <PasswordDialog
                name on_close=move |()| changing.set(false) on_change=on_password
            />
        </Show>
    }
}

#[component]
fn PasswordDialog(
    name: Memo<String>,
    #[prop(into)] on_close: Callback<()>,
    on_change: Callback<()>,
) -> impl IntoView {
    const FORM: &str = "connect-password-form";
    let app = use_app();
    let connect = use_connect();
    let (current, new) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let new_problem = RwSignal::new(None::<String>);
    let problem = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let form = ChangePassword {
            current: current.get_untracked(),
            new: new.get_untracked(),
        };
        let missing = form.current.is_empty();
        problem.set(missing.then(|| {
            t!(
                "Type your current password.",
                "Saisissez votre mot de passe actuel."
            )
            .to_owned()
        }));
        new_problem.set(check_password(&form.new).err());
        if missing || new_problem.with_untracked(Option::is_some) {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            match api::change_password(&form).await {
                Ok(()) => {
                    app.ui.toasts.success(t!(
                        "Password changed. Other browsers are signed out.",
                        "Mot de passe changé. Les autres navigateurs sont déconnectés."
                    ));
                    on_close.run(());
                    on_change.run(());
                }
                Err(failed) => {
                    let _ = problem.try_set(Some(connect.explain(failed)));
                    let _ = busy.try_set(false);
                }
            }
        });
    };
    view! {
        <Dialog
            title={t!("Change password", "Changer le mot de passe")}
            description={t!("Every other browser signed in to this account is signed out.", "Tous les autres navigateurs connectés à ce compte sont déconnectés.")}
            size="small"
            on_close
            footer=Box::new(move || view! {
                <Button size=Size::Sm on:click=move |_| on_close.run(())>{t!("Cancel", "Annuler")}</Button>
                <Button kind=Kind::Primary size=Size::Sm busy attr:r#type="submit" attr:form=FORM>
                    {t!("Change password", "Changer le mot de passe")}
                </Button>
            }.into_any())
        >
            <form id=FORM class="connect-form" novalidate on:submit=move |event| {
                event.prevent_default();
                submit();
            }>
                // Tells a password manager which entry to change.
                <input type="text" autocomplete="username" hidden prop:value=name/>
                <Field
                    label={t!("Current password", "Mot de passe actuel")} purpose=Purpose::Password value=current autofocus=true
                    disabled=busy error=problem
                />
                <Field
                    label={t!("New password", "Nouveau mot de passe")} purpose=Purpose::NewPassword value=new disabled=busy
                    error=new_problem hint=super::entry::password_rule()
                />
            </form>
        </Dialog>
    }
}

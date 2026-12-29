//! Settings: the account, its sessions, and for the owner the server.

use super::account::Account;
use super::{api, use_connect};
use crate::app::use_app;
use crate::clock::AgoLong;
use crate::settings::controls::{Block, Row, Words, parse_whole};
use crate::settings::save::Status;
use crate::ui::{Badge, BadgeKind, Button, Kind, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::{self as wire, MOST_MACHINES, Me, Role, Session};
use rustycrew_i18n::{Text, t, text};

#[component]
pub fn Settings(me: Signal<Option<Me>>) -> impl IntoView {
    let is_owner = Memo::new(move |_| me.get().is_some_and(|me| me.role == Role::Owner));
    let version = Memo::new(move |_| me.get().map(|me| me.version).unwrap_or_default());
    let renewed = RwSignal::new(0u32);
    view! {
        <h1 class="cut-lg">{t!("Settings", "Réglages")}</h1>
        <Account me on_password=move |()| renewed.update(|count| *count += 1)/>
        {move || {
            // A new password ended the other sessions.
            renewed.track();
            view! { <Sessions/> }
        }}
        <super::forget::ForgetBrowser/>
        <Show when=move || is_owner.get()>
            <super::owner::Numbers/>
            <super::members::Members/>
            <super::owner::OpenRegistration/>
            <super::owner::LegalNotice/>
        </Show>
        <Block title={t!("This server", "Ce serveur")}>
            <Show when=move || is_owner.get()><MachineLimit/></Show>
            <Row words=words(t!("Version", "Version"), t!("Update the container to get a newer one.", "Mettez à jour le conteneur pour en avoir une plus récente."))>
                <span class="mono">{version}</span>
            </Row>
        </Block>
        <Show when=move || !is_owner.get()><super::leave::DeleteAccount/></Show>
        <super::legal::LegalLinks/>
    }
}

pub fn words(title: &str, hint: &str) -> Words {
    Words::Text {
        title: Signal::stored(title.to_owned()),
        hint: Signal::stored(hint.to_owned()),
    }
}

/// Browsers that are signed in to the account.
#[component]
fn Sessions() -> impl IntoView {
    let connect = use_connect();
    let sessions = RwSignal::new(None::<Result<Vec<Session>, String>>);
    let load = move || {
        spawn_local(async move {
            let answer = api::sessions().await;
            let answer = answer.map_err(|problem| connect.explain(problem));
            let _ = sessions.try_set(Some(answer));
        });
    };
    load();
    view! {
        <Block
            title={t!("Signed-in browsers", "Navigateurs connectés")}
            description={t!("Signing one out ends its access to Connect. It stays approved on your machines until you revoke it there.", "Déconnecter un navigateur coupe son accès à Connect. Il reste autorisé sur vos machines tant que vous ne le révoquez pas là-bas.")}
        >
            {move || match sessions.get() {
                None => view! { <p class="srow-plain" role="status">{t!("Loading browsers", "Chargement des navigateurs")}</p> }.into_any(),
                Some(Err(message)) => view! {
                    <div class="srow-plain">
                        <p class="form-error" role="alert">{message}</p>
                        <Button on:click=move |_| load()>{t!("Try again", "Réessayer")}</Button>
                    </div>
                }.into_any(),
                Some(Ok(list)) => list
                    .into_iter()
                    .map(|session| view! { <SessionRow session on_end=load/> })
                    .collect_view()
                    .into_any(),
            }}
        </Block>
    }
}

#[component]
fn SessionRow(session: Session, on_end: impl Fn() + Copy + Send + Sync + 'static) -> impl IntoView {
    let app = use_app();
    let connect = use_connect();
    let busy = RwSignal::new(false);
    let Session {
        id,
        name,
        last_seen_at,
        created_at,
        current,
    } = session;
    let label = t!(format!("Sign out {name}"), format!("Déconnecter {name}"));
    let end = move |_| {
        busy.set(true);
        spawn_local(async move {
            match api::end_session(id).await {
                Ok(()) => app
                    .ui
                    .toasts
                    .info(t!("Browser signed out", "Navigateur déconnecté")),
                Err(problem) => app.ui.toasts.error(connect.explain(problem)),
            }
            let _ = busy.try_set(false);
            on_end();
        });
    };
    let note = move || {
        view! {
            {t!("Signed in ", "Connecté ")} <AgoLong at=created_at/>
            {(!current).then(|| view! { {t!(" · Last used ", " · Dernière utilisation : ")} <AgoLong at=last_seen_at/> })}
        }
    };
    view! {
        <Row words=words(&name, "") note>
            {if current {
                view! { <Badge kind=BadgeKind::Outline small=true>{t!("This browser", "Ce navigateur")}</Badge> }.into_any()
            } else {
                view! {
                    <Button
                        kind=Kind::DestructiveOutline size=Size::Xs busy
                        attr:aria-label=label on:click=end
                    >
                        {t!("Sign out", "Se déconnecter")}
                    </Button>
                }.into_any()
            }}
        </Row>
    }
}

/// How many machines each account may have. Saved when the field loses the focus.
#[component]
fn MachineLimit() -> impl IntoView {
    const TITLE: Text = text!("Machines per account", "Machines par compte");
    let connect = use_connect();
    let status = RwSignal::new(Status::Idle);
    let saved = RwSignal::new(None::<u32>);
    let draft = RwSignal::new(String::new());
    let default = wire::Settings::default().machines_per_account;
    let show = move |number: u32| {
        let _ = saved.try_set(Some(number));
        let _ = draft.try_set(number.to_string());
    };
    spawn_local(async move {
        match api::settings().await {
            Ok(settings) => show(settings.machines_per_account),
            Err(problem) => {
                let _ = status.try_set(Status::Failed(connect.explain(problem)));
            }
        }
    });
    let save = move |number: u32| {
        status.set(Status::Saving);
        let settings = wire::Settings {
            machines_per_account: number,
        };
        spawn_local(async move {
            let _ = match api::save_settings(&settings).await {
                Ok(()) => {
                    show(number);
                    status.try_set(Status::Saved)
                }
                Err(problem) => status.try_set(Status::Failed(connect.explain(problem))),
            };
        });
    };
    let commit = move || {
        // Also called when the page closes with the focus in the field.
        let Some(Some(now)) = saved.try_get_untracked() else {
            return;
        };
        match read_limit(&draft.get_untracked()) {
            Ok(number) if number == now => {
                draft.set(number.to_string());
                status.set(Status::Idle);
            }
            Ok(number) => save(number),
            Err(message) => status.set(Status::Failed(message)),
        }
    };
    view! {
        <Row
            words=words(TITLE.get(), t!("Machines above a new limit stay. No more can be added.", "Les machines au-delà d’une nouvelle limite restent. Impossible d’en ajouter d’autres.")) status
            changed=Signal::derive(move || saved.get().is_some_and(|now| now != default))
            on_reset=move |()| save(default)
        >
            <div class="number">
                <input
                    type="text" inputmode="numeric" class="input input-sm mono" aria-label=TITLE.get()
                    autocomplete="off" disabled=move || saved.get().is_none() bind:value=draft
                    on:blur=move |_| commit()
                    on:keydown=move |event| {
                        if event.key() == "Enter" {
                            event.prevent_default();
                            commit();
                        }
                    }
                />
            </div>
        </Row>
    }
}

fn read_limit(text: &str) -> Result<u32, String> {
    let settings = wire::Settings {
        // Zero is not allowed either, and gets the same words as all that is wrong.
        machines_per_account: parse_whole(text, MOST_MACHINES).unwrap_or(0),
    };
    settings.check().map(|()| settings.machines_per_account)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_whole_numbers_in_range() {
        assert_eq!(read_limit(" 7 "), Ok(7));
        assert_eq!(read_limit("500"), Ok(MOST_MACHINES));
        for wrong in ["", "0", "501", "-1", "a", "1.5"] {
            assert_eq!(read_limit(wrong), read_limit("0"), "{wrong}");
            assert!(read_limit(wrong).is_err(), "{wrong}");
        }
    }
}

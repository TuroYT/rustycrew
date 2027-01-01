//! For the owner: the people of the server, the links that wait, and disabling or deleting a
//! member.

use super::{api, use_connect};
use crate::app::use_app;
use crate::clock::{AgoLong, full_date, until};
use crate::settings::controls::{Block, Row};
use crate::ui::{Badge, BadgeKind, Button, Choice, Dialog, Icon, Kind, Question, Size, copy};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::{self as wire, Invitation, Member, Millis, Role};
use rustycrew_i18n::{common, t, tf};

use super::settings::words;

/// A link that was just made. Its code is shown here and nowhere else.
#[derive(Clone, PartialEq, Eq)]
struct Made {
    /// The member who gets a new password. `None` for a new member.
    member: Option<String>,
    url: String,
    expires_at: Millis,
}

/// `3 machines`, `1 machine`, `no machine`.
fn machines(count: u32) -> String {
    match count {
        0 => t!("No machine", "Aucune machine").into(),
        1 => t!("1 machine", "1 machine").into(),
        many => tf!("{many} machines", "{many} machines"),
    }
}

/// Where a link leads. The code is after `#`, so that it is not in a log or a referrer.
fn link_url(origin: &str, code: &str) -> String {
    format!("{origin}/join#{code}")
}

#[component]
pub fn Members() -> impl IntoView {
    let app = use_app();
    let connect = use_connect();
    let list = RwSignal::new(None::<Result<wire::Members, String>>);
    let made = RwSignal::new(None::<Made>);
    let making = RwSignal::new(false);
    let load = move || {
        spawn_local(async move {
            let answer = api::members().await;
            let answer = answer.map_err(|problem| connect.explain(problem));
            let _ = list.try_set(Some(answer));
        });
    };
    load();
    let make = move |member: Option<String>| {
        if making.get_untracked() {
            return;
        }
        making.set(true);
        spawn_local(async move {
            match api::invite(member.clone()).await {
                Ok(invited) => {
                    let origin = location().origin().unwrap_or_default();
                    let _ = made.try_set(Some(Made {
                        member,
                        url: link_url(&origin, &invited.code),
                        expires_at: invited.expires_at,
                    }));
                    load();
                }
                Err(problem) => app.ui.toasts.error(connect.explain(problem)),
            }
            let _ = making.try_set(false);
        });
    };
    let switch = move |member: Member, disabled: bool| {
        let name = member.name.clone();
        let run = move || {
            let (id, name) = (member.id.clone(), member.name.clone());
            spawn_local(async move {
                match api::set_disabled(&id, disabled).await {
                    Ok(()) if disabled => app.ui.toasts.info(tf!(
                        "{name} is disabled",
                        "Le compte de {name} est désactivé"
                    )),
                    Ok(()) => app
                        .ui
                        .toasts
                        .info(tf!("{name} is enabled", "Le compte de {name} est activé")),
                    Err(problem) => app.ui.toasts.error(connect.explain(problem)),
                }
                load();
            });
        };
        if disabled {
            app.ui.ask(
                Question::new(
                    tf!("Disable {name}?", "Désactiver {name} ?"),
                    t!("Every browser of this member is signed out at once, and the machines of this member are cut off from Connect. The machines and their data stay as they are. You can enable the account again.", "Tous les navigateurs de ce membre sont aussitôt déconnectés, et ses machines sont coupées de Connect. Les machines et leurs données restent telles quelles. Vous pourrez réactiver le compte."),
                ),
                vec![Choice::danger(t!("Disable member", "Désactiver le membre"), run)],
            );
        } else {
            run();
        }
    };
    let remove = move |member: Member| {
        let name = member.name.clone();
        let run = move || {
            let (id, name) = (member.id.clone(), member.name.clone());
            spawn_local(async move {
                match api::delete_member(&id).await {
                    Ok(()) => app.ui.toasts.info(tf!(
                        "The account of {name} is deleted",
                        "Le compte de {name} est supprimé"
                    )),
                    Err(problem) => app.ui.toasts.error(connect.explain(problem)),
                }
                load();
            });
        };
        app.ui.ask(
            Question::new(
                tf!("Delete {name}?", "Supprimer {name} ?"),
                t!("The account goes with its sessions, known browsers, machines and links, and everything is signed out at once. Threads and files on the machines of this member are not touched. This cannot be undone.", "Le compte disparaît avec ses sessions, ses navigateurs connus, ses machines et ses liens, et tout est aussitôt déconnecté. Les fils et les fichiers sur les machines de ce membre ne sont pas touchés. C’est définitif."),
            ),
            vec![Choice::danger(t!("Delete account", "Supprimer le compte"), run)],
        );
    };
    let cancel = move |id: i64| {
        spawn_local(async move {
            match api::cancel_invitation(id).await {
                Ok(()) => app.ui.toasts.info(t!("Link cancelled", "Lien annulé")),
                Err(problem) => app.ui.toasts.error(connect.explain(problem)),
            }
            load();
        });
    };
    let state = Memo::new(move |_| match list.get() {
        None => Load::Loading,
        Some(Err(message)) => Load::Failed(message),
        Some(Ok(_)) => Load::Ready,
    });
    let members = Memo::new(move |_| {
        list.with(|list| match list {
            Some(Ok(people)) => people.members.clone(),
            _ => Vec::new(),
        })
    });
    let waiting = Memo::new(move |_| {
        list.with(|list| match list {
            Some(Ok(people)) => people.invitations.clone(),
            _ => Vec::new(),
        })
    });
    view! {
        <Block
            title={t!("Members", "Membres")}
            description={t!("People who can sign in to this server. Each one sees only their own machines.", "Les personnes qui peuvent se connecter à ce serveur. Chacune ne voit que ses machines.")}
            actions=move || view! {
                <Button size=Size::Xs icon=Icon::Plus busy=making on:click=move |_| make(None)>
                    {t!("Invite a member", "Inviter un membre")}
                </Button>
            }
        >
            {move || match state.get() {
                Load::Loading => view! { <p class="srow-plain" role="status">{t!("Loading members", "Chargement des membres")}</p> }.into_any(),
                Load::Failed(message) => view! {
                    <div class="srow-plain">
                        <p class="form-error" role="alert">{message}</p>
                        <Button on:click=move |_| load()>{common::TRY_AGAIN.get()}</Button>
                    </div>
                }.into_any(),
                Load::Ready => view! {
                    <For
                        each=move || members.get()
                        key=|member| format!("{member:?}")
                        children=move |member| view! { <MemberRow member reset=make switch remove/> }
                    />
                    <For
                        each=move || waiting.get()
                        key=|invitation| format!("{invitation:?}")
                        children=move |invitation| view! { <WaitingRow invitation cancel/> }
                    />
                }.into_any(),
            }}
        </Block>
        {move || made.get().map(|shown| view! {
            <LinkDialog made=shown on_close=move |()| made.set(None)/>
        })}
    }
}

#[derive(Clone, PartialEq)]
enum Load {
    Loading,
    Failed(String),
    Ready,
}

#[component]
fn MemberRow(
    member: Member,
    reset: impl Fn(Option<String>) + Copy + Send + Sync + 'static,
    switch: impl Fn(Member, bool) + Copy + Send + Sync + 'static,
    remove: impl Fn(Member) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let Member {
        id,
        name,
        role,
        disabled,
        machines: count,
        last_seen_at,
        created_at,
        ..
    } = member.clone();
    let to_remove = member.clone();
    let app = use_app();
    let format = app.prefs.memo(|prefs| prefs.time_format);
    let note = move || {
        view! {
            {machines(count)}
            {move || tf!(" · Since {}", " · Depuis {}", full_date(created_at, format.get()))}
            {match (disabled, last_seen_at) {
                (true, _) => view! { {t!(" · Disabled", " · Désactivé")} }.into_any(),
                (false, Some(at)) => view! { {t!(" · Last used ", " · Dernière utilisation : ")} <AgoLong at/> }.into_any(),
                (false, None) => t!(" · Not signed in", " · Pas connecté").into_any(),
            }}
        }
    };
    let controls = match role {
        Role::Owner => view! { <Badge kind=BadgeKind::Outline small=true>{t!("Owner", "Propriétaire")}</Badge> }.into_any(),
        Role::Member => view! {
            {(!disabled).then(|| {
                let (id, label) = (id.clone(), tf!("Make a link for {name} to choose a new password", "Créer un lien pour que {name} choisisse un nouveau mot de passe"));
                view! {
                    <Button size=Size::Xs attr:aria-label=label on:click=move |_| reset(Some(id.clone()))>
                        {t!("Reset password", "Nouveau mot de passe")}
                    </Button>
                }
            })}
            <Button
                kind=if disabled { Kind::Outline } else { Kind::DestructiveOutline } size=Size::Xs
                attr:aria-label=t!(
                    format!("{} {name}", if disabled { "Enable" } else { "Disable" }),
                    format!("{} {name}", if disabled { "Activer" } else { "Désactiver" })
                )
                on:click=move |_| switch(member.clone(), !disabled)
            >
                {if disabled { t!("Enable", "Activer") } else { t!("Disable", "Désactiver") }}
            </Button>
            <Button
                kind=Kind::DestructiveOutline size=Size::Xs
                attr:aria-label=tf!("Delete {name}", "Supprimer {name}")
                on:click=move |_| remove(to_remove.clone())
            >
                {common::DELETE.get()}
            </Button>
        }.into_any(),
    };
    view! { <Row words=words(&name, "") note>{controls}</Row> }
}

/// A link that nobody has used yet.
#[component]
fn WaitingRow(
    invitation: Invitation,
    cancel: impl Fn(i64) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let Invitation {
        id,
        member,
        expires_at,
    } = invitation;
    let title = match &member {
        Some(name) => tf!(
            "New password for {name}",
            "Nouveau mot de passe pour {name}"
        ),
        None => t!("New member", "Nouveau membre").to_owned(),
    };
    let label = tf!("Cancel the link: {title}", "Annuler le lien : {title}");
    view! {
        <Row words=words(&title, "") note=move || view! { <Expires at=expires_at/> }>
            <Button size=Size::Xs attr:aria-label=label on:click=move |_| cancel(id)>{t!("Cancel link", "Annuler le lien")}</Button>
        </Row>
    }
}

/// `Expires in 3h`, kept up to date.
#[component]
fn Expires(at: Millis) -> impl IntoView {
    let app = use_app();
    let text = Memo::new(move |_| until(app.clock.now.get(), at));
    let format = app.prefs.memo(|prefs| prefs.time_format);
    view! {
        {t!("Link not used yet · Expires ", "Lien pas encore utilisé · Expire ")}
        <time class="ago" data-tip=move || full_date(at, format.get())>{text}</time>
    }
}

/// Where the owner takes the link, once.
#[component]
fn LinkDialog(made: Made, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let app = use_app();
    let Made {
        member,
        url,
        expires_at,
    } = made;
    let (title, description) = match &member {
        Some(_) => (
            t!(
                "Link for a new password",
                "Lien pour un nouveau mot de passe"
            ),
            t!(
                "Send it to the member. They choose a new password, and every browser of theirs is signed out then.",
                "Envoyez-le au membre. Il choisit un nouveau mot de passe, et tous ses navigateurs sont alors déconnectés."
            ),
        ),
        None => (
            t!("Link for a new member", "Lien pour un nouveau membre"),
            t!(
                "Send it to the person. They choose a name and a password.",
                "Envoyez-le à la personne. Elle choisit un nom et un mot de passe."
            ),
        ),
    };
    let to_copy = url.clone();
    view! {
        <Dialog
            title description on_close
            footer=Box::new(move || view! {
                <Button kind=Kind::Primary size=Size::Sm on:click=move |_| on_close.run(())>{common::DONE.get()}</Button>
            }.into_any())
        >
            <div class="connect-command">
                <pre class="command" tabindex="0">{url}</pre>
                <Button icon=Icon::Copy attr:autofocus=true on:click=move |_| copy(app, to_copy.clone(), common::LINK.get())>
                    {common::COPY.get()}
                </Button>
            </div>
            <p class="note"><Expires at=expires_at/>{t!(". It works once and is not shown again.", ". Il ne sert qu’une fois et ne sera plus affiché.")}</p>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machines_are_counted() {
        assert_eq!(machines(0), "No machine");
        assert_eq!(machines(1), "1 machine");
        assert_eq!(machines(2), "2 machines");
    }

    #[test]
    fn the_code_of_a_link_is_not_sent_to_a_server() {
        let url = link_url("https://connect.example.com", "7K2M-9QXD-0HTR");
        assert_eq!(url, "https://connect.example.com/join#7K2M-9QXD-0HTR");
        assert_eq!(
            url.split_once('#').map(|(page, _)| page),
            Some("https://connect.example.com/join")
        );
    }
}

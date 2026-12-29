//! Settings of the owner about the whole server: its numbers, who may create an account, and
//! the legal notice.

use super::settings::words;
use super::{api, use_connect};
use crate::settings::controls::{Block, Row, parse_whole};
use crate::ui::{Button, Kind, Segmented, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::{
    Legal, MAX_CONTACT_CHARS, MAX_HOST_CHARS, MAX_PUBLISHER_CHARS, MOST_ACCOUNTS, MOST_LOG_DAYS,
    Overview, Registration,
};
use rustycrew_i18n::{one, t};

/// The counts of the server, never what anyone does with it.
#[component]
pub fn Numbers() -> impl IntoView {
    let connect = use_connect();
    let overview = RwSignal::new(None::<Result<Overview, String>>);
    let load = move || {
        spawn_local(async move {
            let answer = api::overview().await;
            let answer = answer.map_err(|problem| connect.explain(problem));
            let _ = overview.try_set(Some(answer));
        });
    };
    load();
    view! {
        <Block
            title={t!("Overview", "Vue d’ensemble")}
            description={t!("Counts only. An account is active on a day when a browser or a machine of it used the server (UTC).", "Des chiffres seulement. Un compte est actif un jour donné si l’un de ses navigateurs ou l’une de ses machines a utilisé le serveur (UTC).")}
            actions=move || view! {
                <Button kind=Kind::Ghost size=Size::Xs on:click=move |_| load()>{t!("Refresh", "Actualiser")}</Button>
            }
        >
            {move || match overview.get() {
                None => view! { <p class="srow-plain" role="status">{t!("Loading numbers", "Chargement des chiffres")}</p> }.into_any(),
                Some(Err(message)) => view! {
                    <p class="srow-plain form-error" role="alert">{message}</p>
                }.into_any(),
                Some(Ok(overview)) => view! { <Counts overview/> }.into_any(),
            }}
        </Block>
    }
}

#[component]
fn Counts(overview: Overview) -> impl IntoView {
    let tiles = [
        (t!("Accounts", "Comptes"), overview.accounts.to_string()),
        (t!("Disabled", "Désactivés"), overview.disabled.to_string()),
        (
            t!("Machines online", "Machines en ligne"),
            t!(
                format!("{} of {}", overview.online, overview.machines),
                format!("{} sur {}", overview.online, overview.machines)
            ),
        ),
        (
            t!("Active today", "Actifs aujourd’hui"),
            overview.active_today.to_string(),
        ),
        (
            t!("Active in 30 days", "Actifs sur 30 jours"),
            overview.active_month.to_string(),
        ),
    ];
    let most = overview.days.iter().copied().max().unwrap_or(0).max(1);
    let count = overview.days.len();
    let bars = overview
        .days
        .iter()
        .enumerate()
        .map(|(index, active)| {
            // A day without anyone still has a line to see it by.
            let height = (f64::from(*active) / f64::from(most) * 38.0).max(1.0);
            let ago = count - 1 - index;
            let actifs = if one(*active) { "actif" } else { "actifs" };
            let tip = match ago {
                0 => t!(
                    format!("Today: {active} active"),
                    format!("Aujourd’hui : {active} {actifs}")
                ),
                1 => t!(
                    format!("Yesterday: {active} active"),
                    format!("Hier : {active} {actifs}")
                ),
                days => t!(
                    format!("{days} days ago: {active} active"),
                    format!("Il y a {days} jours : {active} {actifs}")
                ),
            };
            view! {
                <rect x=index * 10 y=40.0 - height width="8" height=height rx="1">
                    <title>{tip}</title>
                </rect>
            }
        })
        .collect_view();
    view! {
        <dl class="srow-plain numbers">
            {tiles.map(|(name, value)| view! { <div><dt>{name}</dt><dd>{value}</dd></div> })}
        </dl>
        <figure class="srow-plain curve">
            <svg
                viewBox=format!("0 0 {} 40", count.max(1) * 10) preserveAspectRatio="none"
                role="img" aria-label=t!(
                    format!("Active accounts of each of the last {count} days, at most {most}"),
                    format!("Comptes actifs sur chacun des {count} derniers jours, {most} au plus")
                )
            >
                {bars}
            </svg>
            <figcaption class="note">{t!(
                format!("Active accounts per day, last {count} days"),
                format!("Comptes actifs par jour, {count} derniers jours")
            )}</figcaption>
        </figure>
        <p class="srow-plain note">
            {t!("This server sees you as ", "Ce serveur vous voit comme ")}<span class="mono">{overview.your_address}</span>
            {t!(". If that is not your own address, a proxy in front of the server is not passing it on, and everyone shares the same limits.", ". Si ce n’est pas votre adresse, un proxy placé devant le serveur ne la transmet pas, et tout le monde partage les mêmes limites.")}
        </p>
    }
}

/// Whether anyone may create an account.
#[component]
pub fn OpenRegistration() -> impl IntoView {
    let connect = use_connect();
    let saved = RwSignal::new(None::<Registration>);
    let shown = RwSignal::new(false);
    let draft = RwSignal::new(String::new());
    let problem = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let show = move |now: Registration| {
        let _ = saved.try_set(Some(now));
        let _ = shown.try_set(now.open);
        let _ = draft.try_set(now.max_accounts.to_string());
    };
    spawn_local(async move {
        match api::registration().await {
            Ok(now) => show(now),
            Err(failed) => {
                let _ = problem.try_set(Some(connect.explain(failed)));
            }
        }
    });
    let save = move |new: Registration| {
        busy.set(true);
        problem.set(None);
        spawn_local(async move {
            match api::save_registration(&new).await {
                Ok(()) => {
                    show(new);
                    // The pages of visitors follow.
                    connect.load();
                }
                Err(failed) => {
                    let _ = problem.try_set(Some(connect.explain(failed)));
                    if let Some(Some(old)) = saved.try_get_untracked() {
                        show(old);
                    }
                }
            }
            let _ = busy.try_set(false);
        });
    };
    let choose = move |open: bool| {
        if let Some(now) = saved.get_untracked() {
            shown.set(open);
            save(Registration { open, ..now });
        }
    };
    let commit = move || {
        let Some(Some(now)) = saved.try_get_untracked() else {
            return;
        };
        match parse_whole(&draft.get_untracked(), MOST_ACCOUNTS)
            .ok()
            .filter(|most| *most > 0)
        {
            Some(max_accounts) if max_accounts == now.max_accounts => {}
            Some(max_accounts) => save(Registration {
                max_accounts,
                ..now
            }),
            None => problem.set(Some(t!(
                format!("Choose a number from 1 to {MOST_ACCOUNTS}."),
                format!("Choisissez un nombre de 1 à {MOST_ACCOUNTS}.")
            ))),
        }
    };
    view! {
        <Block
            title={t!("Registration", "Inscriptions")}
            description={t!("Off, people join with a link that you make. Anyone, a stranger can create an account with a name and a password. The legal notice below has to be filled in first.", "Sur invitation, on rejoint avec un lien que vous créez. Ouvert à tous, un inconnu peut créer un compte avec un nom et un mot de passe. Les mentions légales ci-dessous doivent d’abord être remplies.")}
        >
            <Row words=words(t!("Who can create an account", "Qui peut créer un compte"), t!("Each address gets a few tries an hour.", "Chaque adresse a droit à quelques essais par heure."))>
                <Segmented
                    label={t!("Who can create an account", "Qui peut créer un compte")} disabled=busy value=shown on_change=choose
                    options=vec![(false, t!("By invitation", "Sur invitation")), (true, t!("Anyone", "Tous"))]
                />
            </Row>
            <Row words=words(t!("Accounts at most", "Nombre de comptes maximum"), t!("Yours counts. No stranger gets an account beyond it.", "Le vôtre compte. Au-delà, aucun inconnu n’obtient de compte."))>
                <div class="number">
                    <input
                        type="text" inputmode="numeric" class="input input-sm mono"
                        aria-label={t!("Accounts at most", "Nombre de comptes maximum")} autocomplete="off"
                        disabled=move || saved.get().is_none() bind:value=draft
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
            {move || problem.get().map(|text| view! {
                <p class="srow-plain form-error" role="alert">{text}</p>
            })}
        </Block>
    }
}

/// Who runs the server, for its legal pages.
#[component]
pub fn LegalNotice() -> impl IntoView {
    let connect = use_connect();
    // Not what visitors see: a notice that is not complete is saved and not shown.
    let saved = RwSignal::new(None::<Result<Legal, String>>);
    spawn_local(async move {
        let answer = api::legal().await;
        let answer = answer.map_err(|problem| connect.explain(problem));
        let _ = saved.try_set(Some(answer));
    });
    view! {
        <Block
            title={t!("Legal notice", "Mentions légales")}
            description={t!(
                "Shown on public pages: notice, privacy and terms, once publisher and contact are filled in.",
                "Affichées sur des pages publiques : mentions, confidentialité et conditions, une fois l’éditeur et le contact remplis."
            )}
        >
            {move || match saved.get() {
                None => view! { <p class="srow-plain" role="status">{t!("Loading the notice", "Chargement des mentions")}</p> }.into_any(),
                Some(Err(message)) => view! {
                    <p class="srow-plain form-error" role="alert">{message}</p>
                }.into_any(),
                Some(Ok(now)) => view! { <LegalForm now/> }.into_any(),
            }}
        </Block>
    }
}

#[component]
fn LegalForm(now: Legal) -> impl IntoView {
    let connect = use_connect();
    let text = || RwSignal::new(String::new());
    let (publisher, contact, host, days) = (text(), text(), text(), text());
    publisher.set(now.publisher);
    contact.set(now.contact);
    host.set(now.host);
    days.set(
        now.log_days
            .map(|days| days.to_string())
            .unwrap_or_default(),
    );
    let problem = RwSignal::new(None::<String>);
    let saved = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let save = move || {
        if busy.get_untracked() {
            return;
        }
        saved.set(false);
        let typed = days.get_untracked();
        let log_days = match typed.trim() {
            "" => None,
            typed => match parse_whole(typed, MOST_LOG_DAYS)
                .ok()
                .filter(|days| *days > 0)
            {
                Some(days) => Some(days),
                None => {
                    problem.set(Some(t!(
                        format!("Keep the logs from 1 to {MOST_LOG_DAYS} days."),
                        format!("Conservez les journaux de 1 à {MOST_LOG_DAYS} jours.")
                    )));
                    return;
                }
            },
        };
        let legal = Legal {
            publisher: publisher.get_untracked(),
            contact: contact.get_untracked(),
            host: host.get_untracked(),
            log_days,
        };
        if let Err(message) = legal.check() {
            problem.set(Some(message));
            return;
        }
        problem.set(None);
        busy.set(true);
        spawn_local(async move {
            match api::save_legal(&legal).await {
                Ok(()) => {
                    let _ = saved.try_set(true);
                    connect.load();
                }
                Err(failed) => {
                    let _ = problem.try_set(Some(connect.explain(failed)));
                }
            }
            let _ = busy.try_set(false);
        });
    };
    view! {
        <form class="srow-plain legal-form" novalidate on:submit=move |event| {
            event.prevent_default();
            save();
        }>
            <label class="field">
                <span>{t!("Publisher", "Éditeur")}</span>
                <textarea class="input" rows="3" maxlength=MAX_PUBLISHER_CHARS bind:value=publisher></textarea>
                <span class="note">{t!("Your name or company, and what the law asks you to say.", "Votre nom ou votre société, et ce que la loi demande d’indiquer.")}</span>
            </label>
            <label class="field">
                <span>{t!("Contact", "Contact")}</span>
                <input type="text" class="input" maxlength=MAX_CONTACT_CHARS autocomplete="off" bind:value=contact/>
                <span class="note">{t!("Where people write, an e-mail address as a rule.", "Où vous écrire, en général une adresse e-mail.")}</span>
            </label>
            <label class="field">
                <span>{t!("Host", "Hébergeur")}</span>
                <textarea class="input" rows="3" maxlength=MAX_HOST_CHARS bind:value=host></textarea>
                <span class="note">{t!("Who hosts the server: name, address and telephone number.", "Qui héberge le serveur : nom, adresse et numéro de téléphone.")}</span>
            </label>
            <label class="field">
                <span>{t!("Days the logs are kept", "Jours de conservation des journaux")}</span>
                <input type="text" inputmode="numeric" class="input mono" autocomplete="off" bind:value=days/>
                <span class="note">{t!("As your host or your proxy keeps them. Empty if you do not know.", "Comme les garde votre hébergeur ou votre proxy. Vide si vous ne savez pas.")}</span>
            </label>
            {move || problem.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
            <div class="standalone-actions">
                <Button kind=Kind::Primary size=Size::Sm busy attr:r#type="submit">{t!("Save notice", "Enregistrer les mentions")}</Button>
                <span class="note" role="status">{move || saved.get().then_some(t!("Saved", "Enregistré"))}</span>
            </div>
        </form>
    }
}

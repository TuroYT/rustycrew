//! Adding a machine: the page that `rustycrew connect link` leads to.

use super::api;
use super::approve::approve_here;
use super::field::{Field, Purpose};
use super::page::{Page, PageLink, forget_code};
use super::use_connect;
use crate::net::http::device_name;
use crate::ui::{Button, Kind, Size, Spinner, button_classes};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::link::{LINK_CODE_CHARS, LinkAsk, LinkOffer, LinkStep};
use rustycrew_i18n::t;
use rustycrew_proto::PRODUCT;

/// How often the answer of the machine is asked for, in milliseconds.
const POLL: u32 = 1000;

/// Characters of the code that approves this browser on the machine.
const PAIRING_CODE_CHARS: usize = 12;

/// What a link such as `/add#7K2M-9QXD-4T8P-Z0AC-6WNE` holds. Only the machine knows the second
/// code, and it must not reach the Connect server, which could approve itself with it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Codes {
    link: String,
    /// Not there when the machine lets no browser in.
    pairing: Option<String>,
}

fn codes_of_link(hash: &str) -> Option<Codes> {
    let codes = hash.strip_prefix('#')?;
    if !codes.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let codes: String = codes.chars().filter(|c| *c != '-').collect();
    let (link, pairing) = codes.split_at_checked(LINK_CODE_CHARS)?;
    let pairing = match pairing.len() {
        0 => None,
        PAIRING_CODE_CHARS => Some(pairing.to_owned()),
        _ => return None,
    };
    let (start, end) = link.split_at(LINK_CODE_CHARS / 2);
    Some(Codes {
        link: format!("{start}-{end}"),
        pairing,
    })
}

#[derive(Clone, PartialEq)]
enum View {
    /// No code yet, or one that did not work.
    Typing,
    Offer {
        code: String,
        offer: LinkOffer,
    },
    /// It was added, and approves this browser.
    Approving {
        name: String,
    },
    /// It was added. It never opens by itself: the person presses to open it.
    Done {
        name: String,
        machine: String,
        approved: bool,
    },
}

#[component]
pub fn Add() -> impl IntoView {
    let connect = use_connect();
    let view = RwSignal::new(View::Typing);
    let typed = RwSignal::new(String::new());
    let problem = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let find = move || {
        if busy.get_untracked() {
            return;
        }
        let code = typed.get_untracked().trim().to_owned();
        if code.is_empty() {
            problem.set(Some(
                t!("Type the code first.", "Saisissez d’abord le code.").into(),
            ));
            return;
        }
        problem.set(None);
        busy.set(true);
        spawn_local(async move {
            match api::link_offer(&code).await {
                Ok(offer) => {
                    let _ = view.try_set(View::Offer { code, offer });
                }
                Err(failed) => {
                    let _ = problem.try_set(Some(connect.explain(failed)));
                }
            }
            let _ = busy.try_set(false);
        });
    };
    let pairing = StoredValue::new(None::<String>);
    if let Some(codes) = codes_of_link(&location().hash().unwrap_or_default()) {
        pairing.set_value(codes.pairing);
        typed.set(codes.link);
        find();
    }

    // Asks for the machine, then waits for what its user says there.
    let ask = move || {
        let View::Offer { code, .. } = view.get_untracked() else {
            return;
        };
        problem.set(None);
        busy.set(true);
        spawn_local(async move {
            let form = LinkAsk {
                browser: device_name(),
            };
            let mut answer = api::link_ask(&code, &form).await;
            while answer.is_ok() {
                let offer = match api::link_offer(&code).await {
                    Ok(offer) => offer,
                    Err(failed) => {
                        answer = Err(failed);
                        break;
                    }
                };
                match &offer.step {
                    LinkStep::Linked { machine } => {
                        let name = offer.name.clone();
                        let approved = match pairing.try_get_value().flatten() {
                            Some(code) => {
                                let name = name.clone();
                                let _ = view.try_set(View::Approving { name });
                                approve_here(machine, &code).await
                            }
                            None => false,
                        };
                        // Not when the page was left meanwhile.
                        if view.try_get_untracked().is_some() {
                            forget_code(Page::Add);
                            view.set(View::Done {
                                name,
                                machine: machine.clone(),
                                approved,
                            });
                        }
                        return;
                    }
                    LinkStep::Refused { .. } => {
                        let code = code.clone();
                        let _ = view.try_set(View::Offer { code, offer });
                        break;
                    }
                    LinkStep::Waiting | LinkStep::Asked => {
                        let code = code.clone();
                        if view.try_set(View::Offer { code, offer }).is_some() {
                            return;
                        }
                    }
                }
                TimeoutFuture::new(POLL).await;
            }
            if let Err(failed) = answer {
                let _ = problem.try_set(Some(connect.explain(failed)));
            }
            let _ = busy.try_set(false);
        });
    };
    let again = move |_| {
        typed.set(String::new());
        pairing.set_value(None);
        forget_code(Page::Add);
        problem.set(None);
        view.set(View::Typing);
    };
    // The same offer is read again and again while its answer is awaited.
    let shown = Memo::new(move |_| view.get());
    view! {
        <section class="connect-empty">
            {move || match shown.get() {
                View::Typing => view! {
                    <h1 class="cut-lg">{t!("Add a machine", "Ajouter une machine")}</h1>
                    <p class="muted">
                        {t!("Run ", "Lancez ")}
                        // not translated
                        <code class="mono">"rustycrew connect link"</code>
                        {t!(" on the machine to add. It prints a link and a code.", " sur la machine à ajouter. La commande affiche un lien et un code.")}
                    </p>
                    <form class="connect-form" novalidate on:submit=move |event| {
                        event.prevent_default();
                        find();
                    }>
                        <Field
                            label={t!("Code", "Code")} purpose=Purpose::Code value=typed autofocus=true disabled=busy
                            error=problem hint={t!("8 characters. They work for 15 minutes.", "8 caractères, valables 15 minutes.")}
                        />
                        <div class="standalone-actions">
                            <Button kind=Kind::Primary size=Size::Sm busy attr:r#type="submit">{t!("Continue", "Continuer")}</Button>
                        </div>
                    </form>
                }.into_any(),
                View::Approving { name } => view! {
                    <h1 class="cut-lg" dir="auto">{t!(format!("{name} was added"), format!("{name} a été ajoutée"))}</h1>
                    <p class="connect-wait" role="status">
                        <Spinner/>
                        <span>{t!("Approving this browser on ", "Autorisation de ce navigateur sur ")}<bdi>{name}</bdi></span>
                    </p>
                }.into_any(),
                View::Done { name, machine, approved } => view! {
                    <h1 class="cut-lg" dir="auto">{t!(format!("{name} was added"), format!("{name} a été ajoutée"))}</h1>
                    <p role="status">
                        {if approved {
                            t!("It is linked to your account, and this browser is approved on it.", "Elle est liée à votre compte, et ce navigateur y est autorisé.")
                        } else {
                            t!("It is linked to your account. It asks for a pairing code the first time you open it.", "Elle est liée à votre compte. Elle demandera un code d’association à la première ouverture.")
                        }}
                    </p>
                    <div class="standalone-actions">
                        <a class=button_classes(Kind::Primary, Size::Sm) href=crate::remote::path_of(&machine) rel="external">
                            <bdi>{t!("Open ", "Ouvrir ")}{name}</bdi>
                        </a>
                        <PageLink to=Page::Machines class="connect-link">{t!("See my machines", "Voir mes machines")}</PageLink>
                    </div>
                }.into_any(),
                View::Offer { offer, .. } => view! {
                    <Offer offer approves=pairing.with_value(Option::is_some) problem busy ask/>
                    <Show when=move || !busy.get()>
                        <p class="note">
                            <button type="button" class="connect-link" on:click=again>{t!("Type another code", "Saisir un autre code")}</button>
                        </p>
                    </Show>
                }.into_any(),
            }}
        </section>
    }
}

#[component]
fn Offer(
    offer: LinkOffer,
    /// The machine lets this browser in as well.
    approves: bool,
    problem: RwSignal<Option<String>>,
    busy: RwSignal<bool>,
    ask: impl Fn() + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let LinkOffer {
        name,
        system,
        version,
        address,
        step,
        ..
    } = offer;
    let title = t!(format!("Add {name}?"), format!("Ajouter {name} ?"));
    view! {
        <h1 class="cut-lg" dir="auto">{title}</h1>
        <dl class="connect-facts">
            <dt>{t!("System", "Système")}</dt><dd>{system}</dd>
            <dt>{t!("Address", "Adresse")}</dt><dd class="mono">{address}</dd>
            <dt>{PRODUCT}</dt><dd>{t!(format!("Version {version}"), format!("Version {version}"))}</dd>
        </dl>
        {move || problem.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        {match step {
            LinkStep::Refused { message } => view! {
                <p class="form-error" role="alert">{message}</p>
                <p class="muted">{t!("Start again on the machine to get a new code.", "Recommencez sur la machine pour obtenir un nouveau code.")}</p>
            }.into_any(),
            LinkStep::Asked => view! {
                <p class="connect-wait" role="status">
                    <Spinner/>
                    <span>{t!("Answer the question on ", "Répondez à la question sur ")}<bdi>{name}</bdi>{t!(", where you asked for this code.", ", là où vous avez demandé ce code.")}</span>
                </p>
                // A page that was loaded again does not know that it was waiting.
                <Show when=move || !busy.get()>
                    <div class="standalone-actions">
                        <Button size=Size::Sm on:click=move |_| ask()>{t!("I have answered", "J’ai répondu")}</Button>
                    </div>
                </Show>
            }.into_any(),
            LinkStep::Waiting | LinkStep::Linked { .. } => view! {
                <p>
                    {t!("Continue only if you have just asked for this code yourself.", "Continuez seulement si vous venez de demander ce code vous-même.")}
                    {approves.then_some(t!(" The machine then also lets this browser in.", " La machine autorisera aussi ce navigateur."))}
                </p>
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm busy on:click=move |_| ask()>{t!("Add machine", "Ajouter la machine")}</Button>
                    <PageLink to=Page::Machines class="connect-link">{t!("Cancel", "Annuler")}</PageLink>
                </div>
            }.into_any(),
        }}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_hold_whole_codes_or_none() {
        let read = |hash| {
            let codes = codes_of_link(hash)?;
            Some((codes.link, codes.pairing))
        };
        let link = || "7K2M-9QXD".to_owned();
        assert_eq!(read("#7K2M-9QXD"), Some((link(), None)));
        assert_eq!(read("#7K2M9QXD"), Some((link(), None)));
        assert_eq!(
            read("#7K2M-9QXD-4T8P-Z0AC-6WNE"),
            Some((link(), Some("4T8PZ0AC6WNE".into())))
        );
        for none in [
            "",
            "#",
            "7K2M-9QXD",
            "#7K2M-9QX",
            "#7K2M-9QXD0",
            "#7K2M-9QXD-4T8P-Z0AC-6WN",
            "#7K2M-9QXD-4T8P-Z0AC-6WNE0",
            "#7K2M-9QX\u{e9}",
        ] {
            assert_eq!(read(none), None, "{none}");
        }
    }
}

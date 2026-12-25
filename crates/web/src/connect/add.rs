//! Adding a machine: the page that `rustycrew connect link` leads to.

use super::api;
use super::field::{Field, Purpose};
use super::page::{Page, PageLink};
use super::use_connect;
use crate::app::use_app;
use crate::net::http::device_name;
use crate::ui::{Button, Kind, Size, Spinner};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::link::{LINK_CODE_CHARS, LinkAsk, LinkOffer, LinkStep};
use rustycrew_proto::PRODUCT;

/// How often the answer of the machine is asked for, in milliseconds.
const POLL: u32 = 1000;

/// The code of a link, `/add#7K2M-9QXD`.
fn code_of_link(hash: &str) -> Option<String> {
    let code = hash.strip_prefix('#')?;
    let count = code.chars().filter(char::is_ascii_alphanumeric).count();
    (count == LINK_CODE_CHARS).then(|| code.to_owned())
}

#[derive(Clone, PartialEq)]
enum View {
    /// No code yet, or one that did not work.
    Typing,
    Offer {
        code: String,
        offer: LinkOffer,
    },
}

#[component]
pub fn Add() -> impl IntoView {
    let connect = use_connect();
    let app = use_app();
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
            problem.set(Some("Type the code first.".into()));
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
    if let Some(code) = code_of_link(&location().hash().unwrap_or_default()) {
        typed.set(code);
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
                    LinkStep::Linked => {
                        // Not when the page was left meanwhile.
                        if view.try_get_untracked().is_some() {
                            app.ui.toasts.info(format!("{} was added", offer.name));
                            connect.go(Page::Machines);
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
        problem.set(None);
        view.set(View::Typing);
    };
    // The same offer is read again and again while its answer is awaited.
    let shown = Memo::new(move |_| view.get());
    view! {
        <section class="connect-empty">
            {move || match shown.get() {
                View::Typing => view! {
                    <h1>"Add a machine"</h1>
                    <p class="muted">
                        "Run "<code class="mono">"rustycrew connect link"</code>
                        " on the machine to add. It prints a link and a code."
                    </p>
                    <form class="connect-form" novalidate on:submit=move |event| {
                        event.prevent_default();
                        find();
                    }>
                        <Field
                            label="Code" purpose=Purpose::Code value=typed autofocus=true disabled=busy
                            error=problem hint="8 characters. They work for 15 minutes."
                        />
                        <div class="standalone-actions">
                            <Button kind=Kind::Primary size=Size::Sm busy attr:r#type="submit">"Continue"</Button>
                        </div>
                    </form>
                }.into_any(),
                View::Offer { offer, .. } => view! {
                    <Offer offer problem busy ask/>
                    <Show when=move || !busy.get()>
                        <p class="note">
                            <button type="button" class="connect-link" on:click=again>"Type another code"</button>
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
    let title = format!("Add {name}?");
    view! {
        <h1 dir="auto">{title}</h1>
        <dl class="connect-facts">
            <dt>"System"</dt><dd>{system}</dd>
            <dt>"Address"</dt><dd class="mono">{address}</dd>
            <dt>{PRODUCT}</dt><dd>{format!("Version {version}")}</dd>
        </dl>
        {move || problem.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        {match step {
            LinkStep::Refused { message } => view! {
                <p class="form-error" role="alert">{message}</p>
                <p class="muted">"Run the command again on the machine to get a new code."</p>
            }.into_any(),
            LinkStep::Asked => view! {
                <p class="connect-wait" role="status">
                    <Spinner/>
                    <span>"Answer the question on "<bdi>{name}</bdi>", where you asked for this code."</span>
                </p>
                // A page that was loaded again does not know that it was waiting.
                <Show when=move || !busy.get()>
                    <div class="standalone-actions">
                        <Button size=Size::Sm on:click=move |_| ask()>"I have answered"</Button>
                    </div>
                </Show>
            }.into_any(),
            LinkStep::Waiting | LinkStep::Linked => view! {
                <p>"Continue only if you have just asked for this code yourself."</p>
                <div class="standalone-actions">
                    <Button kind=Kind::Primary size=Size::Sm busy on:click=move |_| ask()>"Add machine"</Button>
                    <PageLink to=Page::Machines class="connect-link">"Cancel"</PageLink>
                </div>
            }.into_any(),
        }}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_hold_a_whole_code_or_none() {
        assert_eq!(code_of_link("#7K2M-9QXD").as_deref(), Some("7K2M-9QXD"));
        assert_eq!(code_of_link("#7k2m9qxd").as_deref(), Some("7k2m9qxd"));
        for none in ["", "#", "7K2M-9QXD", "#7K2M-9QX", "#7K2M-9QXD0", "#é"] {
            assert_eq!(code_of_link(none), None, "{none}");
        }
    }
}

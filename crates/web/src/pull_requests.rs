//! The pull requests of every project. Styles: `styles/layout.css`, `styles/git.css`.

use crate::app::use_app;
use crate::clock::Ago;
use crate::net::Connection;
use crate::ui::{Button, Glyph, Icon, PrMark, Size, Skeleton};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::PrSearch;
use rustycrew_proto::{PrSummary, ProjectId, RpcError};
use std::time::Duration;

/// The most the server gives at once.
const MOST: u32 = 50;
/// How long typing stops before searching.
const PAUSE: Duration = Duration::from_millis(300);

type Found = Option<Result<Vec<PrSummary>, RpcError>>;

#[component]
pub fn PullRequests() -> impl IntoView {
    let app = use_app();
    let projects = Memo::new(move |_| {
        app.shell.projects.with(|projects| {
            let known = projects.iter().filter(|p| p.is_git && !p.missing);
            known
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    let full_access = Memo::new(move |_| app.shell.full_access());
    let query = RwSignal::new(String::new());
    let list = move || {
        if !full_access.get() {
            return view! {
                <div class="empty">
                    <h2>{t!("This device cannot list pull requests", "Cet appareil ne peut pas lister les pull requests")}</h2>
                    <p>{t!("It needs full access to this server. Give it from another device, in Settings.", "Il lui faut un accès complet à ce serveur. Accordez-le depuis un autre appareil, dans les réglages.")}</p>
                </div>
            }
            .into_any();
        }
        if projects.with(Vec::is_empty) {
            return view! {
                <div class="empty">
                    <h2>{t!("No repository yet", "Aucun dépôt pour l’instant")}</h2>
                    <p>{t!("Add a project whose folder is a Git repository to see its pull requests here.", "Ajoutez un projet dont le dossier est un dépôt Git pour voir ses pull requests ici.")}</p>
                </div>
            }
            .into_any();
        }
        let mut search = debounce(PAUSE, move |typed: String| {
            query.try_set(typed);
        });
        view! {
            <label class="pr-search">
                <Glyph icon=Icon::Search/>
                <input
                    type="search" class="input" aria-label={t!("Search pull requests", "Rechercher des pull requests")}
                    placeholder={t!("Search by title or number", "Rechercher par titre ou numéro")} autocomplete="off" dir="auto"
                    prop:value=query.get_untracked()
                    on:input=move |event| search(event_target_value(&event))
                />
            </label>
            <For each=move || projects.get() key=Clone::clone let((id, name))>
                <OfProject id name query/>
            </For>
        }
        .into_any()
    };
    view! {
        <header class="topbar"></header>
        <div class="page-frame">
            <div class="page-scroll topbar-fade">
                <div class="page-lane lane">
                    <h1 class="cut-lg">{t!("Pull requests", "Pull requests")}</h1>
                    {list}
                </div>
            </div>
        </div>
    }
}

/// Its open pull requests, or those of any state that match the query.
#[component]
fn OfProject(id: ProjectId, name: String, query: RwSignal<String>) -> impl IntoView {
    let app = use_app();
    let found = RwSignal::new(None::<Result<Vec<PrSummary>, RpcError>>);
    let id = StoredValue::new(id);
    let again = RwSignal::new(0u32);
    let ticket = StoredValue::new(0u64);
    let live = Memo::new(move |_| app.net.status.get() == Connection::Live);
    Effect::new(move || {
        again.track();
        let query = query.get().trim().to_owned();
        if !live.get() {
            return;
        }
        ticket.update_value(|ticket| *ticket += 1);
        let mine = ticket.get_value();
        let reply = app.net.call(PrSearch {
            project_id: id.get_value(),
            query,
            limit: MOST,
        });
        spawn_local(async move {
            let reply = reply.await;
            // Neither gone nor asked something else since.
            if ticket.try_get_value() == Some(mine) {
                found.set(Some(reply));
            }
        });
    });
    let retry = move |_| {
        found.set(None);
        again.update(|times| *times += 1);
    };
    let list = move |found: Found| {
        match found {
        None => view! {
            <span class="unseen" role="status">{t!("Loading pull requests", "Chargement des pull requests")}</span>
            <Skeleton height="2.5rem"/>
        }
        .into_any(),
        Some(Err(error)) => view! {
            <p class="note-error" role="alert">{error.message}</p>
            <div><Button size=Size::Sm on:click=retry>{t!("Try again", "Réessayer")}</Button></div>
        }
        .into_any(),
        Some(Ok(list)) if list.is_empty() => {
            let nothing = if query.with_untracked(|query| query.trim().is_empty()) {
                t!("No open pull request.", "Aucune pull request ouverte.")
            } else {
                t!("No pull request matches.", "Aucune pull request ne correspond.")
            };
            view! { <p class="note">{nothing}</p> }.into_any()
        }
        Some(Ok(list)) => {
            let is_cut = list.len() >= MOST as usize;
            view! {
                <ul class="pr-list">{list.into_iter().map(line).collect_view()}</ul>
                {is_cut.then(|| view! {
                    <p class="note">{t!(
                        format!("Only the {MOST} newest are shown. Search to find others."),
                        format!("Seules les {MOST} plus récentes sont affichées. Faites une recherche pour trouver les autres.")
                    )}</p>
                })}
            }
            .into_any()
        }
    }
    };
    view! {
        <section class="pr-project">
            <h2 dir="auto">{name}</h2>
            {move || list(found.get())}
        </section>
    }
}

fn line(request: PrSummary) -> impl IntoView {
    view! {
        <li>
            <a class="pr-line" href=request.url target="_blank" rel="noopener noreferrer">
                <PrMark state=request.state/>
                <span class="pr-line-title truncate" dir="auto">{request.title}</span>
                <span class="pr-line-more">
                    {format!("#{} · {}", request.number, request.author)}
                    {request.updated_at.map(|at| view! { " · " <Ago at/> })}
                </span>
            </a>
        </li>
    }
}

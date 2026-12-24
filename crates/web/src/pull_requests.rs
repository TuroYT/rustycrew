//! The open pull requests of every project. Styles: `styles/layout.css`, `styles/git.css`.

use crate::app::use_app;
use crate::clock::Ago;
use crate::layout::{Crumb, WorkspaceHeader};
use crate::net::Connection;
use crate::ui::{Button, PrMark, Size, Skeleton};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::PrSearch;
use rustycrew_proto::{PrSummary, ProjectId, RpcError};

const MOST: u32 = 50;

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
    view! {
        <WorkspaceHeader crumbs=|| view! { <Crumb>"Pull requests"</Crumb> }/>
        <div class="page-scroll topbar-fade">
            <div class="page">
                <For each=move || projects.get() key=Clone::clone let((id, name))>
                    <OfProject id name/>
                </For>
                <Show when=move || projects.with(Vec::is_empty)>
                    <div class="empty">
                        <h2>"No repository yet"</h2>
                        <p>"Add a project whose folder is a Git repository to see its pull requests here."</p>
                    </div>
                </Show>
            </div>
        </div>
    }
}

#[component]
fn OfProject(id: ProjectId, name: String) -> impl IntoView {
    let app = use_app();
    let found = RwSignal::new(None::<Result<Vec<PrSummary>, RpcError>>);
    let id = StoredValue::new(id);
    let load = move || {
        found.set(None);
        let reply = app.net.call(PrSearch {
            project_id: id.get_value(),
            query: String::new(),
            limit: MOST,
        });
        spawn_local(async move {
            let reply = reply.await;
            found.try_set(Some(reply));
        });
    };
    let live = Memo::new(move |_| app.net.status.get() == Connection::Live);
    Effect::new(move || {
        if live.get() && !matches!(found.get_untracked(), Some(Ok(_))) {
            load();
        }
    });
    let list = move |found: Found| match found {
        None => view! { <Skeleton height="2.5rem"/> }.into_any(),
        Some(Err(error)) => view! {
            <p class="note-error" role="alert">{error.message}</p>
            <div><Button size=Size::Sm on:click=move |_| load()>"Try again"</Button></div>
        }
        .into_any(),
        Some(Ok(list)) if list.is_empty() => {
            view! { <p class="note">"No open pull request."</p> }.into_any()
        }
        Some(Ok(list)) => view! {
            <ul class="pr-list">{list.into_iter().map(line).collect_view()}</ul>
        }
        .into_any(),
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

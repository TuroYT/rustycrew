//! The card with what surrounds a conversation: where it works, its branch and its changes.
//! `layout` floats it over the conversation. Styles: `styles/details.css`.

use crate::app::use_app;
use crate::panel::git::GitActions;
use crate::panel::{self, Surface};
use crate::prefs::DetailsItem;
use crate::ui::{Glyph, Icon, PrMark, ScrollFade};
use leptos::prelude::*;
use rustycrew_proto::{ThreadId, WorkspaceKind};

/// The blocks the user keeps on this card, in their order: `PrefsData::details`.
#[component]
pub fn ThreadDetails(
    /// A new instance is mounted for each thread.
    thread_id: ThreadId,
) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(thread_id);
    let items = app.prefs.memo(|prefs| {
        let mut items = prefs.details();
        items.retain(|item| prefs.shows_detail(*item));
        items
    });
    let block = move |item: DetailsItem| match item {
        DetailsItem::Workspace => view! { <Workspace id/> }.into_any(),
        DetailsItem::Branch => view! { <Branch id/> }.into_any(),
        DetailsItem::GitActions => id.with_value(|id| {
            view! { <section><GitActions thread_id=id.clone()/></section> }.into_any()
        }),
        DetailsItem::Changes => view! { <Changes id/> }.into_any(),
        _ => ().into_any(),
    };
    view! {
        <section class="details-card surface-glass" aria-label="Thread details">
            <ScrollFade>
                <For each=move || items.get() key=|item| *item let:item>{block(item)}</For>
            </ScrollFade>
        </section>
    }
}

#[component]
fn Workspace(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let workspace = Memo::new(move |_| {
        let thread = id.with_value(|id| app.shell.thread(id))?;
        Some((thread.workspace.kind, thread.workspace.path))
    });
    move || {
        workspace.get().map(|(kind, path)| {
            let (icon, label) = match kind {
                WorkspaceKind::Local => (Icon::Folder, "Local checkout"),
                WorkspaceKind::Worktree => (Icon::FolderGit, "Worktree"),
            };
            view! {
                <section>
                    <div class="details-row" data-tip=path data-tip-code="">
                        <Glyph icon/><span class="truncate">{label}</span>
                    </div>
                </section>
            }
        })
    }
}

#[component]
fn Branch(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let branch = Memo::new(move |_| {
        let thread = id.with_value(|id| app.shell.thread(id))?;
        Some((thread.workspace.branch?, thread.pull_request))
    });
    move || {
        branch.get().map(|(branch, request)| {
            let name = branch.clone();
            let request = request.map(|request| {
                let number = request.number;
                view! {
                    <button
                        type="button" class="details-row"
                        on:click=move |_| panel::open(app, Surface::PullRequest(number))
                    >
                        <PrMark state=request.state/>
                        <span class="truncate" dir="auto">{request.title}</span>
                        <span class="details-end">{format!("#{number}")}</span>
                    </button>
                }
            });
            view! {
                <section>
                    <button
                        type="button" class="details-row" data-tip="Copy the branch name"
                        on:click=move |_| crate::ui::copy(app, name.clone(), "Branch name")
                    >
                        <Glyph icon=Icon::GitBranch/><span class="truncate">{branch}</span>
                    </button>
                    {request}
                </section>
            }
        })
    }
}

#[component]
fn Changes(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let is_git = Memo::new(move |_| {
        let project = id
            .with_value(|id| app.shell.thread(id))
            .map(|t| t.project_id);
        project
            .and_then(|id| app.shell.project(&id))
            .is_some_and(|p| p.is_git)
    });
    view! {
        <Show when=move || is_git.get()>
            <section>
                <button
                    type="button" class="details-row"
                    on:click=move |_| panel::open(app, Surface::DIFF)
                >
                    <Glyph icon=Icon::FileDiff/><span class="truncate">"Changes"</span>
                </button>
            </section>
        </Show>
    }
}

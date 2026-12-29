//! The card of a thread that has not started: the same rows, where a thread shows what it has
//! and this one asks what it will have.

use super::workspace::{OpenIn, Scripts};
use super::{choices, units};
use crate::app::use_app;
use crate::composer::BranchButton;
use crate::composer::strip::Setup;
use crate::prefs::DetailsItem;
use crate::ui::{Align, Glyph, Icon, MenuButton};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{FolderRef, Project};

/// The blocks that mean something before the first message.
fn has_a_say(item: DetailsItem) -> bool {
    matches!(
        item,
        DetailsItem::Workspace | DetailsItem::OpenIn | DetailsItem::Scripts | DetailsItem::Branch
    )
}

#[component]
pub fn SetupDetails(setup: Setup) -> impl IntoView {
    let app = use_app();
    let units = app.prefs.memo(|prefs| {
        let mut items = prefs.details();
        items.retain(|item| has_a_say(*item) && prefs.shows_detail(*item));
        units(&items)
    });
    let block = move |item: DetailsItem| {
        view! { <div class="details-block"><div class="details-content"><Block item setup/></div></div> }
    };
    view! {
        <Show when=move || !units.with(Vec::is_empty)>
            <section
                class="details-card" aria-label=t!("Thread details", "Détails du fil")
                on:contextmenu=move |event| app.ui.context_menu(&event, choices(app))
            >
                <For each=move || units.get() key=Clone::clone let:unit>
                    <div class="details-unit">{unit.into_iter().map(block).collect_view()}</div>
                </For>
                <p class="details-none">{t!("Nothing to choose for this thread.", "Rien à choisir pour ce fil.")}</p>
            </section>
        </Show>
    }
}

#[component]
fn Block(item: DetailsItem, setup: Setup) -> impl IntoView {
    let has_project = !untrack(|| setup.is_scratch());
    match item {
        DetailsItem::Workspace | DetailsItem::Scripts if !has_project => ().into_any(),
        DetailsItem::Workspace => view! { <Workspace setup/> }.into_any(),
        DetailsItem::OpenIn => {
            let folder = Memo::new(move |_| {
                setup
                    .project
                    .with(|project| project.as_ref().map(folder_of))
            });
            (move || {
                let folder = folder.get()?;
                Some(view! { <OpenIn folder=Signal::stored(folder)/> })
            })
            .into_any()
        }
        DetailsItem::Scripts => view! { <Scripts project=setup.project/> }.into_any(),
        DetailsItem::Branch => view! { <Branch setup/> }.into_any(),
        _ => ().into_any(),
    }
}

fn folder_of(project: &Project) -> FolderRef {
    FolderRef::Project(project.id.clone())
}

#[component]
fn Workspace(setup: Setup) -> impl IntoView {
    let app = use_app();
    let is_git = Memo::new(move |_| setup.is_git());
    let face = move || {
        view! {
            <Glyph icon=Signal::derive(move || setup.workspace_icon())/>
            <span class="truncate">{move || setup.workspace_label()}</span>
        }
    };
    view! {
        <Show when=move || is_git.get() fallback=move || view! { <div class="details-row">{face()}</div> }>
            <MenuButton
                label=t!("Workspace", "Espace de travail") class="details-row" align=Align::End
                entries=move || setup.workspaces() disabled=Signal::derive(move || !app.shell.full_access())
            >
                {face()}<span class="details-open"><Glyph icon=Icon::ChevronDown/></span>
            </MenuButton>
        </Show>
    }
}

#[component]
fn Branch(setup: Setup) -> impl IntoView {
    let app = use_app();
    let is_git = Memo::new(move |_| setup.is_git());
    view! {
        <Show when=move || is_git.get()>
            <BranchButton
                project=setup.project_id() current=setup.branch() note=setup.branch_note()
                on_pick=setup.pick_branch() on_create=None from_remote=Some(setup.from_remote)
                disabled=Signal::derive(move || !app.shell.full_access()) row=true
            />
        </Show>
    }
}

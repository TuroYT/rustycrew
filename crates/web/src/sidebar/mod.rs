//! The list of threads, and the way to everything else.

mod details;
mod drafts;
mod drag;
mod filter;
mod folder;
mod footer;
pub mod icon;
mod jumps;
mod list;
pub mod machine;
mod motion;
pub mod project_actions;
mod rename;
mod row;
pub mod search;
pub mod snooze;
pub mod state;
pub mod status;
mod undo;

pub use folder::toggle_pinned as toggle_project_pinned;
pub use state::SidebarState;
pub use undo::Done;

use crate::app::{App, use_app};
use crate::router::Route;
use crate::ui::{Glyph, Icon, Kind, Overlay, Size, button_classes};
use leptos::prelude::*;
use rustycrew_i18n::{common, tf};
use rustycrew_proto::{PRODUCT, ProjectId};
use search::{RecentSearches, Results, Search, SearchField};

/// Begins a thread: in the only project the sidebar lists, else in the one the user picks.
pub fn new_thread(app: App) {
    let only = untrack(|| {
        let filter = app.sidebar.filter.get();
        app.shell.projects.with(|projects| {
            let mut listed = projects
                .iter()
                .filter(|project| filter.is_empty() || filter.contains(&project.id));
            match (listed.next(), listed.next()) {
                (Some(one), None) => Ok(Some(one.id.clone())),
                (None, _) => Ok(None),
                _ => Err(()),
            }
        })
    });
    match only {
        Ok(project) => app.router.go(Route::New { project }),
        Err(()) => app.ui.show(Overlay::NewThread),
    }
}

/// Begins a thread in the project on screen, or the last one used.
pub fn new_thread_here(app: App) {
    let project: Option<ProjectId> = untrack(|| app.current_project())
        .or_else(|| app.prefs.with_untracked(|prefs| prefs.last_project.clone()));
    app.router.go(Route::New { project });
}

#[component]
pub fn Sidebar() -> impl IntoView {
    let app = use_app();
    let search = Search::new(app);
    app.commands.on("sidebar.filter", move || search.focus());
    jumps::follow(app);
    crate::layout::on_escape(
        move || app.sidebar.selected.with(|selected| !selected.is_empty()),
        move || app.sidebar.clear_selection(),
    );
    let no_project = Memo::new(move |_| {
        app.shell.projects.with(Vec::is_empty) && app.shell.scratch.with(Option::is_none)
    });
    let tip = move || {
        let keys = |id| {
            let keys = app.commands.shortcut(id);
            keys.map(|keys| format!(" ({keys})")).unwrap_or_default()
        };
        let (new, here) = (keys("thread.new"), keys("thread.new_here"));
        tf!(
            "New thread{new}\nIn the current project: Shift+click{here}",
            "Nouveau fil{new}\nDans le projet actuel : Maj+clic{here}"
        )
    };
    let fleet = crate::fleet::get();
    let others = Memo::new(move |_| fleet.is_some_and(|fleet| fleet.has_others()));
    let wants_all = app.prefs.memo(|prefs| prefs.all_machines);
    let all = Memo::new(move |_| others.get() && wants_all.get());
    view! {
        <div class="sidebar">
            <header class="sidebar-top">
                {match (crate::phone::get(), crate::remote::get()) {
                    (Some(phone), _) => view! { <crate::phone::Switcher phone/> }.into_any(),
                    (None, Some(remote)) => view! { <crate::remote::Switcher remote/> }.into_any(),
                    (None, None) => view! {
                        <a class="brand" href=move || app.router.href(Route::New { project: None })>
                            <img src=crate::router::file("icon.svg") alt="" width="16" height="16"/>
                            <span>{PRODUCT}</span>
                        </a>
                    }.into_any(),
                }}
            </header>
            <div class="sidebar-tools">
                <SearchField search/>
                // The projects are those of this machine.
                <Show when=move || !all.get()><filter::FilterButton/></Show>
                <Show when=move || app.shell.full_access()>
                    <button
                        type="button" class=format!("{} button-icon", button_classes(Kind::Ghost, Size::Sm))
                        aria-label=common::NEW_THREAD.get() data-tip=tip disabled=no_project
                        on:click=move |event| {
                            if event.shift_key() {
                                new_thread_here(app);
                            } else {
                                new_thread(app);
                            }
                        }
                    >
                        <Glyph icon=Icon::SquarePen/>
                    </button>
                </Show>
            </div>
            <Show when=move || !all.get()><filter::ScopeChip/></Show>
            <RecentSearches search/>
            {move || fleet.filter(|_| others.get()).map(|fleet| view! { <crate::fleet::Scope fleet/> })}
            {move || if search.on.get() {
                view! { <Results search/> }.into_any()
            } else if let Some(fleet) = fleet.filter(|_| all.get()) {
                view! { <crate::fleet::All fleet/> }.into_any()
            } else {
                view! { <list::List/> }.into_any()
            }}
            <footer::Footer/>
        </div>
    }
}

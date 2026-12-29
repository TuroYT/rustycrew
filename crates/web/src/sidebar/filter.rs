//! Which projects the sidebar lists.

use super::folder::toggle_pinned;
use super::icon::ProjectIcon;
use super::search::marked;
use crate::app::{App, use_app};
use crate::fuzzy;
use crate::palette::cursor::Cursor;
use crate::thread_actions::open_project_settings;
use crate::ui::float::Align;
use crate::ui::{Glyph, Icon, Kind, Overlay, Popover, Size, button_classes};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{Project, ProjectId};
use std::collections::BTreeSet;

/// The projects chosen, in the order of the list.
fn chosen(app: App) -> Vec<Project> {
    let filter = app.sidebar.filter.get();
    app.shell.projects.with(|projects| {
        let chosen = projects
            .iter()
            .filter(|project| filter.contains(&project.id));
        chosen.cloned().collect()
    })
}

fn names(projects: &[Project]) -> String {
    let names: Vec<&str> = projects
        .iter()
        .map(|project| project.name.as_str())
        .collect();
    names.join(", ")
}

fn show_all(app: App) {
    app.prefs
        .update(|prefs| prefs.project_filter = BTreeSet::new());
}

/// Lists one project alone, or adds it to the others and takes it out again.
fn choose(filter: &BTreeSet<ProjectId>, id: &ProjectId, several: bool) -> BTreeSet<ProjectId> {
    if !several {
        return BTreeSet::from([id.clone()]);
    }
    let mut filter = filter.clone();
    if !filter.remove(id) {
        filter.insert(id.clone());
    }
    filter
}

#[component]
pub fn FilterButton() -> impl IntoView {
    let app = use_app();
    let projects = Memo::new(move |_| chosen(app));
    let label = Signal::derive(move || {
        projects.with(|projects| match projects.as_slice() {
            [] => t!("Projects", "Projets").to_owned(),
            projects => t!(
                format!("Projects: {}", names(projects)),
                format!("Projets : {}", names(projects))
            ),
        })
    });
    let icons = move || {
        projects.with(|projects| match projects.as_slice() {
            [] => view! { <Glyph icon=Icon::ListFilter/> }.into_any(),
            [one] => view! { <ProjectIcon id=one.id.clone()/> }.into_any(),
            [first, second, ..] => view! {
                <span class="icon-pair">
                    <ProjectIcon id=first.id.clone()/>
                    <ProjectIcon id=second.id.clone()/>
                </span>
            }
            .into_any(),
        })
    };
    view! {
        <span class="filter-button" data-tip=label>
            <Popover
                label align=Align::End
                class=format!("{} button-icon", button_classes(Kind::Ghost, Size::Sm))
                content=|close| view! { <FilterMenu close/> }.into_any()
            >
                {icons}
            </Popover>
        </span>
    }
}

/// Names the projects of the filter under the tools, and takes it off.
#[component]
pub fn ScopeChip() -> impl IntoView {
    let app = use_app();
    let projects = Memo::new(move |_| chosen(app));
    view! {
        <Show when=move || projects.with(|projects| !projects.is_empty())>
            <div class="scope">
                <button
                    type="button" class=format!("{} scope-chip", button_classes(Kind::Outline, Size::Xs))
                    data-tip=t!("Show all projects", "Afficher tous les projets")
                    aria-label=move || {
                        let chosen = projects.with(|p| names(p));
                        t!(
                            format!("Show all projects, not only {chosen}"),
                            format!("Afficher tous les projets, pas seulement {chosen}")
                        )
                    }
                    on:click=move |_| show_all(app)
                >
                    <Glyph icon=Icon::ListFilter/>
                    <span class="truncate" dir="auto">{move || projects.with(|p| names(p))}</span>
                    <Glyph icon=Icon::X/>
                </button>
            </div>
        </Show>
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Add,
    /// Past sessions of any project.
    Import,
    All,
    /// With the letters that matched, and its folder when another has the same name.
    Project(Box<Project>, Vec<usize>, Option<String>),
}

fn entries(projects: &[Project], query: &str, can_add: bool) -> Vec<Entry> {
    let mut entries = Vec::new();
    if query.trim().is_empty() {
        entries.extend(
            can_add
                .then_some([Entry::Add, Entry::Import])
                .into_iter()
                .flatten(),
        );
        entries.extend((!projects.is_empty()).then_some(Entry::All));
    }
    let twins = |name: &str| {
        projects
            .iter()
            .filter(|project| project.name == name)
            .count()
            > 1
    };
    let found = fuzzy::rank(query, projects, |project| project.name.clone());
    entries.extend(found.into_iter().map(|(project, found)| {
        let path = twins(&project.name).then(|| project.path.clone());
        Entry::Project(Box::new(project.clone()), found.chars, path)
    }));
    entries
}

#[component]
fn FilterMenu(close: Callback<()>) -> impl IntoView {
    let app = use_app();
    let query = RwSignal::new(String::new());
    let shown = Memo::new(move |_| {
        let can_add = app.shell.full_access();
        app.shell
            .projects
            .with(|projects| query.with(|query| entries(projects, query, can_add)))
    });
    let cursor = Cursor::new(Signal::derive(move || shown.with(Vec::len)));
    Effect::new(move || {
        query.track();
        cursor.go(0);
    });
    let run = move |at: usize, several: bool| match shown
        .with_untracked(|shown| shown.get(at).cloned())
    {
        Some(Entry::Add) => {
            close.run(());
            app.ui.show(Overlay::AddProject);
        }
        Some(Entry::Import) => {
            close.run(());
            app.ui.show(Overlay::PastSessions(None));
        }
        Some(Entry::All) => {
            show_all(app);
            close.run(());
        }
        Some(Entry::Project(project, ..)) => {
            app.prefs.update(|prefs| {
                prefs.project_filter = choose(&prefs.project_filter, &project.id, several);
            });
            if !several {
                close.run(());
            }
        }
        None => {}
    };
    let rows = move || {
        let rows = shown.get().into_iter().enumerate();
        rows.map(|(at, entry)| {
            let checked = match &entry {
                Entry::Add | Entry::Import => None,
                Entry::All => Some(app.sidebar.filter.with(BTreeSet::is_empty)),
                Entry::Project(project, ..) => Some(
                    app.sidebar
                        .filter
                        .with(|filter| filter.contains(&project.id)),
                ),
            };
            let content = match entry {
                Entry::Add => {
                    view! { <Glyph icon=Icon::FolderPlus/><span>{t!("Add project", "Ajouter un projet")}</span> }.into_any()
                }
                Entry::Import => view! {
                    <Glyph icon=Icon::History/><span>{t!("Import past sessions…", "Importer d’anciennes sessions…")}</span>
                }
                .into_any(),
                Entry::All => view! {
                    <span class="filter-icon" class:chosen=checked == Some(true)>
                        <Glyph icon=Icon::Folder/><Tick/>
                    </span>
                    <span>{t!("All projects", "Tous les projets")}</span>
                }
                .into_any(),
                Entry::Project(project, chars, path) => view! {
                    <ProjectEntry project=*project chars path chosen=checked == Some(true) close/>
                }
                .into_any(),
            };
            view! {
                <div
                    class="filter-row" role="option" id=cursor.row_id(at)
                    class:current=move || cursor.is_at(at)
                    aria-selected=if checked == Some(true) { "true" } else { "false" }
                    on:pointermove=move |_| cursor.go(at)
                    on:click=move |event| run(at, event.shift_key())
                >
                    {content}
                </div>
            }
        })
        .collect_view()
    };
    view! {
        <div class="filter-menu">
            <div class="filter-search">
                <Glyph icon=Icon::Search/>
                <input
                    type="text" autofocus=true placeholder=t!("Search projects...", "Rechercher un projet…")
                    aria-label=t!("Search projects", "Rechercher un projet") autocomplete="off" spellcheck="false"
                    role="combobox" aria-expanded="true" aria-controls=cursor.list_id()
                    aria-activedescendant=move || cursor.active()
                    bind:value=query
                    on:keydown=move |event| {
                        if event.key() == "Enter" && !event.is_composing() {
                            event.prevent_default();
                            run(cursor.get_untracked(), event.shift_key());
                        } else {
                            cursor.on_key(&event);
                        }
                    }
                />
            </div>
            <div
                class="filter-list" role="listbox" id=cursor.list_id()
                aria-label=t!("Projects", "Projets") aria-multiselectable="true"
            >
                {rows}
            </div>
            <Show when=move || shown.with(Vec::is_empty)>
                <p class="filter-none">{t!("No matching projects.", "Aucun projet ne correspond.")}</p>
            </Show>
        </div>
    }
}

#[component]
fn Tick() -> impl IntoView {
    view! { <span class="filter-tick"><Glyph icon=Icon::Check/></span> }
}

#[component]
fn ProjectEntry(
    project: Project,
    chars: Vec<usize>,
    path: Option<String>,
    chosen: bool,
    close: Callback<()>,
) -> impl IntoView {
    let app = use_app();
    let name = marked(&project.name, &chars);
    let pinned = project.pinned;
    let pin = if pinned {
        t!("Unpin project", "Désépingler le projet")
    } else {
        t!("Pin project", "Épingler le projet")
    };
    let id = project.id.clone();
    let of = StoredValue::new(id.clone());
    let settings = move || {
        close.run(());
        open_project_settings(app);
    };
    view! {
        <span
            class="filter-icon" class:chosen=chosen
            on:contextmenu=move |event| {
                event.prevent_default();
                settings();
            }
        >
            <ProjectIcon id/><Tick/>
        </span>
        <span class="filter-name">
            <span class="truncate" dir="auto">{name}</span>
            {path.map(|path| view! { <span class="filter-path truncate" dir="auto">{path}</span> })}
        </span>
        <span class="filter-actions" class:kept=pinned>
            <Show when=move || app.shell.full_access()>
                <button
                    type="button" class="corner-button" class:kept=pinned tabindex="-1"
                    aria-label=pin data-tip=pin
                    on:click={
                        let project = project.clone();
                        move |event| {
                            event.stop_propagation();
                            toggle_pinned(app, &project);
                        }
                    }
                >
                    <Glyph icon=if pinned { Icon::PinOff } else { Icon::Pin }/>
                </button>
            </Show>
            <Show when=move || app.shell.full_access()>
                <button
                    type="button" class="corner-button" tabindex="-1"
                    aria-label=t!("Import past sessions", "Importer d’anciennes sessions")
                    data-tip=t!("Import past sessions", "Importer d’anciennes sessions")
                    on:click=move |event| {
                        event.stop_propagation();
                        close.run(());
                        app.ui.show(Overlay::PastSessions(Some(of.get_value())));
                    }
                >
                    <Glyph icon=Icon::History/>
                </button>
            </Show>
            <button
                type="button" class="corner-button" tabindex="-1"
                aria-label=t!("Project settings", "Réglages du projet")
                data-tip=t!("Project settings", "Réglages du projet")
                on:click=move |event| {
                    event.stop_propagation();
                    settings();
                }
            >
                <Glyph icon=Icon::Settings/>
            </button>
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::project;

    #[test]
    fn a_click_chooses_one_and_shift_adds_or_takes_out() {
        let of = |ids: &[&str]| ids.iter().map(|id| ProjectId::from(*id)).collect();
        assert_eq!(choose(&of(&[]), &"a".into(), false), of(&["a"]));
        assert_eq!(choose(&of(&["a", "b"]), &"c".into(), false), of(&["c"]));
        assert_eq!(choose(&of(&["a"]), &"c".into(), true), of(&["a", "c"]));
        assert_eq!(choose(&of(&["a"]), &"a".into(), true), of(&[]));
    }

    #[test]
    fn folders_tell_projects_of_the_same_name_apart() {
        let mut all = [project("a", 1), project("b", 2), project("c", 3)];
        all[0].name = "Shop".into();
        all[1].name = "Shop".into();
        all[2].name = "Site".into();
        let shown = entries(&all, "", true);
        assert_eq!(shown[..3], [Entry::Add, Entry::Import, Entry::All]);
        let paths = |entries: &[Entry]| -> Vec<bool> {
            let projects = entries.iter().filter_map(|entry| match entry {
                Entry::Project(_, _, path) => Some(path.is_some()),
                _ => None,
            });
            projects.collect()
        };
        assert_eq!(paths(&shown), [true, true, false]);
        assert_eq!(entries(&all, "site", true).len(), 1);
        assert!(entries(&all, "zzz", true).is_empty());
        assert_eq!(entries(&[], "", false), []);
    }
}

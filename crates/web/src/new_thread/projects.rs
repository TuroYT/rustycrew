//! The project in the headline, and the list it opens.

use crate::app::use_app;
use crate::sidebar::icon::ProjectIcon;
use crate::sidebar::toggle_project_pinned;
use crate::ui::float::{Align, Side};
use crate::ui::{Glyph, Icon, Overlay, Popover, unique};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{Project, ProjectId};

/// The projects in the order the list shows them: the one in use, the pinned ones, then the
/// others as in the sidebar.
pub(super) fn ordered(projects: &[Project], current: Option<&ProjectId>) -> Vec<ProjectId> {
    let mut sorted: Vec<&Project> = projects.iter().collect();
    sorted.sort_by_key(|project| {
        (
            Some(&project.id) != current,
            !project.pinned,
            project.position,
        )
    });
    sorted
        .into_iter()
        .map(|project| project.id.clone())
        .collect()
}

pub(super) fn matches(project: &Project, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || project.name.to_lowercase().contains(&query)
        || project.path.to_lowercase().contains(&query)
}

/// The rows under the projects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Extra {
    NoProject,
    Add,
}

/// A search keeps "No project" as long as it can mean it, and never adds one.
fn extras(query: &str) -> Vec<Extra> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        vec![Extra::NoProject, Extra::Add]
    } else if [
        // not translated
        "no project",
        // not translated
        "without a project",
        t!("no project", "aucun projet"),
        t!("without a project", "sans projet"),
    ]
    .iter()
    .any(|words| words.contains(&query))
    {
        vec![Extra::NoProject]
    } else {
        Vec::new()
    }
}

#[component]
pub fn ProjectPicker(
    project: Memo<Option<Project>>,
    on_pick: Callback<ProjectId>,
    /// Starts without a project.
    on_none: Callback<()>,
    /// Ends the sentence. It never goes to a line of its own.
    #[prop(optional)]
    after: &'static str,
) -> impl IntoView {
    let name = move || {
        project
            .with(|project| project.as_ref().map(|project| project.name.clone()))
            .unwrap_or_else(|| t!("Choose a project", "Choisir un projet").to_owned())
    };
    // The folder of threads without a project says nothing to anybody.
    let path = move || {
        project.with(|project| {
            let project = project.as_ref().filter(|project| !project.scratch)?;
            Some(project.path.clone())
        })
    };
    view! {
        <Popover
            label=Signal::derive(move || t!(format!("Project: {}", name()), format!("Projet : {}", name())))
            class="hero-project" panel="project-picker" side=Side::Below align=Align::Start
            tip=Signal::derive(path)
            content=move |close| view! { <ProjectList project on_pick on_none close/> }.into_any()
        >
            <span dir="auto">{name}</span>{after}
        </Popover>
    }
}

#[component]
fn ProjectList(
    project: Memo<Option<Project>>,
    on_pick: Callback<ProjectId>,
    on_none: Callback<()>,
    close: Callback<()>,
) -> impl IntoView {
    let app = use_app();
    let current = project.with_untracked(|project| project.as_ref().map(|p| p.id.clone()));
    // Pinning a row leaves it where it is until the list opens again.
    let order = StoredValue::new(
        app.shell
            .projects
            .with_untracked(|projects| ordered(projects, current.as_ref())),
    );
    let query = RwSignal::new(String::new());
    let at = RwSignal::new(0usize);
    let list = format!("projects-{}", unique());
    let shown = Memo::new(move |_| {
        app.shell.projects.with(|projects| {
            query.with(|query| {
                order.with_value(|order| {
                    let known = order
                        .iter()
                        .filter_map(|id| projects.iter().find(|project| project.id == *id));
                    known
                        .filter(|project| matches(project, query))
                        .cloned()
                        .collect::<Vec<_>>()
                })
            })
        })
    });
    let is_scratch = project.with_untracked(|p| p.as_ref().is_some_and(|p| p.scratch));
    let numbered = move || shown.get().into_iter().enumerate().collect::<Vec<_>>();
    let extras = Memo::new(move |_| query.with(|query| extras(query)));
    let count = move || shown.with(Vec::len) + extras.with(Vec::len);
    let run = move |extra: Extra| {
        close.run(());
        match extra {
            Extra::NoProject if is_scratch => {}
            Extra::NoProject => on_none.run(()),
            Extra::Add => app.ui.show(Overlay::AddProject),
        }
    };
    let choose = move |row: usize| {
        let projects = shown.with_untracked(Vec::len);
        if let Some(id) = shown.with_untracked(|shown| shown.get(row).map(|p| p.id.clone())) {
            close.run(());
            on_pick.run(id);
        } else if let Some(extra) = extras.with_untracked(|all| all.get(row - projects).copied()) {
            run(extra);
        }
    };
    let step = move |by: isize| {
        let count = untrack(count).max(1) as isize;
        at.update(|at| *at = (*at as isize + by).rem_euclid(count) as usize);
        let row = format!(".project-rows [data-at='{}']", at.get_untracked());
        if let Ok(Some(row)) = document().query_selector(&row) {
            crate::ui::scroll_to(&row);
        }
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        match event.key().as_str() {
            _ if event.is_composing() => return,
            "ArrowDown" => step(1),
            "ArrowUp" => step(-1),
            "Enter" => choose(at.get_untracked()),
            _ => return,
        }
        event.prevent_default();
    };
    let row_id = {
        let list = list.clone();
        move |at: usize| format!("{list}-{at}")
    };
    let active = {
        let row_id = row_id.clone();
        move || (count() > 0).then(|| row_id(at.get()))
    };
    let extra_id = row_id.clone();
    let more = move || {
        let first = shown.with(Vec::len);
        let extras = extras.get().into_iter().enumerate();
        extras
            .map(|(at, extra)| (first + at, extra))
            .collect::<Vec<_>>()
    };
    view! {
        <input
            class="picker-search" type="text" role="combobox" aria-expanded="true" autofocus
            aria-label={t!("Search projects", "Rechercher un projet")} placeholder={t!("Search projects...", "Rechercher un projet…")} autocomplete="off"
            spellcheck="false" aria-controls=list.clone() aria-activedescendant=active
            prop:value=query
            on:input=move |event| {
                query.set(event_target_value(&event));
                at.set(0);
            }
            on:keydown=on_key
        />
        <div class="project-rows" id=list role="listbox" aria-label={t!("Projects", "Projets")}>
            <For
                each=numbered
                key=|(row, project)| (*row, project.id.clone(), project.pinned)
                let:item
            >
                <ProjectRow
                    id=row_id(item.0) row=item.0 at project=item.1 current=current.clone()
                    on_choose=Callback::new(choose)
                />
            </For>
            <Show when=move || shown.with(Vec::is_empty) && extras.with(Vec::is_empty)>
                <p class="picker-empty" role="status">{t!("No matching projects.", "Aucun projet trouvé.")}</p>
            </Show>
            <For each=more key=|item| *item let:item>
                {
                    let (row, extra) = item;
                    let is_on = is_scratch && extra == Extra::NoProject;
                    let (icon, words) = match extra {
                        Extra::NoProject => (Icon::MessageSquareDashed, t!("No project", "Aucun projet")),
                        Extra::Add => (Icon::FolderPlus, t!("Add project", "Ajouter un projet")),
                    };
                    view! {
                        <div
                            class="menu-item" role="option" id=extra_id(row) data-at=row.to_string()
                            aria-selected=if is_on { "true" } else { "false" }
                            class:current=move || at.get() == row
                            on:pointermove=move |_| at.set(row)
                            on:click=move |_| run(extra)
                        >
                            <Glyph icon/>
                            {words}
                            {is_on.then(|| view! {
                                <span class="model-check project-on"><Glyph icon=Icon::Check/></span>
                            })}
                        </div>
                    }
                }
            </For>
        </div>
    }
}

#[component]
fn ProjectRow(
    id: String,
    row: usize,
    at: RwSignal<usize>,
    project: Project,
    current: Option<ProjectId>,
    on_choose: Callback<usize>,
) -> impl IntoView {
    let app = use_app();
    let selected = current.as_ref() == Some(&project.id);
    let pinned = project.pinned;
    let words = if pinned {
        t!("Unpin project", "Désépingler le projet")
    } else {
        t!("Pin project", "Épingler le projet")
    };
    let (name, path, icon) = (
        project.name.clone(),
        project.path.clone(),
        project.id.clone(),
    );
    view! {
        <div
            class="menu-item project-row" role="option" id=id data-at=row.to_string()
            aria-selected=if selected { "true" } else { "false" }
            class:current=move || at.get() == row
            on:pointermove=move |_| at.set(row)
            on:click=move |_| on_choose.run(row)
        >
            <ProjectIcon id=icon/>
            <span class="project-words">
                <span class="truncate" dir="auto">{name}</span>
                <small class="truncate" dir="ltr">{path}</small>
            </span>
            <button
                type="button" class="project-pin" class:pinned=pinned aria-label=words data-tip=words
                on:click=move |event| {
                    event.stop_propagation();
                    toggle_project_pinned(app, &project);
                }
            >
                <Glyph icon=if pinned { Icon::PinOff } else { Icon::Pin }/>
            </button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, position: i64, pinned: bool) -> Project {
        Project {
            id: id.into(),
            name: format!("Été {id}"),
            path: format!("/code/{id}"),
            is_git: true,
            default_branch: None,
            missing: false,
            position,
            pinned,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            actions: Vec::new(),
            scratch: false,
            agent_browser: None,
        }
    }

    #[test]
    fn the_one_in_use_leads_then_the_pinned_ones() {
        let list = [
            project("a", 1, false),
            project("b", 2, true),
            project("c", 0, false),
            project("d", 3, false),
        ];
        let ids = |current: Option<&str>| -> Vec<String> {
            let current = current.map(ProjectId::from);
            ordered(&list, current.as_ref())
                .into_iter()
                .map(ProjectId::into_string)
                .collect()
        };
        assert_eq!(ids(Some("d")), ["d", "b", "c", "a"]);
        assert_eq!(ids(None), ["b", "c", "a", "d"]);
        assert!(ordered(&[], None).is_empty());
    }

    #[test]
    fn no_project_is_always_on_offer() {
        assert_eq!(extras("  "), [Extra::NoProject, Extra::Add]);
        assert_eq!(extras("No Pro"), [Extra::NoProject]);
        assert_eq!(extras("without"), [Extra::NoProject]);
        assert!(extras("ledger").is_empty());
    }

    #[test]
    fn a_project_is_found_by_its_name_or_its_folder() {
        let one = project("ledger", 0, false);
        for query in ["", "  ", "ÉTÉ", "ledg", "code/led"] {
            assert!(matches(&one, query), "{query}");
        }
        assert!(!matches(&one, "other"));
    }
}

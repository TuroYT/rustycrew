//! Folder mode: the active threads under their projects.

use super::drag::zone_name;
use super::icon::ProjectIcon;
use super::list::Boundary;
use super::rename::RenameField;
use super::row::ThreadRow;
use super::state::folder_rows;
use crate::app::{App, use_app};
use crate::prefs::ProjectOrder;
use crate::router::Route;
use crate::state::sidebar::{Dot, FOLDER_FIRST, Folder, Place};
use crate::thread_actions::open_project_settings;
use crate::ui::{Glyph, Icon, Mark, MarkState, MenuEntry, Overlay, Renaming, copy};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{ProjectReorder, ProjectUpdate};
use rustycrew_proto::{Project, ProjectId};

#[component]
pub fn Folders(dragging: Memo<bool>) -> impl IntoView {
    let app = use_app();
    let ids = Memo::new(move |_| {
        app.sidebar.folders.with(|folders| {
            let folders = folders.iter().flatten();
            folders.map(|folder| folder.id.clone()).collect::<Vec<_>>()
        })
    });
    view! {
        <section data-zone=zone_name(Place::Active) aria-label=t!("Projects", "Projets")>
            <Show when=move || dragging.get()>
                <Boundary name=t!("Active", "Actifs") place=Place::Active empty=false/>
            </Show>
            <ul>
                <For each=move || ids.get() key=Clone::clone let:id>
                    <FolderOf id/>
                </For>
            </ul>
        </section>
    }
}

#[component]
fn FolderOf(id: ProjectId) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(id);
    let project = Memo::new(move |_| id.with_value(|id| app.shell.project(id)));
    let name = Memo::new(move |_| {
        project.with(|p| p.as_ref().map(|p| p.name.clone()).unwrap_or_default())
    });
    let pinned = Memo::new(move |_| project.with(|p| p.as_ref().is_some_and(|p| p.pinned)));
    let missing = Memo::new(move |_| project.with(|p| p.as_ref().is_some_and(|p| p.missing)));
    let folder = Memo::new(move |_| {
        app.sidebar.folders.with(|folders| {
            let mut folders = folders.iter().flatten();
            folders
                .find(|folder| id.with_value(|id| *id == folder.id))
                .cloned()
        })
    });
    let open = app
        .prefs
        .memo(move |p| !id.with_value(|id| p.collapsed.contains(id)));
    let count = Memo::new(move |_| {
        folder.with(|folder| folder.as_ref().map_or(0, |folder| folder.threads.len()))
    });
    let shown = Memo::new(move |_| {
        let current = app.router.thread();
        let rows = |folder: &Folder| folder_rows(app, folder, current.as_ref());
        folder.with(|folder| folder.as_ref().map(rows).unwrap_or_default())
    });
    // Closed, it speaks for the threads it hides, else it counts them.
    let dot = Memo::new(move |_| {
        if open.get() {
            return None;
        }
        folder.with(|folder| {
            let threads = &folder.as_ref()?.threads;
            let threads = threads.iter().filter_map(|id| app.shell.thread(id));
            threads.filter_map(|thread| Dot::of(&thread)).min()
        })
    });
    let all = Memo::new(move |_| {
        app.sidebar
            .unfolded
            .with(|open| id.with_value(|id| open.contains(id)))
    });
    let renaming = Memo::new(move |_| {
        app.ui
            .renaming
            .with(|r| matches!(r, Some(Renaming::Project(p)) if id.with_value(|id| id == p)))
    });
    let toggle = move |_| {
        app.prefs.update(|prefs| {
            let id = id.get_value();
            if !prefs.collapsed.remove(&id) {
                prefs.collapsed.insert(id);
            }
        });
    };
    let more = move || {
        (open.get() && count.get() > FOLDER_FIRST).then(|| {
            if all.get() {
                t!("Show less", "Afficher moins").to_owned()
            } else {
                let hidden = count.get() - FOLDER_FIRST;
                t!(
                    format!("Show {hidden} more"),
                    format!("Afficher {hidden} de plus")
                )
            }
        })
    };
    let entries =
        move || project.with_untracked(|p| p.as_ref().map(|p| menu(app, p)).unwrap_or_default());
    let heading = move || {
        view! {
            <button
                type="button" class="folder-toggle" data-row=""
                data-project=id.get_value().into_string()
                aria-expanded=move || if open.get() { "true" } else { "false" }
                on:click=toggle
            >
                <ProjectIcon id=id.get_value()/>
                <span class="folder-title truncate" dir="auto">{name}</span>
                <Show when=move || pinned.get()><Glyph icon=Icon::Pin/></Show>
                <Show when=move || missing.get()>
                    <span class="folder-missing" data-tip=t!("The folder is gone. Put it back, or remove the project in its settings.", "Le dossier a disparu. Remettez-le, ou retirez le projet dans ses réglages.")>
                        {t!("Missing", "Introuvable")}
                    </span>
                </Show>
                <span class="folder-end">
                    {move || dot.get().map(|dot| {
                        let (state, tone) = match dot {
                            Dot::NeedsYou => (MarkState::Waiting, "turn"),
                            Dot::Failed => (MarkState::Failed, "error"),
                            Dot::Limited => (MarkState::Limited, "warning"),
                            Dot::Done => (MarkState::Done, "success"),
                            Dot::Working => (MarkState::Working, "muted"),
                        };
                        view! {
                            <span class=format!("status-label {tone}")><Mark state/>{dot.text()}</span>
                        }
                    })}
                    <Show when=move || !open.get() && count.get() != 0 && dot.get().is_none()>
                        <span class="folder-count tabular">{count}</span>
                    </Show>
                    <Glyph icon=Icon::ChevronDown/>
                </span>
            </button>
            <Show when=move || app.shell.full_access()>
                <a
                    class="folder-new" draggable="false"
                    href=move || app.router.href(Route::New { project: Some(id.get_value()) })
                    aria-label=move || t!(format!("New thread in {}", name.get()), format!("Nouveau fil dans {}", name.get()))
                    data-tip=move || t!(format!("New thread in {}", name.get()), format!("Nouveau fil dans {}", name.get()))
                >
                    <Glyph icon=Icon::Plus/>
                </a>
            </Show>
        }
    };
    view! {
        <li class="folder" aria-label=name>
            <div
                class="folder-head"
                on:contextmenu=move |event| app.ui.context_menu(&event, entries())
            >
                {move || if renaming.get() {
                    let row = format!("[data-project='{}']", id.get_value());
                    let save = move |name: String| {
                        if let Some(project) = project.get_untracked() {
                            app.run(ProjectUpdate { project: Project { name, ..project } });
                        }
                    };
                    view! {
                        <RenameField
                            name=name.get_untracked() label=t!("Project name", "Nom du projet")
                            empty=t!("Project name cannot be empty", "Le nom du projet ne peut pas être vide") row on_rename=save
                        />
                    }.into_any()
                } else {
                    heading().into_any()
                }}
            </div>
            <ul class="thread-list">
                <For each=move || shown.get() key=Clone::clone let:id>
                    <ThreadRow id place=Place::Active in_folder=true/>
                </For>
            </ul>
            {move || more().map(|text| view! {
                <button
                    type="button" class="show-more"
                    on:click=move |_| app.sidebar.unfolded.update(|open| {
                        let id = id.get_value();
                        if !open.remove(&id) {
                            open.insert(id);
                        }
                    })
                >{text}</button>
            })}
            <Show when=move || open.get() && count.get() == 0>
                <p class="folder-empty">{t!("No threads yet", "Aucun fil pour l’instant")}</p>
            </Show>
        </li>
    }
}

/// The list with `id` moved by one place, or `None` when it is already at that end.
fn moved(ids: &[ProjectId], id: &ProjectId, step: isize) -> Option<Vec<ProjectId>> {
    let at = ids.iter().position(|other| other == id)?;
    let to = at.checked_add_signed(step).filter(|&to| to < ids.len())?;
    let mut ids = ids.to_vec();
    ids.swap(at, to);
    Some(ids)
}

/// Pins a project, or takes its pin off.
pub fn toggle_pinned(app: App, project: &Project) {
    let pinned = !project.pinned;
    let project = project.clone();
    app.run(ProjectUpdate {
        project: Project { pinned, ..project },
    });
}

fn menu(app: App, project: &Project) -> Vec<MenuEntry> {
    let id = project.id.clone();
    let path = project.path.clone();
    let copy_path = MenuEntry::item(t!("Copy path", "Copier le chemin"), move || {
        copy(app, path.clone(), t!("Path", "Chemin"))
    });
    if !untrack(|| app.shell.full_access()) {
        return vec![copy_path.into()];
    }
    let on_id = |label: &str, run: fn(App, ProjectId)| {
        let id = id.clone();
        MenuEntry::from(MenuEntry::item(label, move || run(app, id.clone())))
    };
    let mut entries = vec![
        on_id(t!("New thread", "Nouveau fil"), |app, id| {
            app.router.go(Route::New { project: Some(id) });
        }),
        on_id(t!("Open a terminal", "Ouvrir un terminal"), |app, id| {
            app.open_terminal(&id, None)
        }),
    ];
    if project.scratch {
        entries.extend([MenuEntry::Separator, copy_path.into()]);
        return entries;
    }
    for action in &project.actions {
        let (id, command) = (id.clone(), action.command.clone());
        let run = move || app.open_terminal(&id, Some(command.clone()));
        entries.push(
            MenuEntry::item(
                t!(
                    format!("Run {}", action.name),
                    format!("Lancer {}", action.name)
                ),
                run,
            )
            .into(),
        );
    }
    entries.push(MenuEntry::Separator);
    entries.push(copy_path.into());
    let pin = if project.pinned {
        t!("Unpin project", "Désépingler le projet")
    } else {
        t!("Pin project", "Épingler le projet")
    };
    let pinned = project.clone();
    entries.push(MenuEntry::item(pin, move || toggle_pinned(app, &pinned)).into());
    entries.push(on_id(t!("Rename…", "Renommer…"), |app, id| {
        app.ui.renaming.set(Some(Renaming::Project(id)));
    }));
    // The arrows only mean something when the order is the user's own.
    if app
        .prefs
        .with_untracked(|p| p.project_order == ProjectOrder::Manual)
    {
        let ids: Vec<ProjectId> = app
            .shell
            .projects
            .with_untracked(|list| list.iter().map(|p| p.id.clone()).collect());
        for (label, step) in [
            (t!("Move up", "Monter"), -1),
            (t!("Move down", "Descendre"), 1),
        ] {
            if let Some(ids) = moved(&ids, &id, step) {
                let reorder = move || app.run(ProjectReorder { ids: ids.clone() });
                entries.push(MenuEntry::item(label, reorder).into());
            }
        }
    }
    entries.push(MenuEntry::Separator);
    entries.push(on_id(
        t!("Import past sessions…", "Importer d’anciennes sessions…"),
        |app, id| {
            app.ui.show(Overlay::PastSessions(Some(id)));
        },
    ));
    entries.push(on_id(
        t!("Project actions…", "Actions du projet…"),
        |app, id| {
            app.ui.show(Overlay::ProjectActions(id));
        },
    ));
    entries.push(
        MenuEntry::item(t!("Project settings", "Réglages du projet"), move || {
            open_project_settings(app)
        })
        .into(),
    );
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_move_one_place_and_stop_at_the_ends() {
        let ids = ["a", "b", "c"].map(ProjectId::from);
        let expect = |list: [&str; 3]| Some(list.map(ProjectId::from).to_vec());
        assert_eq!(moved(&ids, &"b".into(), 1), expect(["a", "c", "b"]));
        assert_eq!(moved(&ids, &"b".into(), -1), expect(["b", "a", "c"]));
        assert_eq!(moved(&ids, &"a".into(), -1), None);
        assert_eq!(moved(&ids, &"c".into(), 1), None);
        assert_eq!(moved(&ids, &"x".into(), 1), None);
    }
}

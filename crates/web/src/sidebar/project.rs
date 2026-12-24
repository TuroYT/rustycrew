//! One project of the sidebar, with its threads.

use super::rename::RenameField;
use super::row::ThreadRow;
use crate::app::{App, use_app};
use crate::router::Route;
use crate::state::sidebar::{Mark, mark};
use crate::ui::{
    Choice, Glyph, Icon, MenuButton, MenuEntry, Overlay, Question, Renaming, StatusMark, copy,
};
use leptos::prelude::*;
use rustycrew_proto::rpc::{ProjectRemove, ProjectReorder, ProjectUpdate};
use rustycrew_proto::*;

#[component]
pub fn ProjectSection(
    id: ProjectId,
    /// While filtering, everything that matches is unfolded.
    filtering: Memo<bool>,
) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(id);
    let project = Memo::new(move |_| id.with_value(|id| app.shell.project(id)));
    let name = Memo::new(move |_| {
        project.with(|p| p.as_ref().map(|p| p.name.clone()).unwrap_or_default())
    });
    let missing = Memo::new(move |_| project.with(|p| p.as_ref().is_some_and(|p| p.missing)));
    let threads = move |settled: bool| {
        Memo::new(move |_| {
            app.groups.with(|groups| {
                let group = groups
                    .projects
                    .iter()
                    .find(|group| group.id == id.get_value());
                group
                    .map(|group| {
                        if settled {
                            &group.settled
                        } else {
                            &group.active
                        }
                    })
                    .cloned()
                    .unwrap_or_default()
            })
        })
    };
    let (active, settled) = (threads(false), threads(true));
    let open = app
        .prefs
        .memo(move |p| !id.with_value(|id| p.collapsed.contains(id)));
    let settled_open = app
        .prefs
        .memo(move |p| id.with_value(|id| p.settled_open.contains(id)));
    let open = Memo::new(move |_| filtering.get() || open.get());
    let settled_open = Memo::new(move |_| filtering.get() || settled_open.get());
    let renaming = Memo::new(move |_| {
        app.ui
            .renaming
            .with(|r| matches!(r, Some(Renaming::Project(p)) if *p == id.get_value()))
    });
    // Folded, the heading speaks for the threads it hides.
    let hidden_mark = Memo::new(move |_| {
        if open.get() {
            return Mark::Idle;
        }
        let marks: Vec<Mark> = active.with(|ids| {
            ids.iter()
                .filter_map(|id| app.shell.thread(id))
                .map(|t| mark(&t))
                .collect()
        });
        [Mark::Failed, Mark::Running, Mark::Unread]
            .into_iter()
            .find(|mark| marks.contains(mark))
            .unwrap_or(Mark::Idle)
    });
    let toggle = move |_| {
        app.prefs.update(|prefs| {
            let id = id.get_value();
            if !prefs.collapsed.remove(&id) {
                prefs.collapsed.insert(id);
            }
        });
    };
    let toggle_settled = move |_| {
        app.prefs.update(|prefs| {
            let id = id.get_value();
            if !prefs.settled_open.remove(&id) {
                prefs.settled_open.insert(id);
            }
        });
    };
    let entries =
        move || project.with_untracked(|p| p.as_ref().map(|p| menu(app, p)).unwrap_or_default());
    view! {
        <section class="section" aria-label=name>
            <div class="row row-heading">
                {move || if renaming.get() {
                    let row = format!("[data-project='{}']", id.get_value());
                    let save = move |name: String| {
                        if let Some(mut project) = project.get_untracked() {
                            project.name = name;
                            app.run(ProjectUpdate { project });
                        }
                    };
                    view! { <RenameField name=name.get_untracked() label="Project name" row on_rename=save/> }.into_any()
                } else {
                    view! {
                        <button
                            type="button" class="row-link" data-row=""
                            data-project=id.get_value().into_string()
                            aria-expanded=move || if open.get() { "true" } else { "false" }
                            on:click=toggle
                            on:contextmenu=move |event| app.ui.context_menu(&event, entries())
                        >
                            <span class="chevron"><Glyph icon=Icon::ChevronRight/></span>
                            <span class="row-title" dir="auto">{name}</span>
                            <Show when=move || hidden_mark.get() != Mark::Idle>
                                <StatusMark mark=hidden_mark/>
                            </Show>
                            <Show when=move || missing.get()>
                                <span class="row-warning" data-tip="The folder is gone from the server. Put it back, or remove the project.">
                                    "Folder missing"
                                </span>
                            </Show>
                        </button>
                        <Show when=move || app.shell.full_access()>
                            <a
                                class="icon-button row-new"
                                href=move || app.router.href(Route::New { project: Some(id.get_value()) })
                                aria-label=move || format!("New thread in {}", name.get())
                                data-tip="New thread here"
                                on:click=move |_| app.ui.nav_open.set(false)
                            >
                                <Glyph icon=Icon::Plus/>
                            </a>
                        </Show>
                        <MenuButton label=move || format!("Actions for {}", name.get()) class="icon-button row-more" entries>
                            <Glyph icon=Icon::Ellipsis/>
                        </MenuButton>
                    }.into_any()
                }}
            </div>
            <Show when=move || open.get()>
                <For each=move || active.get() key=Clone::clone let:id>
                    <ThreadRow id/>
                </For>
                <Show when=move || active.with(Vec::is_empty) && settled.with(Vec::is_empty)>
                    <p class="section-empty">"No threads yet"</p>
                </Show>
                <Show when=move || settled.with(|ids| !ids.is_empty())>
                    <div class="row">
                        <button
                            type="button" class="row-link row-fold" data-row=""
                            aria-expanded=move || if settled_open.get() { "true" } else { "false" }
                            on:click=toggle_settled
                        >
                            <span class="chevron"><Glyph icon=Icon::ChevronRight/></span>
                            <span>{move || format!("{} settled", settled.with(Vec::len))}</span>
                        </button>
                    </div>
                    <Show when=move || settled_open.get()>
                        <div class="settled">
                            <For each=move || settled.get() key=Clone::clone let:id>
                                <ThreadRow id/>
                            </For>
                        </div>
                    </Show>
                </Show>
            </Show>
        </section>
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

fn menu(app: App, project: &Project) -> Vec<MenuEntry> {
    let id = project.id.clone();
    let path = project.path.clone();
    let copy_path = MenuEntry::item("Copy folder path", move || copy(app, path.clone(), "Path"))
        .icon(Icon::Copy);
    if !untrack(|| app.shell.full_access()) {
        return vec![copy_path.into()];
    }
    let on_id = |label: &str, icon: Icon, run: fn(App, ProjectId)| {
        let id = id.clone();
        MenuEntry::item(label, move || run(app, id.clone())).icon(icon)
    };
    let mut entries = vec![
        on_id("New thread", Icon::Plus, |app, id| {
            app.ui.nav_open.set(false);
            app.router.go(Route::New { project: Some(id) });
        })
        .into(),
        on_id("Open a terminal", Icon::Terminal, |app, id| {
            app.ui.nav_open.set(false);
            app.open_terminal(&id, None);
        })
        .into(),
    ];
    for action in &project.actions {
        let (id, command) = (id.clone(), action.command.clone());
        let run = move || {
            app.ui.nav_open.set(false);
            app.open_terminal(&id, Some(command.clone()));
        };
        let label = format!("Run {}", action.name);
        entries.push(
            MenuEntry::item(label, run)
                .icon(Icon::Play)
                .hint(&action.command)
                .into(),
        );
    }
    entries.push(MenuEntry::Separator);
    entries.push(
        on_id("Rename", Icon::Pencil, |app, id| {
            app.ui.renaming.set(Some(Renaming::Project(id)));
        })
        .into(),
    );
    entries.push(
        on_id("Edit actions", Icon::Settings, |app, id| {
            app.ui.show(Overlay::ProjectActions(id))
        })
        .into(),
    );
    entries.push(copy_path.into());
    let ids: Vec<ProjectId> = app
        .shell
        .projects
        .with_untracked(|list| list.iter().map(|p| p.id.clone()).collect());
    for (label, icon, step) in [
        ("Move up", Icon::ArrowUp, -1),
        ("Move down", Icon::ArrowDown, 1),
    ] {
        if let Some(ids) = moved(&ids, &id, step) {
            let reorder = move || app.run(ProjectReorder { ids: ids.clone() });
            entries.push(MenuEntry::item(label, reorder).icon(icon).into());
        }
    }
    entries.push(MenuEntry::Separator);
    let project = project.clone();
    entries.push(
        MenuEntry::item("Remove", move || ask_remove(app, &project))
            .icon(Icon::Trash2)
            .danger()
            .into(),
    );
    entries
}

fn ask_remove(app: App, project: &Project) {
    let id = project.id.clone();
    let count = app.shell.threads.with_untracked(|threads| {
        threads
            .values()
            .filter(|t| t.with_untracked(|t| t.project_id == id))
            .count()
    });
    let threads = match count {
        0 => "It has no threads.".to_owned(),
        1 => "Its thread is deleted for good.".to_owned(),
        n => format!("Its {n} threads are deleted for good."),
    };
    let body = format!("{threads} The folder {} stays as it is.", project.path);
    let remove = move || {
        let shown = untrack(|| app.current_project()).as_ref() == Some(&id);
        let call = ProjectRemove { id: id.clone() };
        app.run_then(call, move |()| {
            if shown {
                app.router.replace(Route::New { project: None });
            }
        });
    };
    app.ui.ask(
        Question::new(format!("Remove {} from the list?", project.name), body),
        vec![Choice::danger("Remove project", remove)],
    );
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

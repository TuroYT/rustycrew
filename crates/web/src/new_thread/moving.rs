//! The dialog that takes a thread to another project. Styles: `styles/composer.css`.

use super::projects::{matches, ordered};
use crate::app::use_app;
use crate::sidebar::icon::ProjectIcon;
use crate::ui::{Button, Dialog, Glyph, Icon, Kind};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t};
use rustycrew_proto::rpc::ThreadMove;
use rustycrew_proto::{Project, ProjectId, Thread, ThreadId, WorkspaceKind};

/// Where the thread can go: its own project too, to leave a worktree for the main folder.
fn can_take(project: &Project, thread: &Thread) -> bool {
    !project.missing
        && (project.id != thread.project_id || thread.workspace.kind == WorkspaceKind::Worktree)
}

#[component]
pub fn MoveThread(id: ThreadId) -> impl IntoView {
    let app = use_app();
    let query = RwSignal::new(String::new());
    let chosen = RwSignal::new(None::<ProjectId>);
    let moving = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let close = move |()| {
        if !moving.get_untracked() {
            app.ui.overlay.set(None);
        }
    };
    let thread = {
        let id = id.clone();
        Memo::new(move |_| app.shell.thread(&id))
    };
    let shown = Memo::new(move |_| {
        thread.with(|thread| {
            let Some(thread) = thread else {
                return Vec::new();
            };
            app.shell.projects.with(|projects| {
                let order = ordered(projects, None).into_iter();
                order
                    .filter_map(|id| projects.iter().find(|project| project.id == id))
                    .filter(|project| can_take(project, thread))
                    .filter(|project| query.with(|query| matches(project, query)))
                    .cloned()
                    .collect::<Vec<_>>()
            })
        })
    });
    // One that the search hides is not what the button would move to.
    let target = Memo::new(move |_| {
        let chosen = chosen.get()?;
        shown.with(|shown| {
            shown
                .iter()
                .any(|project| project.id == chosen)
                .then_some(chosen)
        })
    });
    let submit = move || {
        let Some(project_id) = target.get_untracked().filter(|_| !moving.get_untracked()) else {
            return;
        };
        moving.set(true);
        problem.set(None);
        let reply = app.net.call(ThreadMove {
            id: id.clone(),
            project_id,
        });
        spawn_local(async move {
            let reply = reply.await;
            let _ = moving.try_set(false);
            match reply {
                Ok(thread) => {
                    app.shell.put_thread(thread);
                    app.ui.toasts.info(t!("Thread moved", "Fil déplacé"));
                    app.ui.overlay.set(None);
                }
                Err(error) => {
                    let _ = problem.try_set(Some(error.message));
                }
            }
        });
    };
    let on_submit = {
        let submit = submit.clone();
        move |event: web_sys::SubmitEvent| {
            event.prevent_default();
            submit();
        }
    };
    let folder =
        move || thread.with(|thread| thread.as_ref().map(|thread| thread.workspace.path.clone()));
    view! {
        <Dialog
            title={t!("Move thread to project", "Déplacer le fil vers un projet")}
            description={t!("The conversation stays with the thread. Files stay in their current folder.", "La conversation reste avec le fil. Les fichiers restent dans leur dossier actuel.")}
            on_close=close
            footer=Box::new(move || view! {
                <Button kind=Kind::Outline disabled=moving on:click=move |_| close(())>{common::CANCEL.get()}</Button>
                <Button
                    kind=Kind::Primary busy=moving
                    disabled=Signal::derive(move || target.with(Option::is_none))
                    on:click=move |_| submit()
                >{t!("Move thread", "Déplacer le fil")}</Button>
            }.into_any())
        >
            <form class="move-thread" on:submit=on_submit>
                <div class="menu-search">
                    <Glyph icon=Icon::Search/>
                    <input
                        type="text" aria-label={t!("Search projects", "Rechercher un projet")} placeholder={t!("Search projects...", "Rechercher un projet…")}
                        autocomplete="off" spellcheck="false" autofocus=true bind:value=query
                        disabled=moving
                    />
                </div>
                <div class="move-from">
                    <span>{t!("Current folder", "Dossier actuel")}</span>
                    <code>{folder}</code>
                </div>
                <div class="move-choices" role="radiogroup" aria-label={t!("Destination project", "Projet de destination")}>
                    <For each=move || shown.get() key=|project| project.id.clone() let:project>
                        {
                            let own = project.id.clone();
                            let is_on = {
                                let own = own.clone();
                                move || chosen.with(|chosen| chosen.as_ref() == Some(&own))
                            };
                            view! {
                                <label class="move-choice">
                                    <input
                                        type="radio" class="radio" name="move-thread" disabled=moving
                                        prop:checked=is_on
                                        on:change=move |_| chosen.set(Some(own.clone()))
                                    />
                                    <ProjectIcon id=project.id/>
                                    <span class="project-words">
                                        <span class="truncate" dir="auto">{project.name}</span>
                                        <small class="truncate" dir="ltr">{project.path}</small>
                                    </span>
                                </label>
                            }
                        }
                    </For>
                    <Show when=move || shown.with(Vec::is_empty)>
                        <p class="picker-empty" role="status">{t!("No matching projects.", "Aucun projet trouvé.")}</p>
                    </Show>
                </div>
                {move || problem.get().map(|problem| view! {
                    <p class="field-error" role="alert">{problem}</p>
                })}
            </form>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Settings, Workspace};

    #[test]
    fn a_thread_only_stays_in_its_project_to_leave_a_worktree() {
        let project = Project {
            id: "a".into(),
            name: "A".into(),
            path: "/a".into(),
            is_git: true,
            default_branch: None,
            missing: false,
            position: 0,
            pinned: false,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            actions: Vec::new(),
            scratch: false,
            agent_browser: None,
        };
        let thread = |project: &str, kind| {
            let workspace = Workspace {
                kind,
                path: "/a".into(),
                branch: None,
                base_branch: None,
                borrowed: false,
            };
            let config = Settings::default().default_config;
            Thread::new("t".into(), project.into(), "T", config, workspace, 0)
        };
        assert!(can_take(&project, &thread("b", WorkspaceKind::Local)));
        assert!(!can_take(&project, &thread("a", WorkspaceKind::Local)));
        assert!(can_take(&project, &thread("a", WorkspaceKind::Worktree)));
        let gone = Project {
            missing: true,
            ..project
        };
        assert!(!can_take(&gone, &thread("b", WorkspaceKind::Local)));
    }
}

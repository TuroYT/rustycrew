//! Settings: archive.

use super::controls::locked;
use crate::app::{App, use_app};
use crate::clock::Ago;
use crate::router::Route;
use crate::ui::{Button, Choice, Icon, Question, TextField};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{ThreadDelete, ThreadPatch, ThreadUpdate, ThreadsArchived};
use rustycrew_proto::{Thread, ThreadId, WorkspaceKind};

/// The threads that match the search, most recently archived first. The search looks at
/// the title, the branch and the name of the project.
fn matching<'a>(
    threads: &'a [Thread],
    project_name: impl Fn(&Thread) -> String,
    query: &str,
) -> Vec<&'a Thread> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<&Thread> = threads
        .iter()
        .filter(|thread| {
            let branch = thread.workspace.branch.as_deref().unwrap_or_default();
            [thread.title.as_str(), branch, &project_name(thread)]
                .iter()
                .any(|text| text.to_lowercase().contains(&query))
        })
        .collect();
    found.sort_by_key(|thread| {
        std::cmp::Reverse(thread.archived_at.unwrap_or(thread.last_activity_at))
    });
    found
}

#[derive(Clone, Debug)]
enum Load {
    Loading,
    Ready,
    Failed(String),
}

/// Archived threads, to restore or delete. Data: `ThreadsArchived`.
#[component]
pub fn Archive() -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let threads = RwSignal::new(Vec::<Thread>::new());
    let load = RwSignal::new(Load::Loading);
    let query = RwSignal::new(String::new());
    let fetch = move || {
        load.set(Load::Loading);
        let reply = app.net.call(ThreadsArchived {});
        spawn_local(async move {
            match reply.await {
                Ok(list) => {
                    let _ = threads.try_set(list);
                    let _ = load.try_set(Load::Ready);
                }
                Err(error) => {
                    let _ = load.try_set(Load::Failed(error.message));
                }
            }
        });
    };
    fetch();
    let shown = Memo::new(move |_| {
        let name = |thread: &Thread| {
            app.shell
                .project(&thread.project_id)
                .map(|p| p.name)
                .unwrap_or_default()
        };
        threads.with(|list| {
            matching(list, name, &query.get())
                .into_iter()
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    view! {
        <p class="note">
            "An archived thread is hidden from the sidebar and the search and refuses new messages, even from schedules and other agents, until you restore it."
        </p>
        {move || match load.get() {
            Load::Loading => view! { <p class="settings-empty" role="status">"Loading archived threads"</p> }.into_any(),
            Load::Failed(message) => view! {
                <p class="form-error" role="alert">{message}</p>
                <Button on:click=move |_| fetch()>"Try again"</Button>
            }.into_any(),
            Load::Ready if threads.with(Vec::is_empty) => view! {
                <p class="settings-empty">
                    "Nothing is archived. Archive a thread from its menu in the sidebar and it waits here."
                </p>
            }.into_any(),
            Load::Ready => view! {
                <TextField label="Search the archive" value=query placeholder="Title, branch or project"/>
                <Show
                    when=move || !shown.with(Vec::is_empty)
                    fallback=|| view! { <p class="settings-empty">"No archived thread matches that search."</p> }
                >
                    <ul class="archive-list">
                        <For each=move || shown.get() key=|thread| thread.id.clone() let:thread>
                            <Row thread threads locked/>
                        </For>
                    </ul>
                </Show>
            }.into_any(),
        }}
    }
}

fn forget(threads: RwSignal<Vec<Thread>>, id: &ThreadId) {
    let _ = threads.try_update(|list| list.retain(|thread| thread.id != *id));
}

fn restore(app: App, threads: RwSignal<Vec<Thread>>, id: ThreadId) {
    let patch = ThreadPatch {
        archived: Some(false),
        ..ThreadPatch::default()
    };
    let reply = app.net.call(ThreadUpdate {
        id: id.clone(),
        patch,
    });
    spawn_local(async move {
        match reply.await {
            Ok(thread) => {
                forget(threads, &id);
                let target = thread.id.clone();
                app.ui
                    .toasts
                    .with_action("Thread restored", "Open it", move || {
                        app.router.go(Route::Thread(target.clone()));
                    });
            }
            Err(error) => app.ui.toasts.error(error.message),
        }
    });
}

fn delete(app: App, threads: RwSignal<Vec<Thread>>, id: ThreadId, delete_worktree: bool) {
    let reply = app.net.call(ThreadDelete {
        id: id.clone(),
        delete_worktree,
    });
    spawn_local(async move {
        match reply.await {
            Ok(()) => {
                forget(threads, &id);
                app.ui.toasts.info("Thread deleted");
            }
            Err(error) => app.ui.toasts.error(error.message),
        }
    });
}

#[component]
fn Row(thread: Thread, threads: RwSignal<Vec<Thread>>, locked: Signal<bool>) -> impl IntoView {
    let app = use_app();
    let id = thread.id.clone();
    let archived = thread.archived_at.unwrap_or(thread.last_activity_at);
    let project = app.shell.project(&thread.project_id).map(|p| p.name);
    let has_worktree = thread.workspace.kind == WorkspaceKind::Worktree;
    let title = thread.title.clone();
    let branch = thread.workspace.branch.clone();
    let ask = {
        let (id, title) = (id.clone(), title.clone());
        move |_| {
            let mut choices = vec![Choice::danger("Delete thread", {
                let id = id.clone();
                move || delete(app, threads, id.clone(), false)
            })];
            if has_worktree {
                let id = id.clone();
                choices.push(Choice::danger("Delete thread and worktree", move || {
                    delete(app, threads, id.clone(), true);
                }));
            }
            let body = if has_worktree {
                "The conversation is deleted for good. The worktree and its branch stay on disk unless you delete them too."
            } else {
                "The conversation is deleted for good."
            };
            app.ui
                .ask(Question::new(format!("Delete \"{title}\"?"), body), choices);
        }
    };
    view! {
        <li class="archive-row">
            <div>
                <p class="archive-title" dir="auto">{title.clone()}</p>
                <p class="note">
                    {project.map(|name| format!("{name} · "))}
                    {branch.map(|b| view! { <span class="mono">{b}</span>" · " })}
                    "archived " <Ago at=archived/>
                </p>
            </div>
            <Button
                icon=Icon::Undo disabled=locked attr:aria-label=format!("Restore {title}")
                on:click={
                    let id = id.clone();
                    move |_| restore(app, threads, id.clone())
                }
            >
                "Restore"
            </Button>
            <Button
                icon=Icon::Trash kind=crate::ui::Kind::Danger disabled=locked
                attr:aria-label=format!("Delete {}", thread.title) on:click=ask
            >
                "Delete"
            </Button>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{RunConfig, ThreadStatus, Workspace};

    fn thread(id: &str, title: &str, branch: Option<&str>, archived: i64) -> Thread {
        Thread {
            id: id.into(),
            project_id: "p".into(),
            title: title.into(),
            config: RunConfig {
                agent: "claude".into(),
                model: None,
                effort: None,
                mode: Default::default(),
                plan: false,
            },
            workspace: Workspace {
                kind: WorkspaceKind::Local,
                path: "/p".into(),
                branch: branch.map(str::to_owned),
                base_branch: None,
            },
            status: ThreadStatus::Idle,
            origin: None,
            pinned: false,
            settled_at: None,
            archived_at: Some(archived),
            unread: false,
            created_at: 0,
            last_activity_at: 0,
            queue_paused: false,
            pull_request: None,
            context: None,
        }
    }

    fn ids(found: Vec<&Thread>) -> Vec<&str> {
        found.into_iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn the_search_finds_titles_branches_and_projects_newest_first() {
        let all = [
            thread("a", "Fix login", Some("crew/login"), 1),
            thread("b", "Docs", None, 3),
            thread("c", "Éléphant", Some("crew/docs"), 2),
        ];
        let project = |_: &Thread| "Website".to_owned();
        assert_eq!(ids(matching(&all, project, "")), ["b", "c", "a"]);
        assert_eq!(ids(matching(&all, project, "  ")), ["b", "c", "a"]);
        assert_eq!(ids(matching(&all, project, "LOGIN")), ["a"]);
        assert_eq!(ids(matching(&all, project, "docs")), ["b", "c"]);
        assert_eq!(ids(matching(&all, project, "web")), ["b", "c", "a"]);
        assert_eq!(ids(matching(&all, project, "éLÉ")), ["c"]);
        assert!(matching(&all, project, "zzz").is_empty());
        assert!(matching(&[], project, "").is_empty());
    }
}

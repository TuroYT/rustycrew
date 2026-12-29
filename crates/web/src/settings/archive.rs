//! Settings: archive.

use super::controls::{Row, Words, locked};
use crate::app::{App, use_app};
use crate::clock::AgoLong;
use crate::router::Route;
use crate::ui::{Button, Choice, Glyph, Icon, IconButton, Kind, MenuEntry, Question};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{ThreadDelete, ThreadPatch, ThreadUpdate, ThreadsArchived};
use rustycrew_proto::{ProjectId, Thread, ThreadId, WorkspaceKind};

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

/// Rows drawn at first, and added by each press of "Show more".
const CHUNK: usize = 50;

/// The threads of `list` that share a project, in the order the projects first appear.
fn by_project(list: Vec<Thread>) -> Vec<(ProjectId, Vec<Thread>)> {
    let mut groups: Vec<(ProjectId, Vec<Thread>)> = Vec::new();
    for thread in list {
        match groups.iter_mut().find(|(id, _)| *id == thread.project_id) {
            Some((_, threads)) => threads.push(thread),
            None => groups.push((thread.project_id.clone(), vec![thread])),
        }
    }
    groups
}

/// Archived threads, to restore or delete. Data: `ThreadsArchived`.
#[component]
pub fn Archive() -> impl IntoView {
    let app = use_app();
    let threads = RwSignal::new(Vec::<Thread>::new());
    let load = RwSignal::new(Load::Loading);
    let query = RwSignal::new(String::new());
    let rows = RwSignal::new(CHUNK);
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
    let found = Memo::new(move |_| {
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
    Effect::new(move |_| {
        query.track();
        rows.set(CHUNK);
    });
    let shown = Memo::new(move |_| {
        let limit = rows.get();
        found.with(|all| by_project(all.iter().take(limit).cloned().collect()))
    });
    let more = move || found.with(Vec::len) > rows.get();
    view! {
        {move || match load.get() {
            Load::Loading => view! { <p class="settings-empty" role="status">{t!("Loading archived threads", "Chargement des fils archivés")}</p> }.into_any(),
            Load::Failed(message) => view! {
                <p class="form-error" role="alert">{message}</p>
                <p class="settings-empty">{t!("Could not load archived threads.", "Impossible de charger les fils archivés.")}</p>
                <Button on:click=move |_| fetch()>{t!("Try again", "Réessayer")}</Button>
            }.into_any(),
            Load::Ready if threads.with(Vec::is_empty) => view! { <Nothing/> }.into_any(),
            Load::Ready => view! {
                <div class="archive-search">
                    <Glyph icon=Icon::Search/>
                    <input
                        type="search" class="input input-sm" placeholder={t!("Search archived threads", "Rechercher dans les fils archivés")}
                        aria-label={t!("Search archived threads", "Rechercher dans les fils archivés")} autocomplete="off" spellcheck="false"
                        prop:value=move || query.get()
                        on:input=move |event| query.set(event_target_value(&event))
                    />
                </div>
                <Show
                    when=move || !found.with(Vec::is_empty)
                    fallback=|| view! {
                        <div class="settings-empty">
                            <p><strong>{t!("No matching archived threads", "Aucun fil archivé ne correspond")}</strong></p>
                            <p>{t!("Try another title, project, or branch.", "Essayez un autre titre, projet ou branche.")}</p>
                        </div>
                    }
                >
                    <For each=move || shown.get() key=|(id, threads)| (id.clone(), threads.len()) let:group>
                        <ProjectGroup project=group.0 threads=group.1 all=threads/>
                    </For>
                    <Show when=more>
                        <div class="archive-more">
                            <Button on:click=move |_| rows.update(|rows| *rows += CHUNK)>{t!("Show more", "Afficher plus")}</Button>
                        </div>
                    </Show>
                </Show>
            }.into_any(),
        }}
    }
}

/// What the page says when nothing was archived, with the two ways a thread gets here.
#[component]
fn Nothing() -> impl IntoView {
    view! {
        <div class="archive-empty">
            <h2 class="cut">{t!("No archived threads", "Aucun fil archivé")}</h2>
            <p>{t!("Threads you archive stay here and can be restored at any time.", "Les fils que vous archivez restent ici et peuvent être restaurés à tout moment.")}</p>
            <div class="archive-tiles">
                <div><strong>{t!("Archive a thread", "Archivez un fil")}</strong><span>{t!("From its menu in the sidebar.", "Depuis son menu dans la barre latérale.")}</span></div>
                <div><strong>{t!("Settled threads", "Fils classés")}</strong><span>{t!("Cleared from Settled.", "Retirés de Classés.")}</span></div>
            </div>
        </div>
    }
}

#[component]
fn ProjectGroup(
    project: ProjectId,
    threads: Vec<Thread>,
    all: RwSignal<Vec<Thread>>,
) -> impl IntoView {
    let app = use_app();
    let name = Memo::new(move |_| {
        app.shell
            .project(&project)
            .map(|p| p.name)
            .unwrap_or_default()
    });
    view! {
        <section class="sblock">
            <header class="sblock-head"><div><h2 dir="auto">{move || name.get()}</h2></div></header>
            <div class="srows">
                {threads.into_iter().map(|thread| view! { <ArchivedRow thread threads=all/> }).collect_view()}
            </div>
        </section>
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
                app.ui.toasts.with_action(
                    t!("Thread restored", "Fil restauré"),
                    t!("Open it", "L’ouvrir"),
                    move || {
                        app.router.go(Route::Thread(target.clone()));
                    },
                );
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
                app.ui.toasts.info(t!("Thread deleted", "Fil supprimé"));
            }
            Err(error) => app.ui.toasts.error(error.message),
        }
    });
}

#[component]
fn ArchivedRow(thread: Thread, threads: RwSignal<Vec<Thread>>) -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let id = thread.id.clone();
    let archived = thread.archived_at.unwrap_or(thread.last_activity_at);
    let created = thread.created_at;
    let has_worktree = thread.workspace.kind == WorkspaceKind::Worktree;
    let title = thread.title.clone();
    let ask = {
        let (id, title) = (id.clone(), title.clone());
        move || {
            let mut choices = vec![Choice::danger(t!("Delete thread", "Supprimer le fil"), {
                let id = id.clone();
                move || delete(app, threads, id.clone(), false)
            })];
            if has_worktree {
                let id = id.clone();
                choices.push(Choice::danger(
                    t!(
                        "Delete thread and worktree",
                        "Supprimer le fil et le worktree"
                    ),
                    move || {
                        delete(app, threads, id.clone(), true);
                    },
                ));
            }
            let body = if has_worktree {
                t!(
                    "The conversation is deleted for good. The worktree and its branch stay on disk unless you delete them too.",
                    "La conversation est supprimée définitivement. Le worktree et sa branche restent sur le disque, sauf si vous les supprimez aussi."
                )
            } else {
                t!(
                    "The conversation is deleted for good.",
                    "La conversation est supprimée définitivement."
                )
            };
            if app.prefs.with_untracked(|p| p.confirm_delete) || has_worktree {
                app.ui
                    .ask(Question::new(format!("Delete \"{title}\"?"), body), choices);
            } else {
                delete(app, threads, id.clone(), false);
            }
        }
    };
    let unarchive = {
        let id = id.clone();
        move || restore(app, threads, id.clone())
    };
    let note = move || {
        view! { {t!("Archived ", "Archivé ")} <AgoLong at=archived/> {t!(" \u{b7} Created ", " \u{b7} Créé ")} <AgoLong at=created/> }
    };
    let words = Words::Text {
        title: Signal::stored(title.clone()),
        hint: Signal::stored(String::new()),
    };
    let menu = {
        let (ask, unarchive) = (ask.clone(), unarchive.clone());
        move |event: web_sys::MouseEvent| {
            let (ask, unarchive) = (ask.clone(), unarchive.clone());
            app.ui.context_menu(
                &event,
                vec![
                    MenuEntry::item(t!("Unarchive", "Désarchiver"), unarchive)
                        .icon(Icon::ArchiveX)
                        .into(),
                    MenuEntry::item(t!("Delete", "Supprimer"), ask)
                        .icon(Icon::Trash2)
                        .danger()
                        .into(),
                ],
            );
        }
    };
    view! {
        <div class="archive-row" on:contextmenu=menu>
            <Row words note=note>
                <div class="archive-actions">
                    <IconButton
                        icon=Icon::ArchiveX label={t!(format!("Unarchive {title}"), format!("Désarchiver {title}"))} kind=Kind::Outline
                        disabled=locked on:click=move |_| unarchive()
                    />
                    <IconButton
                        icon=Icon::Trash2 label={t!(format!("Delete {title}"), format!("Supprimer {title}"))} kind=Kind::DestructiveOutline
                        disabled=locked on:click=move |_| ask()
                    />
                </div>
            </Row>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: &str, title: &str, branch: Option<&str>, archived: i64) -> Thread {
        let mut thread = crate::state::sidebar::tests::thread(id, "p");
        thread.title = title.into();
        thread.workspace.branch = branch.map(str::to_owned);
        thread.archived_at = Some(archived);
        thread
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

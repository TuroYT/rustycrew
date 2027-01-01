//! The pull requests of every project. Styles: `styles/layout.css`, `styles/git.css`.

use crate::app::{App, use_app};
use crate::clock::Ago;
use crate::net::Connection;
use crate::panel::git::fork_warning;
use crate::router::Route;
use crate::ui::{Button, Choice, Glyph, Icon, IconButton, PrMark, Question, Size, Skeleton, Toast};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::{PrSearch, PrThread};
use rustycrew_proto::{PrState, PrSummary, ProjectId, RpcError, Thread, ThreadId};
use std::collections::HashMap;
use std::time::Duration;

/// The most the server gives at once.
const MOST: u32 = 50;
/// How long typing stops before searching.
const PAUSE: Duration = Duration::from_millis(300);

/// The thread to open for each pull request, by address: the one written in last.
fn threads_by_request(threads: impl IntoIterator<Item = Thread>) -> HashMap<String, ThreadId> {
    let mut all: Vec<Thread> = threads
        .into_iter()
        .filter(|thread| thread.archived_at.is_none())
        .collect();
    all.sort_by_key(|thread| (thread.last_user_message_at, thread.created_at));
    all.into_iter()
        .filter_map(|thread| Some((thread.pull_request?.url, thread.id)))
        .collect()
}

/// What the lines need to lead to a thread.
#[derive(Clone, Copy)]
struct Threads {
    app: App,
    known: Memo<HashMap<String, ThreadId>>,
    /// One is being made: its worktree takes a moment.
    starting: RwSignal<Option<String>>,
}

impl Threads {
    fn start(self, project_id: ProjectId, number: u64, url: String) {
        if self.starting.try_get_untracked().flatten().is_some() {
            return;
        }
        self.starting.try_set(Some(url));
        let toasts = self.app.ui.toasts;
        let waiting = toasts.show(Toast::loading(tf!(
            "Fetching the branch of #{number}",
            "Récupération de la branche de #{number}"
        )));
        let reply = self.app.net.call(PrThread { project_id, number });
        spawn_local(async move {
            let reply = reply.await;
            // Somebody who went elsewhere meanwhile is not taken away from there.
            let is_here = self.starting.try_set(None).is_none();
            match reply {
                Ok(thread) if is_here => {
                    toasts.dismiss(waiting);
                    self.app.router.go(Route::Thread(thread.id));
                }
                Ok(thread) => {
                    let app = self.app;
                    let open = move || app.router.go(Route::Thread(thread.id.clone()));
                    let ready = tf!(
                        "The thread for #{number} is ready",
                        "Le fil pour #{number} est prêt"
                    );
                    let toast =
                        Toast::success(ready).action(t!("Open thread", "Ouvrir le fil"), open);
                    toasts.replace(waiting, toast);
                }
                Err(error) => {
                    let failed = tf!(
                        "No thread was started for #{number}",
                        "Aucun fil n’a été lancé pour #{number}"
                    );
                    toasts.replace(waiting, Toast::error(failed).text(error.message).stay());
                }
            }
        });
    }

    fn ask(self, project_id: ProjectId, request: PrSummary) {
        let mut body = t!(
            "A new worktree is made on its branch, with the default agent of the project. The agent waits for your first message. The project's setup commands do not run there.",
            "Un nouveau worktree est créé sur sa branche, avec l’agent par défaut du projet. L’agent attend votre premier message. Les commandes de préparation du projet n’y sont pas lancées."
        )
        .to_owned();
        if request.from_fork {
            body.push(' ');
            body.push_str(fork_warning());
        }
        let PrSummary { number, url, .. } = request;
        self.app.ui.ask(
            Question::new(
                tf!(
                    "Start a thread on #{number}?",
                    "Lancer un fil sur #{number} ?"
                ),
                body,
            ),
            vec![Choice::primary(
                t!("Start a thread", "Lancer un fil"),
                move || self.start(project_id.clone(), number, url.clone()),
            )],
        );
    }
}

type Found = Option<Result<Vec<PrSummary>, RpcError>>;

#[component]
pub fn PullRequests() -> impl IntoView {
    let app = use_app();
    let projects = Memo::new(move |_| {
        app.shell.projects.with(|projects| {
            let known = projects.iter().filter(|p| p.is_git && !p.missing);
            known
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    let full_access = Memo::new(move |_| app.shell.full_access());
    let query = RwSignal::new(String::new());
    let threads = Threads {
        app,
        known: Memo::new(move |_| {
            let all = app.shell.threads.get();
            threads_by_request(all.into_values().map(|thread| thread.get()))
        }),
        starting: RwSignal::new(None),
    };
    let list = move || {
        if !full_access.get() {
            return view! {
                <div class="empty">
                    <h2>{t!("This device cannot list pull requests", "Cet appareil ne peut pas lister les pull requests")}</h2>
                    <p>{t!("It needs full access to this server. Give it from another device, in Settings.", "Il lui faut un accès complet à ce serveur. Accordez-le depuis un autre appareil, dans les réglages.")}</p>
                </div>
            }
            .into_any();
        }
        if projects.with(Vec::is_empty) {
            return view! {
                <div class="empty">
                    <h2>{t!("No repository yet", "Aucun dépôt pour l’instant")}</h2>
                    <p>{t!("Add a project whose folder is a Git repository to see its pull requests here.", "Ajoutez un projet dont le dossier est un dépôt Git pour voir ses pull requests ici.")}</p>
                </div>
            }
            .into_any();
        }
        let mut search = debounce(PAUSE, move |typed: String| {
            query.try_set(typed);
        });
        view! {
            <label class="pr-search">
                <Glyph icon=Icon::Search/>
                <input
                    type="search" class="input" aria-label={t!("Search pull requests", "Rechercher des pull requests")}
                    placeholder={t!("Search by title or number", "Rechercher par titre ou numéro")} autocomplete="off" dir="auto"
                    prop:value=query.get_untracked()
                    on:input=move |event| search(event_target_value(&event))
                />
            </label>
            <For each=move || projects.get() key=Clone::clone let((id, name))>
                <OfProject id name query threads/>
            </For>
        }
        .into_any()
    };
    view! {
        <header class="topbar"></header>
        <div class="page-frame">
            <div class="page-scroll topbar-fade">
                <div class="page-lane lane">
                    <h1 class="cut-lg">{t!("Pull requests", "Pull requests")}</h1>
                    {list}
                </div>
            </div>
        </div>
    }
}

/// Its open pull requests, or those of any state that match the query.
#[component]
fn OfProject(
    id: ProjectId,
    name: String,
    query: RwSignal<String>,
    threads: Threads,
) -> impl IntoView {
    let app = use_app();
    let found = RwSignal::new(None::<Result<Vec<PrSummary>, RpcError>>);
    let id = StoredValue::new(id);
    let again = RwSignal::new(0u32);
    let ticket = StoredValue::new(0u64);
    let live = Memo::new(move |_| app.net.status.get() == Connection::Live);
    Effect::new(move || {
        again.track();
        let query = query.get().trim().to_owned();
        if !live.get() {
            return;
        }
        ticket.update_value(|ticket| *ticket += 1);
        let mine = ticket.get_value();
        let reply = app.net.call(PrSearch {
            project_id: id.get_value(),
            query,
            limit: MOST,
        });
        spawn_local(async move {
            let reply = reply.await;
            // Neither gone nor asked something else since.
            if ticket.try_get_value() == Some(mine) {
                found.set(Some(reply));
            }
        });
    });
    let retry = move |_| {
        found.set(None);
        again.update(|times| *times += 1);
    };
    let list = move |found: Found| {
        match found {
        None => view! {
            <span class="unseen" role="status">{t!("Loading pull requests", "Chargement des pull requests")}</span>
            <Skeleton height="2.5rem"/>
        }
        .into_any(),
        Some(Err(error)) => view! {
            <p class="note-error" role="alert">{error.message}</p>
            <div><Button size=Size::Sm on:click=retry>{common::TRY_AGAIN.get()}</Button></div>
        }
        .into_any(),
        Some(Ok(list)) if list.is_empty() => {
            let nothing = if query.with_untracked(|query| query.trim().is_empty()) {
                t!("No open pull request.", "Aucune pull request ouverte.")
            } else {
                t!("No pull request matches.", "Aucune pull request ne correspond.")
            };
            view! { <p class="note">{nothing}</p> }.into_any()
        }
        Some(Ok(list)) => {
            let is_cut = list.len() >= MOST as usize;
            view! {
                <ul class="pr-list">{list.into_iter().map(|request| view! {
                    <Line project=id.get_value() request threads/>
                }).collect_view()}</ul>
                {is_cut.then(|| view! {
                    <p class="note">{tf!("Only the {MOST} newest are shown. Search to find others.", "Seules les {MOST} plus récentes sont affichées. Faites une recherche pour trouver les autres.")}</p>
                })}
            }
            .into_any()
        }
    }
    };
    view! {
        <section class="pr-project">
            <h2 dir="auto">{name}</h2>
            {move || list(found.get())}
        </section>
    }
}

#[component]
fn Line(project: ProjectId, request: PrSummary, threads: Threads) -> impl IntoView {
    let app = threads.app;
    let url = StoredValue::new(request.url.clone());
    let thread = Memo::new(move |_| {
        let known = threads.known.read();
        url.with_value(|url| known.get(url).cloned())
    });
    let can_start = matches!(request.state, PrState::Open | PrState::Draft);
    let offline = Signal::derive(move || {
        threads.starting.with(Option::is_some) || app.net.status.get() != Connection::Live
    });
    let asked = StoredValue::new((project, request.clone()));
    let action = move || {
        match thread.get() {
        Some(id) => view! {
            <IconButton
                icon=Icon::MessageSquare label={t!("Open thread", "Ouvrir le fil")}
                on:click=move |_| app.router.go(Route::Thread(id.clone()))
            />
        }
        .into_any(),
        None if can_start => view! {
            <IconButton
                icon=Icon::MessageSquarePlus label={t!("Start a thread", "Lancer un fil")} disabled=offline
                on:click=move |_| {
                    let (project, request) = asked.get_value();
                    threads.ask(project, request);
                }
            />
        }
        .into_any(),
        None => ().into_any(),
    }
    };
    view! {
        <li>
            <a class="pr-line" href=request.url target="_blank" rel="noopener noreferrer">
                <PrMark state=request.state/>
                <span class="pr-line-title truncate" dir="auto">{request.title}</span>
                <span class="pr-line-more">
                    {format!("#{} · {}", request.number, request.author)}
                    {request.updated_at.map(|at| view! { " · " <Ago at/> })}
                </span>
            </a>
            {action}
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{CheckState, PullRequest, Settings, Workspace, WorkspaceKind};

    #[test]
    fn a_pull_request_leads_to_the_thread_written_in_last() {
        let about = |id: &str, wrote: Option<i64>, number: Option<u64>| {
            let workspace = Workspace {
                kind: WorkspaceKind::Local,
                path: "/p".into(),
                branch: None,
                base_branch: None,
                borrowed: false,
            };
            let config = Settings::default().default_config;
            let mut thread = Thread::new(id.into(), "p".into(), "T", config, workspace, 0);
            thread.last_user_message_at = wrote;
            thread.pull_request = number.map(|number| PullRequest {
                number,
                url: format!("https://github.com/a/b/pull/{number}"),
                title: String::new(),
                state: PrState::Open,
                checks: CheckState::None,
                base: "main".into(),
                head: "x".into(),
            });
            thread
        };
        let mut archived = about("archived", Some(9), Some(1));
        archived.archived_at = Some(9);
        let all = vec![
            about("late", Some(5), Some(1)),
            about("early", Some(2), Some(1)),
            about("silent", None, Some(2)),
            about("none", Some(8), None),
            archived,
        ];
        let found = threads_by_request(all);
        let of = |number: u64| {
            let url = format!("https://github.com/a/b/pull/{number}");
            found.get(&url).map(ThreadId::as_str)
        };
        assert_eq!((of(1), of(2), of(3)), (Some("late"), Some("silent"), None));
    }
}

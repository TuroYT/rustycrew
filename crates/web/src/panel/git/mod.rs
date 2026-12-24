//! What git can do for a thread: in its details card, and the pull request in the right
//! panel. Styles: `styles/git.css`.

mod branch;
mod commit;
mod history;
mod pull_request;

use super::{Latest, Load, workspace_changes};
use crate::app::{App, use_app};
use crate::ui::{Button, Icon, IconButton};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{GitStatusGet, Rpc};
use rustycrew_proto::{GitStatus, ProjectId, RpcError, ThreadId};

/// What is running or failed. One at a time: they all change the same repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Switch,
    Pull,
    Push,
    DraftMessage,
    Commit,
    CommitAndPush,
    DraftRequest,
    OpenRequest,
    CheckRequest,
}

/// Parts of the tab, each showing its own failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Branch,
    Commit,
    Request,
}

impl Action {
    fn section(self) -> Section {
        match self {
            Self::Switch | Self::Pull | Self::Push => Section::Branch,
            Self::DraftMessage | Self::Commit | Self::CommitAndPush => Section::Commit,
            Self::DraftRequest | Self::OpenRequest | Self::CheckRequest => Section::Request,
        }
    }

    fn failure(self) -> &'static str {
        match self {
            Self::Switch => "The branch was not switched.",
            Self::Pull => "Nothing was pulled.",
            Self::Push => "The commits were not pushed.",
            Self::DraftMessage => "No message was drafted.",
            Self::Commit => "Nothing was committed.",
            Self::CommitAndPush => "The commit and push did not finish.",
            Self::DraftRequest => "No text was drafted.",
            Self::OpenRequest => "The pull request was not opened.",
            Self::CheckRequest => "The pull request could not be checked.",
        }
    }
}

/// State shared by the parts of the tab.
#[derive(Clone, Copy)]
struct Repo {
    app: App,
    thread_id: StoredValue<ThreadId>,
    project_id: StoredValue<ProjectId>,
    status: RwSignal<Load<GitStatus>>,
    busy: RwSignal<Option<Action>>,
    problem: RwSignal<Option<(Action, String)>>,
    /// Asks again.
    again: RwSignal<u32>,
    /// Changes whenever the repository probably did. Zero while disconnected.
    revision: Memo<u64>,
}

impl Repo {
    fn open(app: App, thread_id: ThreadId, project_id: ProjectId) -> Self {
        Self {
            app,
            revision: workspace_changes(app, &thread_id),
            thread_id: StoredValue::new(thread_id),
            project_id: StoredValue::new(project_id),
            status: RwSignal::new(Load::Waiting),
            busy: RwSignal::new(None),
            problem: RwSignal::new(None),
            again: RwSignal::new(0),
        }
    }

    fn thread(self) -> ThreadId {
        self.thread_id.get_value()
    }

    /// Tracked. `T::default()` until the status is known.
    fn read<T: Default>(self, read: impl FnOnce(&GitStatus) -> T) -> T {
        self.status.with(|status| match status {
            Load::Ready(status) => read(status),
            _ => T::default(),
        })
    }

    fn put(self, status: GitStatus) {
        self.status.try_set(Load::Ready(status));
        // Branches and commits changed too.
        self.refresh();
    }

    fn refresh(self) {
        self.again.try_update(|times| *times += 1);
    }

    /// Tracked.
    fn is_busy(self) -> bool {
        self.busy.with(Option::is_some)
    }

    /// Tracked.
    fn runs(self, action: Action) -> Signal<bool> {
        Signal::derive(move || self.busy.get() == Some(action))
    }

    fn fail(self, action: Action, error: &RpcError) {
        self.problem.try_set(Some((action, error.message.clone())));
    }

    /// Runs a call, unless another one is running, and keeps its error on screen.
    fn run<R: Rpc>(self, action: Action, call: R, then: impl FnOnce(R::Output) + 'static) {
        if self.busy.with_untracked(Option::is_some) {
            return;
        }
        self.busy.set(Some(action));
        self.problem.set(None);
        let reply = self.app.net.call(call);
        spawn_local(async move {
            let reply = reply.await;
            // Before `then`, which may run the next step.
            self.busy.try_set(None);
            match reply {
                Ok(output) => then(output),
                Err(error) => {
                    self.fail(action, &error);
                    // Half of it may have been done.
                    self.refresh();
                }
            }
        });
    }
}

/// Branch, commit, push and history, for the thread details card.
#[component]
pub fn GitActions(
    /// The open thread. A new instance is mounted when it changes.
    thread_id: ThreadId,
) -> impl IntoView {
    view! {
        <Repository
            thread_id
            parts=|repo| view! {
                <branch::Head repo/>
                <commit::Changes repo/>
                <pull_request::Request repo/>
                <history::Commits repo/>
            }.into_any()
        />
    }
}

/// The pull request of a thread's branch, for the right panel.
#[component]
pub fn PullRequestPanel(thread_id: ThreadId) -> impl IntoView {
    view! {
        <Repository
            thread_id
            parts=|repo| view! { <pull_request::Request repo/> }.into_any()
        />
    }
}

/// Reads the repository of a thread, then shows some parts of it.
#[component]
fn Repository(thread_id: ThreadId, parts: fn(Repo) -> AnyView) -> impl IntoView {
    let app = use_app();
    let project = {
        let id = thread_id.clone();
        Memo::new(move |_| {
            let thread = app.shell.thread(&id)?;
            let project = app.shell.project(&thread.project_id)?;
            Some((project.id, project.is_git))
        })
    };
    move || {
        project.get().map(|(project_id, is_git)| {
            if is_git {
                let repo = Repo::open(app, thread_id.clone(), project_id);
                view! { <Opened repo parts/> }.into_any()
            } else {
                view! {
                    <div class="empty">
                        <p>"This project is not a git repository."</p>
                        <p>"Run "<code>"git init"</code>" in its folder to commit and push from here."</p>
                    </div>
                }
                .into_any()
            }
        })
    }
}

#[component]
fn Opened(repo: Repo, parts: fn(Repo) -> AnyView) -> impl IntoView {
    fetch(repo);
    // `None` once the status is known, however often it changes then.
    let missing = Memo::new(move |_| {
        repo.status.with(|status| match status {
            Load::Ready(_) => None,
            Load::Waiting => Some(None),
            Load::Failed(error) => Some(Some(error.message.clone())),
        })
    });
    move || match missing.get() {
        None => view! { <div class="git">{parts(repo)}</div> }.into_any(),
        Some(None) => view! {
            <div class="empty" aria-busy="true"><p>"Reading the repository…"</p></div>
        }
        .into_any(),
        Some(Some(message)) => view! {
            <div class="empty">
                <p>"The repository could not be read."</p>
                <pre class="panel-failure">{message}</pre>
                <Button on:click=move |_| repo.refresh()>"Try again"</Button>
            </div>
        }
        .into_any(),
    }
}

/// Keeps the status up to date.
fn fetch(repo: Repo) {
    let latest = Latest::new();
    Effect::new(move || {
        repo.again.track();
        if repo.revision.get() == 0 {
            return;
        }
        let ticket = latest.next();
        let reply = repo.app.net.call(GitStatusGet {
            thread_id: repo.thread(),
        });
        spawn_local(async move {
            let reply = reply.await;
            if latest.is(ticket) {
                repo.status.set(Load::from(reply));
            }
        });
    });
}

/// The last failure of a section, as git wrote it.
#[component]
fn Failure(repo: Repo, section: Section) -> impl IntoView {
    move || {
        let problem = repo.problem.get();
        problem
            .filter(|(action, _)| action.section() == section)
            .map(|(action, message)| {
                view! {
                    <div class="git-failure" role="alert">
                        <div class="git-failure-head">
                            <strong>{action.failure()}</strong>
                            <IconButton icon=Icon::X label="Dismiss" on:click=move |_| repo.problem.set(None)/>
                        </div>
                        <pre class="panel-failure">{message}</pre>
                    </div>
                }
            })
    }
}

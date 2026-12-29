//! The group of git actions and the changes, as rows of the thread details card.

use super::plan::{self, Action, Quick, Term};
use super::work::{self, State, Success, Task, Work};
use super::{GitDialog, Repo};
use crate::app::{App, use_app};
use crate::clock::Elapsed;
use crate::panel::diff::Counts;
use crate::panel::{self, Latest, Surface, workspace_changes};
use crate::ui::{
    Align, Button, Glyph, Icon, Kind, MenuButton, MenuEntry, Overlay, Size, Skeleton, Spinner,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{Text, t, text};
use rustycrew_proto::rpc::{GitTotals, PrRefresh};
use rustycrew_proto::{
    DiffScope, DiffTotals, GitOperation, GitProgress, GitStatus, GitTarget, Millis, ProjectId,
    ThreadId,
};

const READ_ONLY: Text = text!(
    "This connection cannot change source control.",
    "Cette connexion ne permet pas de modifier la gestion de versions."
);

/// The project of a thread, and whether it is a git repository.
fn project_of(app: App, thread_id: ThreadId) -> Memo<Option<(ProjectId, bool)>> {
    Memo::new(move |_| {
        let thread = app.shell.thread(&thread_id)?;
        let project = app.shell.project(&thread.project_id)?;
        Some((project.id, project.is_git))
    })
}

/// Commit, push, pull and pull request: the next step as a button, the others in a menu.
#[component]
pub fn GitActions(
    /// The open thread. A new instance is mounted when it changes.
    thread_id: ThreadId,
) -> impl IntoView {
    let app = use_app();
    let project = project_of(app, thread_id.clone());
    move || {
        let (project_id, is_git) = project.get()?;
        Some(if is_git {
            let repo = Repo::open(app, thread_id.clone());
            view! { <Group repo/> }.into_any()
        } else {
            view! { <Initialize project_id/> }.into_any()
        })
    }
}

#[component]
fn Initialize(project_id: ProjectId) -> impl IntoView {
    let app = use_app();
    let read_only = Memo::new(move |_| !app.shell.full_access());
    view! {
        <button
            type="button" class="details-row"
            disabled=read_only
            data-tip=move || read_only.get().then_some(READ_ONLY.get())
            // not translated
            on:click=move |_| app.open_terminal(&project_id, Some("git init".into()))
        >
            <Glyph icon=Icon::GitBranchPlus/><span class="truncate">{t!("Initialize Git", "Initialiser Git")}</span>
        </button>
    }
}

/// What the group shows while something runs.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Progress {
    label: String,
    /// The last line git printed.
    output: Option<String>,
    since: Millis,
    can_stop: bool,
}

/// `served` is what the server says, for an action started here or on another device.
fn progress(state: &State, served: Option<GitProgress>) -> Option<Progress> {
    let output = |served: GitProgress| {
        // Pulling only prints what the end tells better.
        served
            .detail
            .filter(|_| served.operation != GitOperation::Pull)
    };
    match (state, served) {
        (State::Running { step, since }, served) => Some(Progress {
            label: step.label().into(),
            output: served.and_then(output),
            since: *since,
            can_stop: step.can_stop(),
        }),
        (_, Some(served)) => Some(Progress {
            label: format!("{}...", served.label.trim_end_matches(['.', '…'])),
            since: served.started_at,
            output: output(served),
            can_stop: true,
        }),
        _ => None,
    }
}

#[component]
fn Group(repo: Repo) -> impl IntoView {
    let app = repo.app;
    let work = Work::of(&repo.thread());
    work.watch();
    let state = RwSignal::from(work.state);
    let stopping = RwSignal::from(work.stopping);
    let target = GitTarget::Thread {
        thread_id: repo.thread(),
    };
    let running = Memo::new(move |_| state.with(|state| progress(state, app.git.of(&target))));
    let success = Memo::new(move |_| {
        state.with(|state| match state {
            State::Done(success) => Some(success.clone()),
            _ => None,
        })
    });
    let quick = Memo::new(move |_| {
        let read_only = !app.shell.full_access();
        repo.status.with(|_| ());
        let mut quick = match repo.read(plan::quick) {
            Some(quick) => quick,
            None => Quick::blocked(
                "Commit", // not translated
                repo.error().unwrap_or(plan::NO_STATUS.get().into()),
            ),
        };
        if read_only {
            quick.action = Err(READ_ONLY.get().into());
        }
        quick
    });
    follow_request(repo);
    // Only what changes is drawn again: an output line leaves the buttons alone.
    let is_running = Memo::new(move |_| running.with(Option::is_some));
    view! {
        <div class="git-group" class:git-running=is_running role="group" aria-label={t!("Git actions", "Actions Git")}>
            {move || {
                if is_running.get() {
                    view! { <Running repo running stopping/> }.into_any()
                } else if let Some(success) = success.get() {
                    view! { <Succeeded success/><Options repo/> }.into_any()
                } else {
                    view! { <Next repo quick/><Options repo/> }.into_any()
                }
            }}
        </div>
    }
}

#[component]
fn Running(repo: Repo, running: Memo<Option<Progress>>, stopping: RwSignal<bool>) -> impl IntoView {
    let read = move |read: fn(&Progress) -> Option<String>| {
        running.with(|running| running.as_ref().and_then(read))
    };
    let label = Memo::new(move |_| read(|progress| Some(progress.label.clone())));
    let output = Memo::new(move |_| read(|progress| progress.output.clone()));
    let since = Memo::new(move |_| running.with(|running| running.as_ref().map_or(0, |p| p.since)));
    let can_stop = Memo::new(move |_| {
        running.with(|running| running.as_ref().is_some_and(|p| p.can_stop))
            && repo.app.shell.full_access()
    });
    view! {
        <div class="git-state">
            <Spinner/>
            <span class="git-state-text">
                <span role="status">
                    {move || if stopping.get() { Some(t!("Cancelling...", "Annulation…").into()) } else { label.get() }}
                </span>
                {move || output.get().map(|line| {
                    view! { <small class="truncate" data-tip=line.clone()>{line.clone()}</small> }
                })}
                <Show when=move || !can_stop.get()>
                    <small><Elapsed start=since/></small>
                </Show>
            </span>
        </div>
        <Show when=move || can_stop.get()>
            <span class="git-cancel">
                <Button
                    kind=Kind::GhostDestructive size=Size::Xs disabled=stopping
                    on:click=move |_| work::cancel(repo.app, &repo.thread())
                >{t!("Cancel", "Annuler")}</Button>
            </span>
        </Show>
    }
}

#[component]
fn Succeeded(success: Success) -> impl IntoView {
    view! {
        <div class="git-state git-succeeded" role="status">
            <Glyph icon=Icon::CircleCheck/>
            <span class="git-state-text">
                <span>{success.title}</span>
                {success.text.map(|text| view! { <small class="truncate" dir="auto">{text}</small> })}
            </span>
        </div>
    }
}

fn icon_of(quick: &Quick) -> Icon {
    match quick.action {
        Ok(Action::Commit) => Icon::GitCommitHorizontal,
        Ok(Action::Push | Action::CommitPush) => Icon::CloudUpload,
        Ok(Action::Pull) => Icon::CloudDownload,
        Ok(Action::Request | Action::CommitPushRequest) => Icon::GitPullRequestArrow,
        Err(_) => match quick.label.as_str() {
            "Commit" => Icon::GitCommitHorizontal, // not translated
            "Push" => Icon::CloudUpload,           // not translated
            "Pull" => Icon::CloudDownload,         // not translated
            label if label == t!("Commit & push", "Commit et push") => Icon::CloudUpload,
            _ => Icon::Info,
        },
    }
}

/// Runs an action, after asking when it changes the default branch of the remote.
fn begin(repo: Repo, action: Action) {
    let asks = untrack(|| repo.read(|status| plan::guard(action, status).is_some()));
    if asks == Some(true) {
        let dialog = GitDialog::DefaultBranch(action);
        repo.app.ui.show(Overlay::Git(repo.thread(), dialog));
    } else {
        work::start(repo.app, &repo.thread(), Task::new(action));
    }
}

/// The next step. When there is none, the button says why instead of doing nothing.
#[component]
fn Next(repo: Repo, quick: Memo<Quick>) -> impl IntoView {
    let reason = move || quick.with(|quick| quick.action.as_ref().err().cloned());
    let press = move |_| match quick.get_untracked().action {
        Ok(action) => begin(repo, action),
        Err(reason) => repo.app.ui.toasts.at_focus(reason),
    };
    view! {
        <button
            type="button" class="details-row"
            aria-disabled=move || reason().map(|_| "true")
            aria-description=reason
            data-tip=reason
            on:click=press
        >
            <Glyph icon=Signal::derive(move || quick.with(icon_of))/>
            <span class="truncate">{move || quick.with(|quick| quick.label.clone())}</span>
        </button>
    }
}

/// `reason` is why the entry does nothing.
fn entry(
    repo: Repo,
    label: String,
    icon: Icon,
    reason: Option<String>,
    run: impl Fn() + Send + Sync + 'static,
) -> MenuEntry {
    let read_only = untrack(|| !repo.app.shell.full_access());
    let reason = if read_only {
        Some(READ_ONLY.get().into())
    } else {
        reason
    };
    let entry = MenuEntry::item(label, run).icon(icon);
    match reason {
        Some(reason) => entry.disabled(true).tip(reason).into(),
        None => entry.into(),
    }
}

fn entries(repo: Repo, status: &GitStatus) -> Vec<MenuEntry> {
    let term = Term::of(status.host);
    let commit = move || {
        let dialog = Overlay::Git(repo.thread(), GitDialog::Commit);
        repo.app.ui.show(dialog);
    };
    let reason = plan::commit_obstacle(status).map(str::to_owned);
    let mut entries = vec![entry(
        repo,
        "Commit".into(), // not translated
        Icon::GitCommitHorizontal,
        reason,
        commit,
    )];
    if status.has_remote {
        let reason = plan::push_obstacle(status).map(str::to_owned);
        let push = move || begin(repo, Action::Push);
        entries.push(entry(repo, "Push".into(), Icon::CloudUpload, reason, push)); // not translated
        if !plan::has_open_request(status) {
            let reason = plan::request_obstacle(status);
            let label = t!(
                format!("Create {}", term.short),
                format!("Créer la {}", term.short)
            );
            let icon = Icon::GitPullRequestArrow;
            entries.push(entry(repo, label, icon, reason, move || {
                begin(repo, Action::Request);
            }));
        }
    }
    let note = if status.branch.is_none() {
        Some(t!(
            format!(
                "Detached HEAD: create and check out a branch to enable push and {} actions.",
                term.long
            ),
            format!(
                "HEAD détachée : créez une branche et placez-vous dessus pour le push et la {}.",
                term.long
            )
        ))
    } else if status.behind > 0 && status.files.is_empty() {
        Some(
            t!(
                "Behind upstream. Pull/rebase first.",
                "En retard sur la branche distante. Faites d’abord un pull ou un rebase."
            )
            .into(),
        )
    } else {
        None
    };
    entries.extend(note.map(MenuEntry::note));
    entries
}

#[component]
fn Options(repo: Repo) -> impl IntoView {
    let list = move || {
        repo.refresh();
        untrack(|| repo.read(|status| entries(repo, status))).unwrap_or_default()
    };
    view! {
        <MenuButton
            label={t!("Git action options", "Options des actions Git")} class="git-options" align=Align::End entries=list
            disabled=Signal::derive(move || repo.read(|_| ()).is_none())
        >
            <Glyph icon=Icon::ChevronDown/>
        </MenuButton>
    }
}

/// Asks the host about an open request each time the workspace changed: nothing tells the
/// server when it is merged or checked.
fn follow_request(repo: Repo) {
    let is_open = Memo::new(move |_| repo.read(plan::has_open_request) == Some(true));
    Effect::new(move || {
        if is_open.get() && repo.revision.get() > 0 {
            let call = PrRefresh {
                thread_id: repo.thread(),
            };
            repo.app.net.call_then(call, |_| {});
        }
    });
}

/// What the row of changes counts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Totals {
    label: Option<String>,
    additions: u32,
    deletions: u32,
}

/// The branch against its base, or what is not committed when that adds up to nothing or
/// when the base itself is checked out: `current`.
fn totals(branch: DiffTotals, uncommitted: Option<&DiffTotals>, current: Option<&str>) -> Totals {
    let is_nothing = |totals: &DiffTotals| totals.additions == 0 && totals.deletions == 0;
    let on_base = current.is_some() && branch.base.as_deref() == current;
    let uncommitted =
        uncommitted.filter(|totals| on_base || (is_nothing(&branch) && !is_nothing(totals)));
    match uncommitted {
        Some(totals) => Totals {
            label: Some(t!("Uncommitted", "Non commité").into()),
            additions: totals.additions,
            deletions: totals.deletions,
        },
        None => Totals {
            label: branch
                .base
                .map(|base| t!(format!("vs {base}"), format!("vs {base}"))),
            additions: branch.additions,
            deletions: branch.deletions,
        },
    }
}

/// How much the thread changed. Opens the changes.
#[component]
pub fn ChangesRow(thread_id: ThreadId) -> impl IntoView {
    let app = use_app();
    let project = project_of(app, thread_id.clone());
    let id = StoredValue::new(thread_id);
    view! {
        <Show when=move || project.get().is_some_and(|(_, is_git)| is_git)>
            <section><Changes thread_id=id.get_value()/></section>
        </Show>
    }
}

#[component]
fn Changes(thread_id: ThreadId) -> impl IntoView {
    let app = use_app();
    let shown = RwSignal::new(None::<Totals>);
    let failed = RwSignal::new(false);
    let revision = workspace_changes(app, &thread_id);
    let latest = Latest::new();
    // One question at a time: in a large repository an answer takes longer than an agent needs
    // for its next change, and the questions would pile up on the server.
    let asking = StoredValue::new(false);
    let changed = StoredValue::new(false);
    let again = RwSignal::new(0u64);
    Effect::new(move || {
        again.track();
        if revision.get() == 0 {
            // Whatever was asked is lost with the connection.
            latest.next();
            asking.set_value(false);
            return;
        }
        if asking.get_value() {
            changed.set_value(true);
            return;
        }
        asking.set_value(true);
        changed.set_value(false);
        let ticket = latest.next();
        let ask = |scope| {
            app.net.call(GitTotals {
                thread_id: thread_id.clone(),
                scope,
                base: None,
            })
        };
        let (branch, uncommitted) = (ask(DiffScope::Branch), ask(DiffScope::Uncommitted));
        let id = thread_id.clone();
        spawn_local(async move {
            let (branch, uncommitted) = (branch.await, uncommitted.await.ok());
            if !latest.is(ticket) {
                return;
            }
            asking.set_value(false);
            // Without a base to compare with, there is still what is not committed.
            let branch = branch.ok().or_else(|| uncommitted.clone());
            failed.set(branch.is_none());
            let current = untrack(|| app.shell.thread(&id)).and_then(|t| t.workspace.branch);
            shown
                .set(branch.map(|branch| totals(branch, uncommitted.as_ref(), current.as_deref())));
            if changed.get_value() {
                again.update(|times| *times += 1);
            }
        });
    });
    let label = move || shown.with(|totals| totals.as_ref()?.label.clone());
    let lines = move |of: fn(&Totals) -> u32| {
        Signal::derive(move || shown.with(|totals| totals.as_ref().map_or(0, of)))
    };
    view! {
        <button
            type="button" class="details-row"
            on:click=move |_| panel::open(app, Surface::DIFF)
        >
            <Glyph icon=Icon::FileDiff/>
            <span>{t!("Changes", "Changements")}</span>
            {move || label().map(|label| view! {
                <span class="git-base truncate" data-tip=label.clone()><bdi>{label.clone()}</bdi></span>
            })}
            <Show
                when=move || shown.with(Option::is_some)
                fallback=move || (!failed.get()).then(|| view! {
                    <span class="git-counting">
                        <Skeleton width="1.25rem" height="0.75rem"/>
                        <Skeleton width="1.25rem" height="0.75rem"/>
                        <span class="unseen">{t!("Loading totals", "Chargement des totaux")}</span>
                    </span>
                })
            >
                <Counts additions=lines(|totals| totals.additions) deletions=lines(|totals| totals.deletions)/>
            </Show>
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::super::work::Step;
    use super::*;
    use rustycrew_proto::ProgressPhase;

    fn served(operation: GitOperation, detail: Option<&str>) -> GitProgress {
        GitProgress {
            target: GitTarget::Thread {
                thread_id: "a".into(),
            },
            operation,
            phase: ProgressPhase::Running,
            label: "Pushing".into(),
            detail: detail.map(Into::into),
            started_at: 5,
        }
    }

    #[test]
    fn what_runs_is_shown_wherever_it_was_started() {
        assert_eq!(progress(&State::Idle, None), None);
        let running = |step| State::Running { step, since: 1 };
        let own = progress(
            &running(Step::Push),
            Some(served(GitOperation::Push, Some("40%"))),
        )
        .unwrap();
        assert_eq!(own.label, "Pushing...");
        assert_eq!(own.output.as_deref(), Some("40%"));
        assert!(own.can_stop);
        assert!(!progress(&running(Step::Commit), None).unwrap().can_stop);

        let elsewhere = progress(&State::Idle, Some(served(GitOperation::Pull, Some("x"))));
        let elsewhere = elsewhere.unwrap();
        assert_eq!((elsewhere.since, elsewhere.output), (5, None));
    }

    #[test]
    fn totals_count_the_branch_first() {
        let some = |base: Option<&str>, additions| DiffTotals {
            base: base.map(Into::into),
            files: 1,
            additions,
            deletions: 0,
        };
        let label = |branch, uncommitted: Option<DiffTotals>| {
            let totals = totals(branch, uncommitted.as_ref(), Some("feat/x"));
            (totals.label.unwrap_or_default(), totals.additions)
        };
        let main = Some("main");
        assert_eq!(
            label(some(main, 3), Some(some(None, 2))),
            ("vs main".into(), 3)
        );
        assert_eq!(
            label(some(main, 0), Some(some(None, 2))),
            ("Uncommitted".into(), 2)
        );
        assert_eq!(
            label(some(main, 0), Some(some(None, 0))),
            ("vs main".into(), 0)
        );
        assert_eq!(label(some(None, 0), None), (String::new(), 0));
        // On the base there is nothing to compare with but the last commit.
        let on_main = totals(some(main, 0), Some(&some(None, 0)), main);
        assert_eq!(on_main.label.as_deref(), Some("Uncommitted"));
        let detached = totals(some(None, 0), Some(&some(None, 0)), None);
        assert_eq!(detached.label, None);
    }
}

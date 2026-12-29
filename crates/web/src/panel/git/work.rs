//! Runs git actions for a thread, step by step. What runs belongs to the thread and not to
//! the card that shows it, so closing the card or going elsewhere stops nothing.

use super::plan::{Action, Term, branch_name, free_name};
use super::{GitDialog, sha};
use crate::app::App;
use crate::clock;
use crate::router::Route;
use crate::ui::{Overlay, Toast};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{
    GitBranches, GitCancel, GitCommit, GitDraftMessage, GitPull, GitPush, GitSwitch, PrCreate,
    PrText, Rpc,
};
use rustycrew_proto::{Commit, ErrorCode, GitTarget, Millis, RpcError, ThreadId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

/// How long the card says that an action succeeded.
const SUCCESS_SHOWS: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Message,
    Branch,
    Commit,
    Push,
    Pull,
    Request,
}

impl Step {
    pub fn label(self) -> &'static str {
        match self {
            Self::Message => t!(
                "Generating commit message...",
                "Rédaction du message de commit…"
            ),
            Self::Branch => t!("Preparing feature ref...", "Préparation de la branche…"),
            Self::Commit => t!("Committing...", "Commit en cours…"),
            Self::Push => t!("Pushing...", "Push en cours…"),
            Self::Pull => t!("Pulling latest changes...", "Récupération des changements…"),
            Self::Request => t!("Creating pull request...", "Création de la pull request…"),
        }
    }

    /// A commit and a switch are over too soon, and must not be left half done.
    pub fn can_stop(self) -> bool {
        !matches!(self, Self::Branch | Self::Commit)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    Running {
        step: Step,
        since: Millis,
    },
    /// Shown for a moment.
    Done(Success),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Success {
    pub title: String,
    pub text: Option<String>,
}

/// The git work of one thread.
#[derive(Clone, Default)]
pub struct Work {
    pub state: ArcRwSignal<State>,
    /// The user asked to stop, and the step under way has not ended yet.
    pub stopping: ArcRwSignal<bool>,
    /// Goes up each time an action here may have changed the repository.
    pub changed: ArcRwSignal<u64>,
    /// Tells the action under way from one that was given up.
    ticket: ArcStoredValue<u64>,
    /// How many cards show it.
    watched: ArcStoredValue<u32>,
}

impl Work {
    /// One and the same for as long as the page lives.
    pub fn of(id: &ThreadId) -> Self {
        thread_local! {
            static KNOWN: RefCell<HashMap<ThreadId, Work>> = RefCell::default();
        }
        KNOWN.with(|known| known.borrow_mut().entry(id.clone()).or_default().clone())
    }

    /// Until the current owner goes away, successes are shown by it instead of a toast.
    pub fn watch(&self) {
        self.watched.update_value(|count| *count += 1);
        let watched = self.watched.clone();
        on_cleanup(move || watched.update_value(|count| *count -= 1));
    }

    fn is_running(&self) -> bool {
        self.state
            .with_untracked(|state| matches!(state, State::Running { .. }))
    }

    fn next_ticket(&self) -> u64 {
        self.ticket.update_value(|ticket| *ticket += 1);
        self.ticket.get_value()
    }
}

/// What to do, and with what.
#[derive(Clone, Debug)]
pub struct Task {
    pub action: Action,
    /// Written by the server when there is none.
    pub message: Option<String>,
    /// `None` commits everything.
    pub paths: Option<Vec<String>>,
    /// Commits on a new branch, named after the message.
    pub new_branch: bool,
}

impl Task {
    pub fn new(action: Action) -> Self {
        Self {
            action,
            message: None,
            paths: None,
            new_branch: false,
        }
    }
}

enum Stop {
    Cancelled,
    Failed(RpcError),
}

/// Starts an action, unless one runs already. Its end shows on the card, or as a toast.
pub fn start(app: App, id: &ThreadId, task: Task) {
    if task.action == Action::Request {
        // Opening it pushes what has to be.
        app.ui.show(Overlay::Git(id.clone(), GitDialog::Request));
        return;
    }
    let requests = task.action.requests();
    Run::launch(app, id, async move |run| {
        let mut commit = None;
        let end = run.perform(&task, &mut commit).await;
        let went_well = end.is_ok();
        run.finish(end, commit.as_ref());
        if went_well && requests {
            offer_request(run.app, &run.id);
        }
    });
}

/// Opens the pull request of the branch. `then` runs once it is open.
pub fn open_request(
    app: App,
    id: &ThreadId,
    text: PrText,
    draft: bool,
    term: Term,
    then: impl FnOnce() + 'static,
) {
    Run::launch(app, id, async move |run| {
        let call = PrCreate {
            thread_id: run.id.clone(),
            text,
            draft,
        };
        let end = run.step(Step::Request, call).await.map(|request| {
            then();
            Success {
                title: t!(
                    format!("Created {} #{}", term.short, request.number),
                    format!("{} #{} créée", term.short, request.number)
                ),
                text: Some(request.title),
            }
        });
        run.finish(end, None);
    });
}

/// Asks for the text of a pull request, once the user is there to read it.
fn offer_request(app: App, id: &ThreadId) {
    let dialog = Overlay::Git(id.clone(), GitDialog::Request);
    if app.router.thread_untracked().as_ref() == Some(id) {
        app.ui.show(dialog);
        return;
    }
    let id = id.clone();
    let toast = Toast::success(t!(
        "The branch is ready for a pull request",
        "La branche est prête pour une pull request"
    ))
    .action(t!("Write it", "La rédiger"), move || {
        app.router.go(Route::Thread(id.clone()));
        app.ui.show(dialog.clone());
    })
    .stay();
    app.ui.toasts.show(toast);
}

/// Stops the action under way, as soon as nothing is left half done.
pub fn cancel(app: App, id: &ThreadId) {
    let work = Work::of(id);
    let step = work.state.with_untracked(|state| match state {
        State::Running { step, .. } => Some(*step),
        _ => None,
    });
    if step == Some(Step::Message) {
        // The answer is only a text: nobody waits for it any more.
        work.next_ticket();
        work.state.set(State::Idle);
        return;
    }
    if step.is_some() {
        work.stopping.set(true);
    }
    // Also reaches what another device started.
    let target = GitTarget::Thread {
        thread_id: id.clone(),
    };
    app.run(GitCancel { target });
}

struct Run {
    app: App,
    id: ThreadId,
    work: Work,
    ticket: u64,
}

impl Run {
    fn launch(app: App, id: &ThreadId, steps: impl AsyncFnOnce(Self) + 'static) {
        let work = Work::of(id);
        if work.is_running() {
            return;
        }
        work.stopping.set(false);
        let run = Self {
            app,
            id: id.clone(),
            ticket: work.next_ticket(),
            work,
        };
        spawn_local(steps(run));
    }

    fn is_current(&self) -> bool {
        self.work.ticket.get_value() == self.ticket
    }

    async fn step<R: Rpc>(&self, step: Step, call: R) -> Result<R::Output, Stop> {
        let stops = || self.work.stopping.get_untracked();
        if stops() || !self.is_current() {
            return Err(Stop::Cancelled);
        }
        self.work.state.set(State::Running {
            step,
            since: clock::now(),
        });
        match self.app.net.call(call).await {
            _ if !self.is_current() => Err(Stop::Cancelled),
            Ok(output) => Ok(output),
            Err(_) if stops() => Err(Stop::Cancelled),
            Err(error) => Err(Stop::Failed(error)),
        }
    }

    async fn perform(&self, task: &Task, commit: &mut Option<Commit>) -> Result<Success, Stop> {
        let thread_id = || self.id.clone();
        if task.action == Action::Pull {
            let call = GitPull {
                thread_id: thread_id(),
            };
            let status = self.step(Step::Pull, call).await?;
            let names = status.branch.zip(status.upstream);
            return Ok(Success {
                title: t!("Pulled", "Pull effectué").into(),
                text: names.map(|(branch, from)| {
                    t!(
                        format!("Updated {branch} from {from}"),
                        format!("{branch} mise à jour depuis {from}")
                    )
                }),
            });
        }
        if task.action.commits() {
            *commit = Some(self.commit(task).await?);
        }
        let pushed = if task.action.pushes() {
            let call = GitPush {
                thread_id: thread_id(),
            };
            Some(self.step(Step::Push, call).await?)
        } else {
            None
        };
        Ok(match (commit.as_ref(), pushed) {
            (Some(commit), pushed) => {
                let short = sha(&commit.sha);
                let title = if pushed.is_some() {
                    t!(format!("Pushed {short}"), format!("Commit {short} envoyé"))
                } else {
                    t!(format!("Committed {short}"), format!("Commit {short} créé"))
                };
                Success {
                    title,
                    text: Some(commit.subject.clone()),
                }
            }
            (None, pushed) => Success {
                title: t!("Pushed", "Push effectué").into(),
                text: pushed.and_then(|status| {
                    let to = status.upstream?;
                    Some(t!(format!("To {to}"), format!("Vers {to}")))
                }),
            },
        })
    }

    async fn commit(&self, task: &Task) -> Result<Commit, Stop> {
        let message = match &task.message {
            Some(message) => message.clone(),
            None => {
                let call = GitDraftMessage {
                    thread_id: self.id.clone(),
                };
                self.step(Step::Message, call).await?
            }
        };
        if task.new_branch {
            self.go_to_new_branch(&message).await?;
        }
        let call = GitCommit {
            thread_id: self.id.clone(),
            message,
            paths: task.paths.clone(),
        };
        self.step(Step::Commit, call).await
    }

    async fn go_to_new_branch(&self, message: &str) -> Result<(), Stop> {
        let name = branch_name(message);
        let Some(thread) = self.app.shell.thread_untracked(&self.id) else {
            return Err(Stop::Failed(RpcError::new(
                ErrorCode::NotFound,
                t!("This thread no longer exists.", "Ce fil n’existe plus."),
            )));
        };
        let call = GitBranches {
            project_id: thread.project_id,
            query: name.clone(),
            cursor: None,
            limit: 200,
        };
        let page = self.step(Step::Branch, call).await?;
        let taken: Vec<String> = page
            .branches
            .into_iter()
            .map(|branch| branch.name)
            .collect();
        let call = GitSwitch {
            thread_id: self.id.clone(),
            branch: free_name(&name, &taken),
            create: true,
        };
        self.step(Step::Branch, call).await.map(|_| ())
    }

    /// Says how it ended. `commit` is what was committed before it stopped.
    fn finish(&self, end: Result<Success, Stop>, commit: Option<&Commit>) {
        if !self.is_current() {
            return;
        }
        let toasts = self.app.ui.toasts;
        let kept = commit.map(|commit| {
            let short = sha(&commit.sha);
            t!(
                format!("Commit {short} was kept."),
                format!("Le commit {short} a été conservé.")
            )
        });
        let mut state = State::Idle;
        match end {
            Ok(success) if self.work.watched.get_value() > 0 => {
                state = State::Done(success);
                self.forget_later();
            }
            Ok(success) => {
                let toast = Toast::success(success.title);
                toasts.show(match success.text {
                    Some(text) => toast.text(text),
                    None => toast,
                });
            }
            Err(Stop::Cancelled) => {
                let toast = Toast::info(t!("Action cancelled", "Action annulée"));
                toasts.show(match kept {
                    Some(kept) => toast.text(kept),
                    None => toast,
                });
            }
            Err(Stop::Failed(error)) => {
                let pulls = self.work.state.with_untracked(|state| {
                    matches!(
                        state,
                        State::Running {
                            step: Step::Pull,
                            ..
                        }
                    )
                });
                let title = if pulls {
                    t!("Pull failed", "Échec du pull")
                } else {
                    t!("Action failed", "L’action a échoué")
                };
                let text = match kept {
                    Some(kept) => format!("{}\n\n{kept}", error.message),
                    None => error.message,
                };
                toasts.show(Toast::error(title).text(text).stay());
            }
        }
        self.work.state.set(state);
        self.work.stopping.set(false);
        self.work.changed.update(|times| *times += 1);
    }

    fn forget_later(&self) {
        let (work, ticket) = (self.work.clone(), self.ticket);
        set_timeout(
            move || {
                if work.ticket.get_value() == ticket {
                    work.state.set(State::Idle);
                }
            },
            SUCCESS_SHOWS,
        );
    }
}

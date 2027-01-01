//! What git can do for a thread: the group of actions and the changes in its details card,
//! the dialogs these open, and the pull request in the right panel.
//! Styles: `styles/git.css`.

mod act;
mod actions;
mod checks;
mod comments;
mod commit;
mod guard;
mod plan;
mod pull_request;
mod request;
mod work;

pub use act::fork_warning;
pub use actions::{ChangesRow, GitActions};
pub use pull_request::PullRequestPanel;

use super::{Latest, Load, workspace_changes};
use crate::app::{App, use_app};
use leptos::prelude::*;
use leptos::task::spawn_local;
use plan::Action;
use rustycrew_proto::rpc::GitStatusGet;
use rustycrew_proto::{GitStatus, ThreadId};

/// A dialog about the repository of a thread: `ui::Overlay::Git`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitDialog {
    Commit,
    /// Before the default branch changes on the remote.
    DefaultBranch(Action),
    /// The text of a pull request.
    Request,
}

#[component]
pub fn GitDialogHost(thread_id: ThreadId, dialog: GitDialog) -> impl IntoView {
    let repo = Repo::open(use_app(), thread_id);
    match dialog {
        GitDialog::Commit => view! { <commit::CommitDialog repo/> }.into_any(),
        GitDialog::DefaultBranch(action) => {
            view! { <guard::DefaultBranchDialog repo action/> }.into_any()
        }
        GitDialog::Request => view! { <request::RequestDialog repo/> }.into_any(),
    }
}

/// Changes each time git was used here on a thread. Tracked.
pub(super) fn uses(thread_id: &ThreadId) -> u64 {
    work::Work::of(thread_id).changed.get()
}

/// What git says of the workspace of a thread, kept up to date until the owner goes away.
#[derive(Clone, Copy)]
struct Repo {
    app: App,
    id: StoredValue<ThreadId>,
    status: RwSignal<Load<GitStatus>>,
    /// Asks again.
    again: RwSignal<u32>,
    /// Changes whenever the repository probably did. Zero while disconnected.
    revision: Memo<u64>,
}

impl Repo {
    fn open(app: App, thread_id: ThreadId) -> Self {
        let repo = Self {
            app,
            revision: workspace_changes(app, &thread_id),
            id: StoredValue::new(thread_id),
            status: RwSignal::new(Load::Waiting),
            again: RwSignal::new(0),
        };
        let latest = Latest::new();
        Effect::new(move || {
            repo.again.track();
            if repo.revision.get() == 0 {
                return;
            }
            let ticket = latest.next();
            let reply = app.net.call(GitStatusGet {
                thread_id: repo.thread(),
            });
            spawn_local(async move {
                let reply = reply.await;
                if latest.is(ticket) {
                    repo.status.set(Load::from(reply));
                }
            });
        });
        repo
    }

    fn thread(self) -> ThreadId {
        self.id.get_value()
    }

    /// Tracked. `None` until the status is known.
    fn read<T>(self, read: impl FnOnce(&GitStatus) -> T) -> Option<T> {
        self.status.with(|status| match status {
            Load::Ready(status) => Some(read(status)),
            _ => None,
        })
    }

    /// Why there is no status. Tracked.
    fn error(self) -> Option<String> {
        self.status.with(|status| match status {
            Load::Failed(error) => Some(error.message.clone()),
            _ => None,
        })
    }

    fn refresh(self) {
        self.again.update(|times| *times += 1);
    }
}

/// The start of a commit's name, as git shows it.
fn sha(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commits_have_a_short_name() {
        assert_eq!(sha("0123456789"), "0123456");
        assert_eq!(sha("0123456"), "0123456");
        assert_eq!(sha("abc"), "abc");
        assert_eq!(sha(""), "");
    }
}

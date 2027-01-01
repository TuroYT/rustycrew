//! Calls that change a workspace through git, and the texts drafted for them.
//!
//! They are refused while an agent works in the same folder: files that change under a
//! commit or a branch switch would end up half in and half out.

use super::{
    Reply, conflict, drafts, git_error, invalid,
    operations::Running,
    workspace::{self, Located},
};
use crate::{Shared, engine::FolderAlone, util::internal};
use rustycrew_git::{Compare, Repo};
use rustycrew_proto::{rpc::*, *};
use std::time::Duration;

/// Everything a change needs: the thread's folder, quiet, and a repository in it.
async fn quiet(app: &Shared, thread: &ThreadId) -> Reply<(Located, Repo)> {
    let located = workspace::locate(app, thread).await?;
    located.refuse_if_pending()?;
    let repo = repository(&located).await?;
    workspace::refuse_while_working(app, &located).await?;
    Ok((located, repo))
}

/// How long a change waits for the last turn in its folder to be measured.
const PATIENCE: Duration = Duration::from_secs(10);

/// The same for a call that changes files: a turn that starts meanwhile waits until the
/// returned guard is dropped.
pub(super) async fn alone(app: &Shared, thread: &ThreadId) -> Reply<(Located, Repo, FolderAlone)> {
    let (located, repo) = quiet(app, thread).await?;
    let folder = app.engine.folder_alone(located.path(), PATIENCE).await;
    // A turn may have begun before the folder was ours.
    workspace::refuse_while_working(app, &located).await?;
    let folder = folder.ok_or_else(|| {
        conflict("Something is still using the files of this folder. Try again in a moment.")
    })?;
    Ok((located, repo, folder))
}

pub(super) async fn repository(located: &Located) -> Reply<Repo> {
    workspace::repository(located)
        .await?
        .ok_or_else(|| invalid("This folder is not a git repository."))
}

pub(super) fn begin(app: &Shared, thread: &ThreadId, operation: GitOperation) -> Reply<Running> {
    let target = GitTarget::Thread {
        thread_id: thread.clone(),
    };
    app.hub.operations.begin(&app.hub, target, operation)
}

pub async fn cancel(app: &Shared, call: GitCancel) -> Reply<bool> {
    let target = match call.target {
        // The way it was announced, without its password.
        GitTarget::Clone { url } => GitTarget::Clone {
            url: rustycrew_git::redact_url(url.trim()),
        },
        thread => thread,
    };
    Ok(app.hub.operations.cancel(&target))
}

pub async fn switch(app: &Shared, call: GitSwitch) -> Reply<GitStatus> {
    let branch = call.branch.trim();
    if branch.is_empty() {
        return Err(invalid("Choose a branch."));
    }
    if branch.starts_with('-') || branch.contains(['\0', '\n']) {
        return Err(invalid(format!("“{branch}” is not a branch name.")));
    }
    let (located, repo, _folder) = alone(app, &call.thread_id).await?;
    repo.switch(branch, call.create).await.map_err(git_error)?;
    let status = repo.status().await.map_err(git_error)?;
    sync_threads(app, &located, &repo, Some(status.branch.clone())).await;
    Ok(status)
}

pub async fn commit(app: &Shared, call: GitCommit) -> Reply<Commit> {
    let message = call.message.trim();
    if message.is_empty() {
        return Err(invalid("Write a commit message."));
    }
    if let Some(paths) = &call.paths
        && paths.is_empty()
    {
        return Err(invalid("Choose the files to commit."));
    }
    let (_, repo, _folder) = alone(app, &call.thread_id).await?;
    repo.commit(message, call.paths.as_deref())
        .await
        .map_err(git_error)
}

pub async fn push(app: &Shared, call: GitPush) -> Reply<GitStatus> {
    let (located, repo) = quiet(app, &call.thread_id).await?;
    let running = begin(app, &call.thread_id, GitOperation::Push)?;
    let repo = repo.watched(running.watch());
    running.end(repo.push().await).map_err(git_error)?;
    let status = repo.status().await.map_err(git_error)?;
    sync_threads(app, &located, &repo, None).await;
    Ok(status)
}

pub async fn pull(app: &Shared, call: GitPull) -> Reply<GitStatus> {
    let (_, repo, _folder) = alone(app, &call.thread_id).await?;
    let running = begin(app, &call.thread_id, GitOperation::Pull)?;
    let repo = repo.watched(running.watch());
    running.end(repo.pull().await).map_err(git_error)?;
    repo.status().await.map_err(git_error)
}

pub async fn discard(app: &Shared, call: GitDiscard) -> Reply<GitStatus> {
    if call.paths.is_empty() {
        return Err(invalid("Choose the files to discard."));
    }
    let (_, repo, _folder) = alone(app, &call.thread_id).await?;
    repo.discard(&call.paths).await.map_err(git_error)?;
    repo.status().await.map_err(git_error)
}

/// A commit message for what changed. Never fails because of the writer: when it is not
/// there or does not answer, the text is made from the file names.
pub async fn draft_message(app: &Shared, call: GitDraftMessage) -> Reply<String> {
    let located = workspace::locate(app, &call.thread_id).await?;
    located.refuse_if_pending()?;
    let repo = repository(&located).await?;
    let status = repo.status().await.map_err(git_error)?;
    if status.files.is_empty() {
        return Err(invalid("There is nothing to commit."));
    }
    let diff = draft_diff(&repo, &Compare::Uncommitted, "the commit message").await;
    let instructions = commit_instructions(app).await?;
    let prompt = drafts::commit_prompt(&instructions, &status.files, &diff);
    let written = write(app, &located, &prompt).await;
    Ok(written
        .and_then(|answer| drafts::commit_message(&answer))
        .unwrap_or_else(|| drafts::heuristic_commit(&status.files)))
}

pub async fn draft_pull_request(app: &Shared, call: PrDraft) -> Reply<PrText> {
    let located = workspace::locate(app, &call.thread_id).await?;
    located.refuse_if_pending()?;
    let repo = repository(&located).await?;
    let base = located.base_branch(&repo).await?;
    let branch = repo
        .current_branch()
        .await
        .map_err(git_error)?
        .unwrap_or_default();
    let compare = Compare::Since { base: base.clone() };
    let changes = repo.diff(&compare, false).await.map_err(git_error)?;
    let heuristic = || drafts::heuristic_pull_request(&located.thread.title, &branch, &changes);
    let diff = draft_diff(&repo, &compare, "the pull request").await;
    let instructions = commit_instructions(app).await?;
    let prompt =
        drafts::pull_request_prompt(&instructions, &branch, &base, &located.thread.title, &diff);
    let written = write(app, &located, &prompt).await;
    Ok(written
        .and_then(|answer| drafts::pull_request_text(&answer))
        .unwrap_or_else(heuristic))
}

/// The diff the writer reads. Without it, the writer still has the rest of the prompt.
async fn draft_diff(repo: &Repo, compare: &Compare, wanted_for: &str) -> String {
    repo.diff_text(compare, drafts::DIFF_BYTES)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!("no diff for {wanted_for}: {error}");
            String::new()
        })
}

/// What the user asks of commit messages and pull requests.
async fn commit_instructions(app: &Shared) -> Reply<String> {
    let settings = app.store.settings().await.map_err(internal)?;
    Ok(settings.commit_instructions)
}

/// The writer agent's answer. Its failure is logged and left to the plain text.
async fn write(app: &Shared, located: &Located, prompt: &str) -> Option<String> {
    match app.engine.write_text(app, &located.root, prompt).await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!("the writer agent could not write a text: {}", error.message);
            None
        }
    }
}

pub async fn create_pull_request(app: &Shared, call: PrCreate) -> Reply<PullRequest> {
    let title = call.text.title.trim();
    if title.is_empty() {
        return Err(invalid("The pull request needs a title."));
    }
    let (located, repo) = quiet(app, &call.thread_id).await?;
    let base = located.base_branch(&repo).await?;
    let running = begin(app, &call.thread_id, GitOperation::PullRequest)?;
    let repo = repo.watched(running.watch());
    let created = running
        .end(
            repo.pull_request_create(title, &call.text.body, &base, call.draft)
                .await,
        )
        .map_err(git_error)?;
    set_pull_request(app, &located, Some(created.clone())).await;
    Ok(created)
}

pub async fn refresh_pull_request(app: &Shared, call: PrRefresh) -> Reply<Option<PullRequest>> {
    let located = workspace::locate(app, &call.thread_id).await?;
    if located.pending_worktree() {
        return Ok(None);
    }
    let Some(repo) = workspace::repository(&located).await? else {
        return Ok(None);
    };
    let found = repo.pull_request().await.map_err(git_error)?;
    set_pull_request(app, &located, found.clone()).await;
    Ok(found)
}

/// After a change of branch or a push: what the threads of this folder say about
/// their branch and pull request is read again.
pub(super) async fn sync_threads(
    app: &Shared,
    located: &Located,
    repo: &Repo,
    branch: Option<Option<String>>,
) {
    // `None` means that the pull request could not be read, which says nothing about it.
    let pull_request = match repo.pull_request().await {
        Ok(found) => Some(found),
        Err(error) => {
            tracing::info!("pull request not read: {error}");
            None
        }
    };
    update_threads(app, located.path(), &located.project, branch, pull_request).await;
}

pub async fn set_pull_request(app: &Shared, located: &Located, found: Option<PullRequest>) {
    update_threads(app, located.path(), &located.project, None, Some(found)).await;
}

/// Saves what changed, thread by thread, and leaves alone what is already right.
pub async fn update_threads(
    app: &Shared,
    path: &str,
    project: &Project,
    branch: Option<Option<String>>,
    pull_request: Option<Option<PullRequest>>,
) {
    let sharing = match workspace::threads_at(app, path).await {
        Ok(sharing) => sharing,
        Err(error) => {
            tracing::warn!("cannot list the threads of a folder: {}", error.message);
            return;
        }
    };
    for thread in sharing {
        if workspace::is_pending(&thread.workspace, project) {
            continue;
        }
        let branch_changed = branch
            .as_ref()
            .is_some_and(|branch| *branch != thread.workspace.branch);
        let pull_request_changed = pull_request
            .as_ref()
            .is_some_and(|found| *found != thread.pull_request);
        if !branch_changed && !pull_request_changed {
            continue;
        }
        let (branch, pull_request) = (branch.clone(), pull_request.clone());
        let touched = app
            .engine
            .touch(app, &thread.id, move |thread| {
                if let Some(branch) = branch {
                    thread.workspace.branch = branch;
                }
                if let Some(found) = pull_request {
                    thread.pull_request = found;
                }
            })
            .await;
        if let Err(error) = touched {
            tracing::warn!(thread = %thread.id, "could not update the thread: {}", error.message);
        }
    }
}

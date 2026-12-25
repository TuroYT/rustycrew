//! Reading the git state of a thread's workspace. Nothing here changes a file.

use super::{
    Reply, conflict, git_error, invalid, not_found,
    workspace::{self, Located},
};
use crate::{Shared, engine::Engine, util::internal};
use rustycrew_git::{Compare, Repo};
use rustycrew_proto::{rpc::*, *};

/// Longest history a client can ask for.
const MAX_COMMITS: u32 = 500;
const OTHERS_CHANGES: &str =
    "This device can only watch, so it sees the changes of this thread and no others.";

pub async fn status(app: &Shared, call: GitStatusGet) -> Reply<GitStatus> {
    let located = workspace::locate(app, &call.thread_id).await?;
    match workspace::repository(&located).await? {
        Some(repo) => repo.status().await.map_err(git_error),
        // Not a repository: nothing to show, and the project says it is not one.
        None => Ok(GitStatus::default()),
    }
}

pub async fn diff(app: &Shared, access: Access, call: GitDiffGet) -> Reply<Diff> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let Some(repo) = workspace::repository(&located).await? else {
        return Ok(Diff::default());
    };
    if access == Access::ReadOnly {
        refuse_beyond_thread(&located, &repo, &call.scope, call.base.as_deref()).await?;
    }
    let compare = compare(app, &located, &repo, call.scope, call.base).await?;
    repo.diff(&compare, call.ignore_whitespace)
        .await
        .map_err(git_error)
}

/// A device that only watches sees what the thread changed. Any other branch or commit
/// would show it the files of the repository, which it may not browse.
async fn refuse_beyond_thread(
    located: &Located,
    repo: &Repo,
    scope: &DiffScope,
    base: Option<&str>,
) -> Reply<()> {
    let allowed = match (scope, base) {
        (DiffScope::Branch, Some(base)) => {
            located.project.default_branch.as_deref() == Some(base)
                || located.base_branch(repo).await? == base
        }
        (DiffScope::Commit { sha }, _) => {
            let start = located.base_branch(repo).await?;
            repo.is_commit_since(sha, &start).await.map_err(git_error)?
        }
        (DiffScope::Branch | DiffScope::Uncommitted | DiffScope::Turn { .. }, _) => true,
    };
    if allowed {
        return Ok(());
    }
    Err(RpcError::new(ErrorCode::Forbidden, OTHERS_CHANGES))
}

/// What a scope of the diff panel means for git.
pub async fn compare(
    app: &Shared,
    located: &Located,
    repo: &Repo,
    scope: DiffScope,
    base: Option<String>,
) -> Reply<Compare> {
    Ok(match scope {
        DiffScope::Uncommitted => Compare::Uncommitted,
        DiffScope::Commit { sha } => Compare::Commit { sha },
        DiffScope::Branch => Compare::Since {
            base: match base {
                Some(base) => base,
                None => located.base_branch(repo).await?,
            },
        },
        DiffScope::Turn { turn_id } => {
            let turns = app
                .store
                .turns(&located.thread.id)
                .await
                .map_err(internal)?;
            let Some(turn) = turns.iter().find(|turn| turn.id == turn_id) else {
                return Err(not_found("This turn no longer exists."));
            };
            match turn.checkpoint {
                Checkpoint::Ready { .. } => {}
                Checkpoint::Pending => {
                    return Err(conflict(
                        "The changes of this turn are still being measured. Try again in a moment.",
                    ));
                }
                Checkpoint::Unavailable => {
                    return Err(invalid(
                        "The files of this turn were not saved, so its changes cannot be shown.",
                    ));
                }
            }
            let (from, to) = Engine::checkpoint_names(&turn_id);
            Compare::Checkpoints {
                thread: located.thread.id.clone(),
                from,
                to,
            }
        }
    })
}

/// A device that only watches is told of the commits it may open.
pub async fn commits(app: &Shared, access: Access, call: GitCommits) -> Reply<Vec<Commit>> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let Some(repo) = workspace::repository(&located).await? else {
        return Ok(Vec::new());
    };
    let limit = call.limit.clamp(1, MAX_COMMITS);
    let commits = match access {
        Access::Full => repo.commits(limit).await,
        Access::ReadOnly => {
            let start = located.base_branch(&repo).await?;
            repo.commits_since(&start, limit).await
        }
    };
    commits.map_err(git_error)
}

pub async fn branches(app: &Shared, call: GitBranches) -> Reply<BranchPage> {
    let repo = project_repository(app, &call.project_id).await?;
    match repo {
        Some(repo) => repo
            .branch_page(call.query.trim(), call.cursor.as_deref(), call.limit)
            .await
            .map_err(git_error),
        None => Ok(BranchPage::default()),
    }
}

/// The repository of a project's folder, `None` when it is not one.
async fn project_repository(app: &Shared, project: &ProjectId) -> Reply<Option<Repo>> {
    let Some(project) = app.store.project(project).await.map_err(internal)? else {
        return Err(not_found("This project no longer exists."));
    };
    let root = workspace::canonical_folder(&project.path).await?;
    Repo::discover(&root).await.map_err(git_error)
}

pub async fn totals(app: &Shared, access: Access, call: GitTotals) -> Reply<DiffTotals> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let Some(repo) = workspace::repository(&located).await? else {
        return Ok(DiffTotals::default());
    };
    if access == Access::ReadOnly {
        refuse_beyond_thread(&located, &repo, &call.scope, call.base.as_deref()).await?;
    }
    let compare = compare(app, &located, &repo, call.scope, call.base).await?;
    repo.diff_totals(&compare).await.map_err(git_error)
}

pub async fn file_lines(app: &Shared, call: GitFileLines) -> Reply<FileLines> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let Some(repo) = workspace::repository(&located).await? else {
        return Err(invalid("This folder is not a git repository."));
    };
    let compare = compare(app, &located, &repo, call.scope, None).await?;
    repo.file_lines(&compare, &call.path, call.from, call.to)
        .await
        .map_err(git_error)
}

/// A device that only watches reads the pull request of the thread, not any other.
pub async fn pull_request_detail(
    app: &Shared,
    access: Access,
    call: PrDetailGet,
) -> Reply<Option<PrDetail>> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let own = located.thread.pull_request.as_ref().map(|pr| pr.number);
    if access == Access::ReadOnly && call.number.is_some() && call.number != own {
        return Err(RpcError::new(ErrorCode::Forbidden, OTHERS_CHANGES));
    }
    if located.pending_worktree() {
        return Ok(None);
    }
    let Some(repo) = workspace::repository(&located).await? else {
        return Ok(None);
    };
    repo.pull_request_detail(call.number)
        .await
        .map_err(git_error)
}

pub async fn pull_request_search(app: &Shared, call: PrSearch) -> Reply<Vec<PrSummary>> {
    match project_repository(app, &call.project_id).await? {
        Some(repo) => repo
            .pull_requests_search(&call.query, call.limit)
            .await
            .map_err(git_error),
        None => Ok(Vec::new()),
    }
}

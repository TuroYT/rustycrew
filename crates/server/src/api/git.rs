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

pub async fn status(app: &Shared, call: GitStatusGet) -> Reply<GitStatus> {
    let located = workspace::locate(app, &call.thread_id).await?;
    match workspace::repository(&located).await? {
        Some(repo) => repo.status().await.map_err(git_error),
        // Not a repository: nothing to show, and the project says it is not one.
        None => Ok(GitStatus::default()),
    }
}

pub async fn diff(app: &Shared, call: GitDiffGet) -> Reply<Diff> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let Some(repo) = workspace::repository(&located).await? else {
        return Ok(Diff::default());
    };
    let compare = compare(app, &located, &repo, call.scope).await?;
    repo.diff(&compare, call.ignore_whitespace)
        .await
        .map_err(git_error)
}

/// What a scope of the diff panel means for git.
pub async fn compare(
    app: &Shared,
    located: &Located,
    repo: &Repo,
    scope: DiffScope,
) -> Reply<Compare> {
    Ok(match scope {
        DiffScope::Uncommitted => Compare::Uncommitted,
        DiffScope::Commit { sha } => Compare::Commit { sha },
        DiffScope::Branch => Compare::Since {
            base: located.base_branch(repo).await?,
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

pub async fn commits(app: &Shared, call: GitCommits) -> Reply<Vec<Commit>> {
    let located = workspace::locate(app, &call.thread_id).await?;
    let Some(repo) = workspace::repository(&located).await? else {
        return Ok(Vec::new());
    };
    let limit = call.limit.clamp(1, MAX_COMMITS);
    match repo.commits(limit).await {
        Ok(commits) => Ok(commits),
        Err(error) => Err(git_error(error)),
    }
}

pub async fn branches(app: &Shared, call: GitBranches) -> Reply<Vec<Branch>> {
    let project = app
        .store
        .project(&call.project_id)
        .await
        .map_err(internal)?;
    let Some(project) = project else {
        return Err(not_found("This project no longer exists."));
    };
    let root = workspace::canonical_folder(&project.path).await?;
    let repo = Repo::discover(&root).await.map_err(git_error)?;
    match repo {
        Some(repo) => repo.branches().await.map_err(git_error),
        None => Ok(Vec::new()),
    }
}

//! What a person does to a pull request from the app. Each of these calls stands for a click:
//! nothing in the server makes them by itself.

use super::{Reply, git_error, gitwork, workspace};
use crate::Shared;
use rustycrew_git::Repo;
use rustycrew_proto::{rpc::*, *};

/// The repository of a thread, whose files these calls leave alone: an agent may be at work.
async fn repository(app: &Shared, thread: &ThreadId) -> Reply<Repo> {
    let located = workspace::locate(app, thread).await?;
    gitwork::repository(&located).await
}

pub async fn merge(app: &Shared, call: PrMerge) -> Reply<()> {
    let repo = repository(app, &call.thread_id).await?;
    repo.pull_request_merge(call.number, call.method, &call.head)
        .await
        .map_err(git_error)?;
    // It is merged, whatever goes wrong from here on.
    match repo.pull_request_numbered(call.number).await {
        Ok(merged) => tell_threads(app, &merged).await,
        Err(error) => tracing::info!("merged pull request not read: {error}"),
    }
    Ok(())
}

/// Also the threads in other folders, which would show it as open until somebody looks.
async fn tell_threads(app: &Shared, seen: &PullRequest) {
    let threads = match app.store.threads(false).await {
        Ok(threads) => threads,
        Err(error) => {
            tracing::warn!("cannot list the threads of a pull request: {error}");
            return;
        }
    };
    for thread in threads {
        let is_about = |known: &PullRequest| known.url == seen.url && known != seen;
        if !thread.pull_request.as_ref().is_some_and(is_about) {
            continue;
        }
        let seen = seen.clone();
        let change = |thread: &mut Thread| thread.pull_request = Some(seen);
        if let Err(error) = app.engine.touch(app, &thread.id, change).await {
            tracing::warn!(thread = %thread.id, "could not update the thread: {}", error.message);
        }
    }
}

pub async fn comment(app: &Shared, call: PrCommentAdd) -> Reply<()> {
    let repo = repository(app, &call.thread_id).await?;
    repo.pull_request_comment(call.number, &call.body)
        .await
        .map_err(git_error)
}

pub async fn review(app: &Shared, call: PrReviewAdd) -> Reply<()> {
    let repo = repository(app, &call.thread_id).await?;
    repo.pull_request_review(call.number, call.verdict, &call.body, &call.head)
        .await
        .map_err(git_error)
}

pub async fn checkout(app: &Shared, call: PrCheckout) -> Reply<GitStatus> {
    let (located, repo, _folder) = gitwork::alone(app, &call.thread_id).await?;
    let running = gitwork::begin(app, &call.thread_id, GitOperation::Pull)?;
    let repo = repo.watched(running.watch());
    running
        .end(repo.pull_request_checkout(call.number).await)
        .map_err(git_error)?;
    let status = repo.status().await.map_err(git_error)?;
    gitwork::sync_threads(app, &located, &repo, Some(status.branch.clone())).await;
    Ok(status)
}

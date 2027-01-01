//! Calls on threads that need more than a hand-over to the engine.

use super::Reply;
use crate::api::existing_thread;
use crate::{
    Shared,
    engine::{NewThread, limits},
    secrets,
    util::internal,
};
use rustycrew_proto::{rpc::*, *};

/// Most hits a search returns, and most items one page holds.
const MAX_HITS: u32 = 100;
const MAX_PAGE: u32 = 500;

pub async fn create(app: &Shared, call: ThreadCreate) -> Reply<Thread> {
    let from_remote = call.start_from_remote && call.workspace == WorkspaceKind::Worktree;
    let base_branch = if from_remote {
        let base = app
            .engine
            .remote_base(app, &call.project_id, call.base_branch);
        Some(base.await?)
    } else {
        call.base_branch
    };
    app.engine
        .create(
            app,
            NewThread {
                project_id: call.project_id,
                config: call.config,
                workspace: call.workspace,
                base_branch,
                title: None,
                origin: None,
                message: call.message,
            },
        )
        .await
}

/// Schedules that sent their prompts to the thread are switched off with it.
pub async fn delete(app: &Shared, call: ThreadDelete) -> Reply<()> {
    app.engine
        .delete(app, &call.id, call.delete_worktree)
        .await?;
    crate::scheduler::target_gone(app, None, Some(&call.id)).await;
    Ok(())
}

/// A secret that was pasted in a message, which then names the file instead.
pub async fn keep_secret(app: &Shared, call: SecretKeep) -> Reply<String> {
    if let Some(id) = &call.thread_id {
        existing_thread(app, id).await?;
    }
    let path = secrets::keep(&app.config, call.thread_id.as_ref(), call.value).await?;
    Ok(path.to_string_lossy().into_owned())
}

pub async fn archived(app: &Shared) -> Reply<Vec<Thread>> {
    let mut threads = app.store.threads(true).await.map_err(internal)?;
    // They come back with their thread.
    threads.retain(|thread| !thread.is_side());
    Ok(threads)
}

pub async fn search(app: &Shared, call: ThreadsSearch) -> Reply<Vec<SearchHit>> {
    app.store
        .search(&call.query, call.limit.clamp(1, MAX_HITS))
        .await
        .map_err(internal)
}

pub async fn items_before(app: &Shared, call: ItemsBefore) -> Reply<ItemPage> {
    existing_thread(app, &call.thread_id).await?;
    let (mut items, mut has_older) = app
        .store
        .items_before(
            &call.thread_id,
            Some(call.ordinal),
            call.limit.clamp(1, MAX_PAGE),
        )
        .await
        .map_err(internal)?;
    has_older |= limits::page(&mut items);
    Ok(ItemPage { items, has_older })
}

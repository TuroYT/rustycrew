//! Snapshots of the files around each turn, and going back to one.

use super::{
    Engine, Reply,
    actor::{Actor, Deferred, Done, JobKind},
    conflict, git_failed, invalid, not_found,
    session::wait,
    turn::outcome,
};
use crate::{
    Shared,
    api::trust,
    util::{internal, now},
};
use rustycrew_git::{Compare, Repo};
use rustycrew_proto::*;
use std::path::Path;
use tokio::sync::{OwnedRwLockReadGuard, oneshot};

/// Held by a turn while it may change files. Whoever restores files needs the folder alone.
pub(super) type FolderUse = OwnedRwLockReadGuard<()>;

/// The folder of a turn, ready to be worked in.
pub(super) struct Ready {
    pub folder: FolderUse,
    /// The files were saved as they are, so changes can be measured later.
    pub baseline: bool,
}

impl Engine {
    /// The two checkpoints around a turn: `(before, after)`.
    pub fn checkpoint_names(turn: &TurnId) -> (String, String) {
        (format!("{turn}-before"), format!("{turn}-after"))
    }
}

/// Waits for a restore in progress, then saves the state before the turn.
pub(super) async fn baseline(
    app: &Shared,
    thread: &Thread,
    turn: &TurnId,
) -> Result<Ready, String> {
    let path = &thread.workspace.path;
    let folder = app.engine.folders.get(path).read_owned().await;
    if !Path::new(path).is_dir() {
        return Err(format!("The folder {path} no longer exists."));
    }
    let place = trust::check_place(app, thread).await;
    place.map_err(|error| error.message)?;
    if thread.is_side() {
        // The main thread may change files meanwhile: a diff would give them to this one.
        return Ok(Ready {
            folder,
            baseline: false,
        });
    }
    let (before, _) = Engine::checkpoint_names(turn);
    let saved = async {
        match Repo::discover(Path::new(path)).await? {
            Some(repo) => repo.checkpoint(&thread.id, &before).await.map(|()| true),
            None => Ok(false),
        }
    };
    // Work goes on without it: only the diff of the turn and a restore need it.
    let baseline = saved.await.unwrap_or_else(|error| {
        tracing::warn!(thread = %thread.id, "no checkpoint before the turn: {error}");
        false
    });
    Ok(Ready { folder, baseline })
}

/// Saves the state after a turn and counts what changed since its baseline.
pub(super) async fn measure(thread: &ThreadId, path: &str, turn: &TurnId) -> Checkpoint {
    let (from, to) = Engine::checkpoint_names(turn);
    let measured = async {
        let Some(repo) = Repo::discover(Path::new(path)).await? else {
            return Ok(None);
        };
        repo.checkpoint(thread, &to).await?;
        let compare = Compare::Checkpoints {
            thread: thread.clone(),
            from,
            to,
        };
        repo.diff(&compare, false).await.map(Some)
    };
    let measured: rustycrew_git::Result<_> = measured.await;
    match measured {
        Ok(Some(diff)) => {
            let (files, additions, deletions) = diff.totals();
            Checkpoint::Ready {
                files,
                additions,
                deletions,
            }
        }
        Ok(None) => Checkpoint::Unavailable,
        Err(error) => {
            tracing::warn!(%thread, "no checkpoint after the turn: {error}");
            Checkpoint::Unavailable
        }
    }
}

async fn restore(thread: &ThreadId, path: &str, turn: &TurnId) -> Reply<()> {
    let (before, _) = Engine::checkpoint_names(turn);
    let repo = match Repo::discover(Path::new(path)).await {
        Ok(Some(repo)) => repo,
        Ok(None) => {
            return invalid(format!(
                "{path} is not a git repository, so its files were not saved."
            ));
        }
        Err(error) => return git_failed(error),
    };
    match repo.has_checkpoint(thread, &before).await {
        Ok(true) => {}
        Ok(false) => {
            return invalid(
                "The files were not saved before this message. You can still go back without restoring them.",
            );
        }
        Err(error) => return git_failed(error),
    }
    repo.restore(thread, &before).await.or_else(git_failed)
}

pub(super) struct Revert {
    pub turn: TurnId,
    pub restore_files: bool,
    pub reply: oneshot::Sender<Reply<()>>,
}

impl Actor {
    /// Goes back to the state before a turn. Files first: if that is refused, the
    /// conversation stays as it is.
    pub(super) async fn revert(&mut self, revert: Revert) {
        if self.open.is_some() {
            let _ = revert
                .reply
                .send(conflict("Stop the agent before going back."));
        } else if self.job.is_some() {
            self.deferred.push_back(Deferred::Revert(revert));
        } else if let Err(error) = self.can_revert(&revert.turn).await {
            let _ = revert.reply.send(Err(error));
        } else {
            self.start_revert(revert).await;
        }
    }

    async fn can_revert(&self, turn: &TurnId) -> Reply<()> {
        self.available()?;
        let turns = self.app.store.turns(&self.id).await.map_err(internal)?;
        if turns.iter().any(|known| known.id == *turn) {
            Ok(())
        } else {
            not_found("This message is no longer part of the conversation.")
        }
    }

    async fn start_revert(&mut self, revert: Revert) {
        let path = self.thread.workspace.path.clone();
        if revert.restore_files
            && let Err(error) = trust::check_place(&self.app, &self.thread).await
        {
            let _ = revert.reply.send(Err(error));
            return;
        }
        let alone = if revert.restore_files {
            match self.app.engine.folders.get(&path).try_write_owned() {
                Ok(alone) => Some(alone),
                Err(_) => {
                    let _ = revert.reply.send(self.folder_is_busy().await);
                    return;
                }
            }
        } else {
            None
        };
        // Its native conversation knows the turns about to go.
        self.retire().await;
        let closing = self.closing.clone();
        let thread = self.id.clone();
        self.run_job(JobKind::Revert, async move {
            wait(closing).await;
            let result = match alone {
                Some(_alone) => restore(&thread, &path, &revert.turn).await,
                None => Ok(()),
            };
            Done::Reverted { revert, result }
        });
    }

    async fn folder_is_busy(&self) -> Reply<()> {
        let other = self.app.engine.neighbour(&self.app, &self.thread).await?;
        let who = other.map_or("Another thread".into(), |other| {
            format!("“{}”", other.title)
        });
        conflict(format!(
            "{who} is working in the same folder. Wait for it to end, or go back without restoring files."
        ))
    }

    pub(super) async fn reverted(&mut self, revert: Revert, result: Reply<()>) {
        let result = match result {
            Ok(()) => self.cut_history(&revert.turn).await,
            Err(error) => Err(error),
        };
        let _ = revert.reply.send(result);
    }

    async fn cut_history(&mut self, turn: &TurnId) -> Reply<()> {
        // Or a turn that goes now would be written again later.
        self.retry_everything().await?;
        let store = &self.app.store;
        let turns = store.turns(&self.id).await.map_err(internal)?;
        let Some(first) = turns.iter().find(|known| known.id == *turn) else {
            return Ok(());
        };
        // Before the turns: a native conversation that knows more than the thread shows
        // is worse than one that has to be told again.
        store.session_set(&self.id, None).await.map_err(internal)?;
        self.app.engine.forget_fork(&self.id);
        let last = turns.iter().rfind(|turn| turn.ordinal < first.ordinal);
        self.thread.status = ThreadStatus::Idle;
        self.thread.reason = None;
        self.thread.auto_resume = None;
        self.thread.context = None;
        self.thread.turn_started_at = last.map(|turn| turn.started_at);
        self.thread.last_turn_ended_at = last.and_then(|turn| turn.ended_at);
        self.thread.last_turn_outcome = last.and_then(|turn| outcome(turn.status));
        let mut gate = self.app.hub.gate(&self.id).await;
        let (turns, items) = store
            .truncate(&self.id, first.ordinal, now())
            .await
            .map_err(internal)?;
        gate.publish(ThreadChange::TurnsRemoved { ids: turns });
        self.crew.forget(&items);
        gate.publish(ThreadChange::ItemsRemoved { ids: items });
        self.save_thread(&gate).await?;
        self.last_turn = first.ordinal - 1;
        Ok(())
    }
}

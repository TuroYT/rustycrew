//! Pushes, pulls, pull requests and clones that are running: who follows them, who can stop them.

use super::{Reply, conflict};
use crate::{hub::Hub, util::now};
use rustycrew_git::{GitError, Update, Watch};
use rustycrew_proto::{GitOperation, GitProgress, GitTarget, Millis, ProgressPhase, ServerFrame};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Output lines of a program are passed on at most this often. Steps and the end always are.
const LINE_EVERY: Duration = Duration::from_millis(150);

/// What runs now, by target. One operation per target at a time.
#[derive(Clone, Default)]
pub struct Operations {
    running: Arc<Mutex<HashMap<GitTarget, watch::Sender<bool>>>>,
}

impl Operations {
    fn running(&self) -> MutexGuard<'_, HashMap<GitTarget, watch::Sender<bool>>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the operation on `target` to stop. `false` when none is running.
    pub fn cancel(&self, target: &GitTarget) -> bool {
        match self.running().get(target) {
            Some(stop) => {
                stop.send_replace(true);
                true
            }
            None => false,
        }
    }

    /// Registers an operation and tells everyone it began.
    pub fn begin(&self, hub: &Hub, target: GitTarget, operation: GitOperation) -> Reply<Running> {
        let (stop, stopped) = watch::channel(false);
        {
            let mut running = self.running();
            if running.contains_key(&target) {
                return Err(conflict(match operation {
                    GitOperation::Clone => "This repository is already being cloned.",
                    _ => "Another push, pull or pull request of this thread is still running.",
                }));
            }
            running.insert(target.clone(), stop);
        }
        let progress = Arc::new(Mutex::new(Progress {
            label: label_of(operation).to_owned(),
            last_line: None,
            sent_at: None,
        }));
        let started_at = now();
        let report = {
            let (hub, progress, target) = (hub.clone(), progress.clone(), target.clone());
            move |update: Update<'_>| {
                let mut state = progress.lock().unwrap_or_else(PoisonError::into_inner);
                match update {
                    Update::Step(step) => {
                        state.label = step.to_owned();
                        state.last_line = None;
                    }
                    Update::Line(line) => {
                        state.last_line = Some(line.to_owned());
                        let calm = state.sent_at.is_some_and(|at| at.elapsed() < LINE_EVERY);
                        if calm {
                            return;
                        }
                    }
                }
                state.sent_at = Some(Instant::now());
                hub.broadcast(frame(
                    &target,
                    operation,
                    ProgressPhase::Running,
                    &state,
                    started_at,
                ));
            }
        };
        let running = Running {
            operations: self.clone(),
            hub: hub.clone(),
            target,
            operation,
            started_at,
            progress,
            watch: Watch::new(report, stopped),
            ended: false,
        };
        running.send(ProgressPhase::Running);
        Ok(running)
    }
}

struct Progress {
    label: String,
    last_line: Option<String>,
    sent_at: Option<Instant>,
}

/// An operation that began. Ends with [`Running::end`], or as failed when dropped.
pub struct Running {
    operations: Operations,
    hub: Hub,
    target: GitTarget,
    operation: GitOperation,
    started_at: Millis,
    progress: Arc<Mutex<Progress>>,
    watch: Watch,
    ended: bool,
}

impl Running {
    /// To give to git, which reports through it and stops when asked.
    pub fn watch(&self) -> Watch {
        self.watch.clone()
    }

    /// Tells how it ended and makes room for the next one. Returns `result` as it is.
    pub fn end<T>(mut self, result: Result<T, GitError>) -> Result<T, GitError> {
        let phase = match &result {
            Ok(_) => ProgressPhase::Done,
            Err(GitError::Cancelled) => ProgressPhase::Cancelled,
            Err(_) => ProgressPhase::Failed,
        };
        self.finish(phase);
        result
    }

    fn finish(&mut self, phase: ProgressPhase) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        self.operations.running().remove(&self.target);
        self.send(phase);
    }

    fn send(&self, phase: ProgressPhase) {
        let state = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        self.hub.broadcast(frame(
            &self.target,
            self.operation,
            phase,
            &state,
            self.started_at,
        ));
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The request was dropped halfway, e.g. its connection closed.
        self.finish(ProgressPhase::Cancelled);
    }
}

fn frame(
    target: &GitTarget,
    operation: GitOperation,
    phase: ProgressPhase,
    state: &Progress,
    started_at: Millis,
) -> ServerFrame {
    ServerFrame::GitProgress {
        progress: GitProgress {
            target: target.clone(),
            operation,
            phase,
            label: state.label.clone(),
            detail: state.last_line.clone(),
            started_at,
        },
    }
}

fn label_of(operation: GitOperation) -> &'static str {
    match operation {
        GitOperation::Push => "Pushing",
        GitOperation::Pull => "Pulling",
        GitOperation::PullRequest => "Opening the pull request",
        GitOperation::Clone => "Cloning",
        GitOperation::Unknown => "Working",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::ThreadId;

    fn rand_id() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    fn target() -> GitTarget {
        GitTarget::Thread {
            thread_id: ThreadId::new(format!("t{}", rand_id())),
        }
    }

    fn phases(frames: &mut tokio::sync::mpsc::Receiver<ServerFrame>) -> Vec<ProgressPhase> {
        let mut seen = Vec::new();
        while let Ok(ServerFrame::GitProgress { progress }) = frames.try_recv() {
            seen.push(progress.phase);
        }
        seen
    }

    #[test]
    fn an_operation_begins_runs_and_ends_for_everyone() {
        let hub = Hub::new();
        let (_client, mut frames) = hub.connect();
        let operations = Operations::default();
        let target = target();
        let running = operations
            .begin(&hub, target.clone(), GitOperation::Push)
            .unwrap();
        running.watch().step("Pushing");
        assert!(running.end(Ok(())).is_ok());
        assert_eq!(
            phases(&mut frames),
            [
                ProgressPhase::Running,
                ProgressPhase::Running,
                ProgressPhase::Done
            ]
        );
        // Room is free again.
        assert!(!operations.cancel(&target));
        assert!(operations.begin(&hub, target, GitOperation::Pull).is_ok());
    }

    #[test]
    fn a_second_operation_on_the_same_target_is_refused() {
        let hub = Hub::new();
        let operations = Operations::default();
        let target = target();
        let _first = operations
            .begin(&hub, target.clone(), GitOperation::Push)
            .unwrap();
        let refused = operations.begin(&hub, target, GitOperation::Pull).err();
        assert!(refused.is_some_and(|error| error.message.contains("still running")));
    }

    #[test]
    fn the_outcome_tells_cancelled_from_failed() {
        let hub = Hub::new();
        let (_client, mut frames) = hub.connect();
        let operations = Operations::default();
        for (error, expected) in [
            (GitError::Cancelled, ProgressPhase::Cancelled),
            (GitError::NoGit, ProgressPhase::Failed),
        ] {
            let running = operations
                .begin(&hub, target(), GitOperation::Pull)
                .unwrap();
            assert!(running.end::<()>(Err(error)).is_err());
            assert_eq!(phases(&mut frames).last(), Some(&expected));
        }
    }

    #[test]
    fn cancelling_sets_the_stop_of_the_running_one_only() {
        let hub = Hub::new();
        let operations = Operations::default();
        let (mine, other) = (target(), target());
        let running = operations
            .begin(&hub, mine.clone(), GitOperation::Push)
            .unwrap();
        assert!(!operations.cancel(&other));
        assert!(operations.cancel(&mine));
        assert!(running.watch().is_stopped());
    }

    #[test]
    fn a_dropped_operation_ends_as_cancelled_and_frees_its_target() {
        let hub = Hub::new();
        let (_client, mut frames) = hub.connect();
        let operations = Operations::default();
        let target = target();
        drop(
            operations
                .begin(&hub, target.clone(), GitOperation::Clone)
                .unwrap(),
        );
        assert_eq!(phases(&mut frames).last(), Some(&ProgressPhase::Cancelled));
        assert!(operations.begin(&hub, target, GitOperation::Clone).is_ok());
    }
}

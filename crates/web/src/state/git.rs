//! Long git operations under way: pushes, pulls, clones and pull requests being opened.

use leptos::prelude::*;
use rustycrew_proto::{GitProgress, GitTarget, ProgressPhase};

/// What the server says while such an operation runs, for every client that looks at it. How
/// it ended is the answer to the call that started it.
#[derive(Clone, Copy)]
pub struct GitWork {
    running: RwSignal<Vec<GitProgress>>,
}

impl GitWork {
    pub fn new() -> Self {
        Self {
            running: RwSignal::new(Vec::new()),
        }
    }

    pub fn follow(&self, progress: GitProgress) {
        self.running.update(|running| follow(running, progress));
    }

    /// Forgets everything: ends may have been missed while the connection was lost.
    pub fn clear(&self) {
        super::put(&self.running, Vec::new());
    }

    /// What is running on a thread or a clone. Tracked.
    pub fn of(&self, target: &GitTarget) -> Option<GitProgress> {
        self.running
            .with(|running| running.iter().find(|p| p.target == *target).cloned())
    }
}

impl Default for GitWork {
    fn default() -> Self {
        Self::new()
    }
}

fn follow(running: &mut Vec<GitProgress>, progress: GitProgress) {
    let same = |known: &GitProgress| {
        known.target == progress.target && known.operation == progress.operation
    };
    let at = running.iter().position(same);
    match (progress.phase, at) {
        (ProgressPhase::Running, Some(at)) => running[at] = progress,
        (ProgressPhase::Running, None) => running.push(progress),
        (_, Some(at)) => {
            running.remove(at);
        }
        (_, None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::GitOperation;

    fn progress(thread: &str, phase: ProgressPhase, label: &str) -> GitProgress {
        GitProgress {
            target: GitTarget::Thread {
                thread_id: thread.into(),
            },
            operation: GitOperation::Push,
            phase,
            label: label.into(),
            detail: None,
            started_at: 0,
        }
    }

    #[test]
    fn an_operation_stays_until_its_end() {
        let mut running = Vec::new();
        follow(&mut running, progress("a", ProgressPhase::Done, "late"));
        assert!(running.is_empty());
        follow(&mut running, progress("a", ProgressPhase::Running, "one"));
        follow(&mut running, progress("b", ProgressPhase::Running, "other"));
        follow(&mut running, progress("a", ProgressPhase::Running, "two"));
        let labels: Vec<&str> = running.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["two", "other"]);
        for end in [ProgressPhase::Failed, ProgressPhase::Cancelled] {
            follow(&mut running, progress("a", end, "end"));
        }
        assert_eq!(running.len(), 1);
    }
}

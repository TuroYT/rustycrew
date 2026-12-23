//! Git through the user's own `git` and `gh` executables.

use rustycrew_proto::*;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("git is not installed")]
    NoGit,
    /// `message` is the useful part of stderr, credentials removed.
    #[error("{message}")]
    Failed { command: String, message: String },
    #[error("git took too long: {0}")]
    Timeout(String),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, GitError>;

/// A working tree: the project folder or one of its worktrees.
#[derive(Clone, Debug)]
pub struct Repo {
    root: PathBuf,
}

/// What a diff compares. Turn scopes are resolved to checkpoint names by the caller.
#[derive(Clone, Debug)]
pub enum Compare {
    /// HEAD to the working tree, untracked files included.
    Uncommitted,
    /// Merge base with this branch to the working tree, untracked files included.
    Since { base: String },
    /// One commit against its first parent.
    Commit { sha: String },
    /// Two checkpoints of one thread.
    Checkpoints {
        thread: ThreadId,
        from: String,
        to: String,
    },
}

#[allow(unused_variables, clippy::todo)]
impl Repo {
    /// `None` when `path` is not inside a working tree.
    pub async fn discover(path: &Path) -> Result<Option<Self>> {
        todo!()
    }
    /// `git init`, a README and a first commit.
    pub async fn create(path: &Path) -> Result<Self> {
        todo!()
    }
    /// Clones into `parent/<name from url>`.
    pub async fn clone(url: &str, parent: &Path) -> Result<Self> {
        todo!()
    }
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub async fn default_branch(&self) -> Result<Option<String>> {
        todo!()
    }
    pub async fn current_branch(&self) -> Result<Option<String>> {
        todo!()
    }
    /// Local first, then remote ones without a local twin, newest commit first.
    pub async fn branches(&self) -> Result<Vec<Branch>> {
        todo!()
    }
    pub async fn status(&self) -> Result<GitStatus> {
        todo!()
    }
    pub async fn commits(&self, limit: u32) -> Result<Vec<Commit>> {
        todo!()
    }
    pub async fn diff(&self, compare: &Compare, ignore_whitespace: bool) -> Result<Diff> {
        todo!()
    }
    /// The same diff as text for a model, cut to `max_bytes` on a line boundary.
    pub async fn diff_text(&self, compare: &Compare, max_bytes: usize) -> Result<String> {
        todo!()
    }

    pub async fn switch(&self, branch: &str, create: bool) -> Result<()> {
        todo!()
    }
    /// `None` stages everything. Runs the user's hooks.
    pub async fn commit(&self, message: &str, paths: Option<&[String]>) -> Result<Commit> {
        todo!()
    }
    /// Sets the upstream on first push. Never forces.
    pub async fn push(&self) -> Result<()> {
        todo!()
    }
    /// Fast-forward only.
    pub async fn pull(&self) -> Result<()> {
        todo!()
    }
    pub async fn discard(&self, paths: &[String]) -> Result<()> {
        todo!()
    }

    /// Creates `branch` from `base` in a new worktree at `path`.
    pub async fn worktree_add(&self, path: &Path, branch: &str, base: &str) -> Result<Self> {
        todo!()
    }
    /// Refuses when it holds uncommitted changes, unless `force`. Keeps the branch.
    pub async fn worktree_remove(&self, path: &Path, force: bool) -> Result<()> {
        todo!()
    }

    /// Snapshots the working tree (untracked files included, ignored ones not) under
    /// `refs/rustycrew/<thread>/<name>` without touching the index, HEAD or any branch.
    pub async fn checkpoint(&self, thread: &ThreadId, name: &str) -> Result<()> {
        todo!()
    }
    pub async fn has_checkpoint(&self, thread: &ThreadId, name: &str) -> Result<bool> {
        todo!()
    }
    /// Makes the working tree match a checkpoint: restores, and deletes files created since.
    /// Ignored files stay. HEAD and the index stay.
    pub async fn restore(&self, thread: &ThreadId, name: &str) -> Result<()> {
        todo!()
    }
    pub async fn drop_checkpoints(&self, thread: &ThreadId) -> Result<()> {
        todo!()
    }

    /// Tracked and untracked files, ignored ones left out, relative paths with `/`.
    pub async fn files(&self) -> Result<Vec<String>> {
        todo!()
    }

    /// The pull request whose head is the current branch, through `gh`.
    pub async fn pull_request(&self) -> Result<Option<PullRequest>> {
        todo!()
    }
    /// Pushes if needed, then opens it against `base`.
    pub async fn pull_request_create(
        &self,
        title: &str,
        body: &str,
        base: &str,
        draft: bool,
    ) -> Result<PullRequest> {
        todo!()
    }
}

/// Turns free text into a valid, short branch name part: `Fix the login!` to `fix-the-login`.
#[allow(clippy::todo)]
pub fn slug(_text: &str) -> String {
    todo!()
}

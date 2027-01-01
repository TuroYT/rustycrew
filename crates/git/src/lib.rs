//! Git through the user's own `git` and `gh` executables.
//!
//! A [`Repo`] is scoped to its folder. When that folder is only a part of the repository,
//! every path is relative to it and nothing outside of it is listed, committed, restored
//! or discarded.

mod actions;
mod changes;
mod checkpoint;
mod conversation;
mod diff;
mod exec;
mod files;
mod github;
mod grep;
mod history;
mod hooks;
mod lines;
mod patch;
mod pulls;
mod pulse;
mod remote;
mod restore;
mod status;
mod text;
mod tools;
mod worktree;

#[cfg(test)]
mod tests;

pub use diff::lines::MAX_LINES;
pub use grep::{DEFAULT_MATCHES, GrepSpec, MAX_MATCHES, grep};
pub use history::{DEFAULT_PAGE, MAX_PAGE};
pub use pulls::MAX_SEARCH;
pub use pulse::{FailedCheck, Pulse, Remark};
pub use text::{redact, redact_url, slug};
pub use tools::tools;

use exec::Run;
pub use exec::{Update, Watch};
use files::path_of;
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error(
        "git is not installed, or not on the PATH of the server. Install it and restart RustyCrew"
    )]
    NoGit,
    /// `message` is the useful part of stderr, credentials removed.
    #[error("{message}")]
    Failed { command: String, message: String },
    /// Stopped by a `Watch` on request.
    #[error("Cancelled.")]
    Cancelled,
    #[error("git took too long: {0}")]
    Timeout(String),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, GitError>;

pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(GitError::Invalid(message.into()))
}

/// A working tree: the project folder or one of its worktrees.
#[derive(Clone, Debug)]
pub struct Repo {
    root: PathBuf,
    /// Top folder of the working tree; `root` or one of its parents.
    top: PathBuf,
    /// `root` relative to `top` as git writes it: empty, or ending with `/`.
    prefix: Vec<u8>,
    /// Own to each worktree.
    git_dir: PathBuf,
    gh: OsString,
    /// Told about pushes, pulls and pull requests, and able to stop them.
    watch: Watch,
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

impl Repo {
    /// `None` when `path` is not inside a working tree.
    pub async fn discover(path: &Path) -> Result<Option<Self>> {
        let path = path.to_owned();
        let Ok(root) = exec::blocking(move || Ok(canonicalize(path)?)).await else {
            return Ok(None);
        };
        if !root.is_dir() {
            return Ok(None);
        }
        // Any folder of a clone can look like a bare repository, with settings that name programs
        // to run. Only what `.git` leads to is one that the user made.
        let run = Run::git(&root)
            .args(["-c", "safe.bareRepository=explicit"])
            .args(["rev-parse", "--is-inside-work-tree"]);
        let command = run.describe();
        let output = run.output().await?;
        if !output.ok() {
            let refusals = ["not a git repository", "safe.bareRepository"];
            if refusals.iter().any(|sign| output.stderr.contains(sign)) {
                return Ok(None);
            }
            return Err(exec::failure(command, &output));
        }
        // "false" inside a bare repository or a `.git` folder.
        if output.stdout.trim_ascii() != b"true" {
            return Ok(None);
        }
        let ask = |question: &'static str| {
            let run = Run::git(&root).args(["rev-parse", question]);
            async move { Ok::<_, GitError>(without_newline(run.stdout().await?)) }
        };
        Ok(Some(Self {
            top: path_of(&ask("--show-toplevel").await?),
            prefix: ask("--show-prefix").await?,
            git_dir: path_of(&ask("--absolute-git-dir").await?),
            gh: "gh".into(),
            watch: Watch::default(),
            root,
        }))
    }

    /// Makes a folder a repository of its own, without a commit.
    pub async fn init(path: &Path) -> Result<()> {
        let path = path.to_owned();
        exec::finish(async move { history::init(&path).await }).await
    }

    /// `git init`, a README and a first commit.
    pub async fn create(path: &Path) -> Result<Self> {
        let path = path.to_owned();
        exec::finish(async move { history::create(&path).await }).await
    }

    /// Where [`Repo::clone`] puts the copy.
    pub fn clone_target(url: &str, parent: &Path) -> Result<PathBuf> {
        Ok(parent.join(remote::folder_name(url.trim())?))
    }

    /// Clones into `parent/<name from url>`.
    pub async fn clone(url: &str, parent: &Path) -> Result<Self> {
        Self::clone_watched(url, parent, Watch::default()).await
    }

    /// Like [`Repo::clone`], told how far the transfer is and stopped when `watch` says so.
    /// A stopped clone removes the folder it started.
    pub async fn clone_watched(url: &str, parent: &Path, watch: Watch) -> Result<Self> {
        let (url, parent) = (url.trim().to_owned(), parent.to_owned());
        exec::finish(async move { remote::clone(&url, &parent, &watch).await }).await
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The same repository, whose pushes, pulls and pull request creations tell `watch`
    /// what they do and stop when it says so.
    #[must_use]
    pub fn watched(mut self, watch: Watch) -> Self {
        self.watch = watch;
        self
    }

    fn git(&self) -> Run {
        Run::git(&self.root)
    }

    /// See [`exec::silent`].
    fn silent(&self) -> Run {
        exec::silent(&self.root)
    }

    async fn open(path: &Path) -> Result<Self> {
        match Self::discover(path).await? {
            Some(repo) => Ok(repo),
            None => invalid(format!("{} is not a git repository.", path.display())),
        }
    }

    /// The commit a revision points to, `None` when it does not exist.
    async fn commit_id(&self, revision: &str) -> Result<Option<String>> {
        // `--end-of-options` keeps a revision starting with a dash from being an option.
        let output = self
            .git()
            .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
            .arg(format!("{revision}^{{commit}}"))
            .output()
            .await?;
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Ok((output.ok() && !id.is_empty()).then_some(id))
    }

    /// `None` before the first commit.
    async fn head(&self) -> Result<Option<String>> {
        self.commit_id("HEAD").await
    }

    async fn empty_tree(&self) -> Result<String> {
        self.silent()
            .args(["hash-object", "-t", "tree", "--stdin"])
            .line()
            .await
    }

    /// Something git is in the middle of, in words.
    async fn unfinished(&self) -> Option<&'static str> {
        const MARKS: &[(&str, &str)] = &[
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
        ];
        for (file, name) in MARKS {
            if self.has_mark(file).await {
                return Some(name);
            }
        }
        None
    }

    /// Like [`Repo::unfinished`], when git refuses to commit only some files.
    async fn whole_commit_only(&self) -> Option<&'static str> {
        if self.has_mark("MERGE_HEAD").await || self.has_mark("CHERRY_PICK_HEAD").await {
            self.unfinished().await
        } else {
            None
        }
    }

    async fn has_mark(&self, file: &str) -> bool {
        tokio::fs::symlink_metadata(self.git_dir.join(file))
            .await
            .is_ok()
    }

    #[cfg(test)]
    fn with_gh(mut self, program: &Path) -> Self {
        self.gh = program.into();
        self
    }
}

/// Only the newline git adds: a folder name may end with one too.
fn without_newline(mut line: Vec<u8>) -> Vec<u8> {
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    line
}

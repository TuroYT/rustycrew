//! Clone, push and pull.

use crate::exec::{CLONE, Run, SLOW, failure, finish};
use crate::files::lossy;
use crate::{GitError, Repo, Result, invalid};
use std::path::Path;

/// Where the current branch goes and comes from.
struct Tracking {
    /// Name of a remote, or a URL.
    remote: String,
    /// Full name of the branch over there.
    reference: String,
}

pub(crate) async fn clone(url: &str, parent: &Path) -> Result<Repo> {
    let name = folder_name(url)?;
    if !parent.is_dir() {
        return invalid(format!("The folder {} does not exist.", parent.display()));
    }
    let target = parent.join(name);
    if tokio::fs::symlink_metadata(&target).await.is_ok() {
        return invalid(format!("{} already exists.", target.display()));
    }
    if let Err(error) = clone_into(url, parent, name).await {
        // The machine may only be set up for the other protocol.
        let Some(other) = other_protocol(url).filter(|_| is_access_error(&error)) else {
            return Err(error);
        };
        tracing::info!("clone refused, trying the other protocol");
        if clone_into(&other, parent, name).await.is_err() {
            return Err(error);
        }
    }
    Repo::open(&target).await
}

async fn clone_into(url: &str, parent: &Path, name: &str) -> Result<()> {
    Run::git(parent)
        .args(["clone", "--quiet", "--", url, name])
        .timeout(CLONE)
        .stdout()
        .await
        .map(drop)
}

fn folder_name(url: &str) -> Result<&str> {
    let path = url.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let path = path.trim_end_matches('/');
    let name = path.rsplit(['/', ':', '\\']).next().unwrap_or_default();
    let is_host = path.ends_with(&format!("://{name}"));
    if name.is_empty() || name == "." || name == ".." || is_host || name.contains('\0') {
        return invalid("This is not the address of a repository.");
    }
    Ok(name)
}

/// The SSH form of a GitHub HTTPS address, and the reverse.
fn other_protocol(url: &str) -> Option<String> {
    let path = |prefixes: &[&str]| prefixes.iter().find_map(|prefix| url.strip_prefix(prefix));
    if let Some(path) = path(&["git@github.com:", "ssh://git@github.com/"]) {
        return Some(format!("https://github.com/{path}"));
    }
    path(&["https://github.com/"]).map(|path| format!("git@github.com:{path}"))
}

fn is_access_error(error: &GitError) -> bool {
    let GitError::Failed { message, .. } = error else {
        return false;
    };
    [
        "Permission denied",
        "Host key verification failed",
        "could not read Username",
        "could not read Password",
        "Authentication failed",
    ]
    .iter()
    .any(|sign| message.contains(sign))
}

impl Repo {
    pub(crate) async fn remotes(&self) -> Result<Vec<String>> {
        let output = self.git().arg("remote").stdout().await?;
        Ok(lossy(&output).lines().map(str::to_owned).collect())
    }

    /// `origin`, else the first one.
    pub(crate) async fn main_remote(&self) -> Result<Option<String>> {
        let remotes = self.remotes().await?;
        Ok(remotes
            .iter()
            .find(|remote| *remote == "origin")
            .or(remotes.first())
            .cloned())
    }

    pub(crate) async fn setting(&self, key: &str) -> Result<Option<String>> {
        self.git().args(["config", "--get", key]).maybe_line().await
    }

    async fn tracking(&self, branch: &str) -> Result<Option<Tracking>> {
        let remote = self.setting(&format!("branch.{branch}.remote")).await?;
        let reference = self.setting(&format!("branch.{branch}.merge")).await?;
        Ok(remote
            .zip(reference)
            .map(|(remote, reference)| Tracking { remote, reference }))
    }

    /// Where `git push` sends this branch.
    pub(crate) async fn push_remote(&self, branch: &str) -> Result<Option<String>> {
        for key in [
            format!("branch.{branch}.pushRemote"),
            "remote.pushDefault".to_owned(),
            format!("branch.{branch}.remote"),
        ] {
            // A branch can track a local one: its remote is then `.`.
            if let Some(remote) = self.setting(&key).await?.filter(|remote| remote != ".") {
                return Ok(Some(remote));
            }
        }
        self.main_remote().await
    }

    /// Sets the upstream on first push. Never forces.
    ///
    /// Always pushes to the branch of the same name: a branch started from `origin/main`
    /// may track it, and must not land there.
    pub async fn push(&self) -> Result<()> {
        let repo = self.clone();
        finish(async move { repo.push_branch().await }).await
    }

    async fn push_branch(&self) -> Result<()> {
        let Some(branch) = self.current_branch().await? else {
            return invalid("HEAD is detached: switch to a branch before pushing.");
        };
        if self.head().await?.is_none() {
            return invalid("There is no commit to push yet.");
        }
        let Some(remote) = self.push_remote(&branch).await? else {
            return invalid("This repository has no remote to push to.");
        };
        let reference = format!("refs/heads/{branch}");
        let set_upstream = match self.tracking(&branch).await? {
            None => true,
            Some(tracking) => {
                tracking.remote == "."
                    || (tracking.remote == remote && tracking.reference != reference)
            }
        };
        let mut run = self.git().args(["push", "--quiet"]).timeout(SLOW);
        if set_upstream {
            run = run.arg("--set-upstream");
        }
        let run = run
            .arg("--")
            .arg(remote)
            .arg(format!("{reference}:{reference}"));
        let command = run.describe();
        let output = run.output().await?;
        if output.ok() {
            return Ok(());
        }
        if output.stderr.contains("(fetch first)") || output.stderr.contains("(non-fast-forward)") {
            return invalid(format!(
                "The remote has commits of `{branch}` that are not here. Pull first."
            ));
        }
        Err(failure(command, &output))
    }

    /// Fast-forward only.
    pub async fn pull(&self) -> Result<()> {
        let repo = self.clone();
        finish(async move { repo.pull_branch().await }).await
    }

    async fn pull_branch(&self) -> Result<()> {
        let Some(branch) = self.current_branch().await? else {
            return invalid("HEAD is detached: switch to a branch before pulling.");
        };
        let Some(tracking) = self.tracking(&branch).await? else {
            return invalid(format!("`{branch}` does not follow a remote branch yet."));
        };
        self.git()
            .args(["fetch", "--quiet", "--", &tracking.remote])
            .arg(&tracking.reference)
            .timeout(SLOW)
            .stdout()
            .await?;
        let Some(new) = self.commit_id("FETCH_HEAD").await? else {
            return invalid("Nothing was fetched from the remote.");
        };
        let lock = crate::checkpoint::tree_lock(&self.top);
        let _alone = lock.write().await;
        let run = self
            .git()
            // By default git overwrites ignored files that the new commits contain.
            .args(["merge", "--ff-only", "--no-overwrite-ignore", "--quiet"])
            .arg(new)
            .timeout(SLOW);
        let command = run.describe();
        let output = run.output().await?;
        if output.ok() {
            return Ok(());
        }
        if output.stderr.contains("Not possible to fast-forward") {
            return invalid(format!(
                "`{branch}` and its remote both have new commits. Merge or rebase first."
            ));
        }
        Err(failure(command, &output))
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn folder_names() {
        for (url, name) in [
            ("https://github.com/a/b.git", "b"),
            ("https://github.com/a/b/", "b"),
            ("git@github.com:a/b.git", "b"),
            ("host:repo", "repo"),
            ("/srv/git/x.git/", "x"),
            ("/srv/x/.git", "x"),
            ("-odd", "-odd"),
        ] {
            assert_eq!(folder_name(url).unwrap(), name, "{url}");
        }
        for url in ["", "/", "https://github.com", "https://", "a/..", ".git"] {
            assert!(folder_name(url).is_err(), "{url}");
        }
    }

    #[test]
    fn the_other_protocol_exists_for_github_only() {
        assert_eq!(
            other_protocol("git@github.com:a/b.git").as_deref(),
            Some("https://github.com/a/b.git")
        );
        assert_eq!(
            other_protocol("https://github.com/a/b").as_deref(),
            Some("git@github.com:a/b")
        );
        assert_eq!(other_protocol("https://gitlab.com/a/b"), None);
        assert_eq!(other_protocol("https://token@github.com/a/b"), None);
    }
}

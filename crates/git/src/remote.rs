//! Clone, push and pull.

use crate::exec::Watch;
use crate::exec::{CLONE, Run, SLOW, blocking, failure, finish};
use crate::files::lossy;
use crate::text::redact_url;
use crate::{GitError, Repo, Result, invalid};
use rustycrew_platform::files::remove_dir_all;
use std::path::Path;

/// Where the current branch goes and comes from.
struct Tracking {
    /// Name of a remote, or a URL.
    remote: String,
    /// Full name of the branch over there.
    reference: String,
}

pub(crate) async fn clone(url: &str, parent: &Path, watch: &Watch) -> Result<Repo> {
    let name = folder_name(url)?;
    if !parent.is_dir() {
        return invalid(format!("The folder {} does not exist.", parent.display()));
    }
    let target = parent.join(&name);
    if tokio::fs::symlink_metadata(&target).await.is_ok() {
        return invalid(format!("{} already exists.", target.display()));
    }
    watch.step("Cloning");
    if let Err(error) = clone_into(url, parent, &name, watch).await {
        // The machine may only be set up for the other protocol.
        let Some(other) = other_protocol(url).filter(|_| is_access_error(&error)) else {
            return Err(error);
        };
        tracing::info!("clone refused, trying the other protocol");
        if clone_into(&other, parent, &name, watch).await.is_err() {
            return Err(error);
        }
    }
    Repo::open(&target).await
}

async fn clone_into(url: &str, parent: &Path, name: &str, watch: &Watch) -> Result<()> {
    let run = Run::git(parent)
        .args(["clone", "--progress", "--", url, name])
        .timeout(CLONE)
        .watched(watch);
    let command = run.describe();
    match run.output().await {
        Ok(output) if output.ok() => Ok(()),
        // Git removes what it started by itself, and a folder that was there before made
        // it stop at once, so nothing is deleted here.
        Ok(output) => Err(failure(command, &output)),
        // Stopped while running: the half-written folder is ours, it did not exist before.
        Err(error) => {
            remove_partial(&parent.join(name)).await;
            Err(error)
        }
    }
}

async fn remove_partial(target: &Path) {
    let target = target.to_owned();
    let removed = blocking(move || Ok(remove_dir_all(&target)?)).await;
    if let Err(error) = removed {
        tracing::warn!(%error, "could not remove the folder of a failed clone");
    }
}

/// The last part of the path. Never the host: the password in front of it would come along.
pub(crate) fn folder_name(url: &str) -> Result<String> {
    let clean = redact_url(url);
    let (path, ends): (_, &[char]) = match clean.split_once("://") {
        Some((_, rest)) => (
            rest.split_once('/').map_or("", |(_, path)| path),
            &['/', '\\'],
        ),
        None => (clean.as_str(), &['/', '\\', ':']),
    };
    let path = path.trim_end_matches(['/', '\\']);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let path = path.trim_end_matches(['/', '\\']);
    let name = path.rsplit(ends).next().unwrap_or_default();
    if name.is_empty() || name == "." || name == ".." || name.contains('\0') {
        return invalid("This is not the address of a repository.");
    }
    Ok(name.to_owned())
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
        self.watch.step("Pushing");
        let mut run = self
            .git()
            .args(["push", "--progress"])
            .timeout(SLOW)
            .watched(&self.watch);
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

    /// Whether this is a branch of a remote as last fetched, like `origin/main`, and not a
    /// local one.
    pub async fn is_remote_branch(&self, name: &str) -> Result<bool> {
        let remotes = self.remotes().await?;
        let (Some(_), _) = crate::history::split_remote(name, &remotes) else {
            return Ok(false);
        };
        let known = self.commit_id(&format!("refs/remotes/{name}")).await?;
        Ok(known.is_some() && !self.has_branch(name).await?)
    }

    /// The branch of the remote behind a branch: `origin/main` for `main`, and for itself.
    pub async fn remote_branch(&self, name: &str) -> Result<Option<String>> {
        if self.is_remote_branch(name).await? {
            return Ok(Some(name.to_owned()));
        }
        let tracked = self.tracking(name).await?.and_then(|tracking| {
            let branch = tracking.reference.strip_prefix("refs/heads/")?;
            Some(format!("{}/{branch}", tracking.remote))
        });
        let same_name = self
            .main_remote()
            .await?
            .map(|remote| format!("{remote}/{name}"));
        for candidate in [tracked, same_name].into_iter().flatten() {
            if self.is_remote_branch(&candidate).await? {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }

    /// Fetches the branch `base` (`origin/feat`, or `feat` from the main remote) and returns
    /// its name as the remote-tracking branch, `origin/feat`, now at the remote's tip.
    pub async fn fetch_remote_branch(&self, base: &str) -> Result<String> {
        let repo = self.clone();
        let base = base.trim().to_owned();
        finish(async move { repo.fetch_tracking(&base).await }).await
    }

    async fn fetch_tracking(&self, base: &str) -> Result<String> {
        let remotes = self.remotes().await?;
        let (remote, branch) = match crate::history::split_remote(base, &remotes) {
            (Some(remote), branch) => (remote.to_owned(), branch),
            (None, branch) => match self.main_remote().await? {
                Some(remote) => (remote, branch),
                None => return invalid("This repository has no remote to fetch from."),
            },
        };
        self.check_branch_name(branch).await?;
        let target = format!("{remote}/{branch}");
        self.watch.step("Fetching");
        let refspec = format!("+refs/heads/{branch}:refs/remotes/{target}");
        let run = self
            .git_without_foreign_hooks(None)
            .await?
            .args(["fetch", "--progress", "--", &remote])
            .arg(&refspec)
            .timeout(SLOW)
            .watched(&self.watch);
        let command = run.describe();
        let output = run.output().await?;
        if output.ok() {
            return Ok(target);
        }
        if output.stderr.contains("couldn't find remote ref") {
            return invalid(format!("The branch `{branch}` does not exist on {remote}."));
        }
        Err(failure(command, &output))
    }

    /// Fast-forward only. Hooks that are files of the branch do not run.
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
        self.watch.step("Fetching");
        self.git_without_foreign_hooks(None)
            .await?
            .args(["fetch", "--progress", "--", &tracking.remote])
            .arg(&tracking.reference)
            .timeout(SLOW)
            .watched(&self.watch)
            .stdout()
            .await?;
        let Some(new) = self.commit_id("FETCH_HEAD").await? else {
            return invalid("Nothing was fetched from the remote.");
        };
        let lock = crate::checkpoint::tree_lock(&self.top);
        let _alone = lock.write().await;
        self.watch.step("Updating the files");
        let run = self
            .git_without_foreign_hooks(None)
            .await?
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
            ("https://u:p@h.com/a/b", "b"),
            ("https://u:p/w@h.com/b.git", "b"),
            ("ssh://git@h.com:22/a/b:c", "b:c"),
            ("file:///srv/x.git", "x"),
        ] {
            assert_eq!(folder_name(url).unwrap(), name, "{url}");
        }
        for url in [
            "",
            "/",
            "https://github.com",
            "https://",
            "a/..",
            ".git",
            "host:",
            "https://u:p@h.com",
            "https://u:p@h.com/",
            "https://u:p@h.com/.git",
            "https://u:p/w@h.com",
            "https://u:p@h.com//",
            "https://h.com/..",
        ] {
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

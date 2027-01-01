//! Worktrees: one folder per thread, each on its own branch.

use crate::exec::{SLOW, finish};
use crate::files::{lossy, path_of};
use crate::{GitError, Repo, Result, invalid};
use rustycrew_platform::path::canonicalize;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::RwLock;

/// One block of `git worktree list --porcelain`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Listed {
    path: PathBuf,
    head: Option<String>,
    detached: bool,
    locked: bool,
}

impl Repo {
    /// Creates `branch` from `base` in a new worktree at `path`.
    ///
    /// The result is rooted at the same subfolder as this one, if it is not the whole
    /// repository. The new branch follows no remote branch until it is pushed.
    pub async fn worktree_add(&self, path: &Path, branch: &str, base: &str) -> Result<Self> {
        let (repo, path) = (self.clone(), self.root.join(path));
        let (branch, base) = (branch.to_owned(), base.to_owned());
        finish(async move { repo.add(&path, &branch, &base).await }).await
    }

    async fn add(&self, path: &Path, branch: &str, base: &str) -> Result<Self> {
        self.check_branch_name(branch).await?;
        if self.has_branch(branch).await? {
            return invalid(format!("The branch `{branch}` already exists."));
        }
        if self.head().await?.is_none() && self.commit_id(base).await?.is_none() {
            return invalid(
                "This repository has no commit yet. A worktree needs one to start from.",
            );
        }
        let start = self.base_commit(base).await?;
        let lock = self.worktrees_lock().await;
        let _alone = lock.write().await;
        let was_listed = self.is_listed(path).await;
        let added = self
            .git_without_foreign_hooks(Some(path))
            .await?
            .args(["worktree", "add", "--quiet", "--no-track", "-b", branch])
            .arg("--")
            .arg(path)
            .arg(&start)
            .timeout(SLOW)
            .stdout()
            .await;
        if let Err(error) = added {
            // A failing post-checkout hook comes after a complete checkout.
            if was_listed || !self.is_listed(path).await {
                self.remove_new_branch(branch, &start).await;
                return Err(error);
            }
            tracing::warn!(%error, "the worktree was created but a hook failed");
        }
        self.open_worktree(path).await
    }

    /// A new worktree at the current commit, on no branch, for the work of somebody else. No hook
    /// runs: the current branch may already be such work.
    pub(crate) async fn worktree_add_detached(&self, path: &Path) -> Result<Self> {
        let Some(start) = self.head().await? else {
            return invalid(
                "This repository has no commit yet. A worktree needs one to start from.",
            );
        };
        let lock = self.worktrees_lock().await;
        let _alone = lock.write().await;
        let added = self
            .git()
            .args(["worktree", "add", "--quiet", "--detach", "--"])
            .arg(path)
            .arg(start)
            .without_hooks(&self.git_dir)
            .timeout(SLOW)
            .stdout()
            .await;
        added?;
        self.open_worktree(path).await
    }

    async fn open_worktree(&self, path: &Path) -> Result<Self> {
        let root = path.join(path_of(&self.prefix));
        // The folder may not exist at that commit.
        tokio::fs::create_dir_all(&root).await?;
        let mut repo = Self::open(&root).await?;
        repo.gh.clone_from(&self.gh);
        Ok(repo)
    }

    /// Whoever adds or removes a worktree works alone in the repository: git reads the files of
    /// all the others meanwhile, and fails when one of them is only half there.
    pub(crate) async fn worktrees_lock(&self) -> Arc<RwLock<()>> {
        crate::checkpoint::tree_lock(&self.common_dir().await)
    }

    /// The git folder that all worktrees share, resolved.
    pub(crate) async fn common_dir(&self) -> PathBuf {
        // Only a linked worktree has this file. Its path is relative to the folder it is in.
        let common = tokio::fs::read_to_string(self.git_dir.join("commondir")).await;
        let shared = match common {
            Ok(common) => self.git_dir.join(common.trim_end_matches(['\r', '\n'])),
            Err(_) => self.git_dir.clone(),
        };
        resolve(&shared)
    }

    /// Resolves a branch name, local first, or any other revision.
    async fn base_commit(&self, base: &str) -> Result<String> {
        let mut names = vec![format!("refs/heads/{base}"), base.to_owned()];
        if let Some(remote) = self.main_remote().await? {
            names.push(format!("refs/remotes/{remote}/{base}"));
        }
        for name in names {
            if let Some(id) = self.commit_id(&name).await? {
                return Ok(id);
            }
        }
        invalid(format!("The branch `{base}` does not exist."))
    }

    async fn is_listed(&self, path: &Path) -> bool {
        match self.find_worktree(path).await {
            Ok((_, found)) => found.is_some(),
            Err(_) => false,
        }
    }

    /// Git creates the branch before the folder. It is ours as long as nobody moved it.
    async fn remove_new_branch(&self, branch: &str, start: &str) {
        let removed = self
            .git()
            .without_hooks(&self.git_dir)
            .args(["update-ref", "-d"])
            .arg(format!("refs/heads/{branch}"))
            .arg(start)
            .output()
            .await;
        if let Err(error) = removed {
            tracing::warn!(%error, branch, "could not remove the branch of a failed worktree");
        }
    }

    /// Refuses when it holds uncommitted changes or an unfinished merge or rebase, unless
    /// `force`. Keeps the branch.
    ///
    /// Commits that are on no branch, a locked worktree and the main folder are never removed.
    pub async fn worktree_remove(&self, path: &Path, force: bool) -> Result<()> {
        let (repo, path) = (self.clone(), self.root.join(path));
        finish(async move { repo.remove(&path, force).await }).await
    }

    async fn remove(&self, path: &Path, force: bool) -> Result<()> {
        let (main, found) = self.find_worktree(path).await?;
        let Some(worktree) = found else {
            return invalid(format!(
                "{} is not a worktree of this project.",
                path.display()
            ));
        };
        if worktree.path == main {
            return invalid("This is the main folder of the project, not a worktree.");
        }
        if worktree.locked {
            return invalid("This worktree is locked. Run `git worktree unlock` first.");
        }
        let lock = crate::checkpoint::tree_lock(&resolve(&worktree.path));
        let _alone = lock.write().await;
        if !force && worktree.path.exists() {
            refuse_changes(&worktree.path).await?;
        }
        self.refuse_lost_commits(&worktree).await?;
        let lock = self.worktrees_lock().await;
        let _alone_in_all = lock.write().await;
        #[cfg(windows)]
        refuse_open(worktree.path.clone()).await?;
        // Not from our own folder: it may be the one that goes away.
        let mut run = crate::exec::Run::git(&main).args(["worktree", "remove"]);
        if force {
            run = run.arg("--force");
        }
        let removed = run.arg("--").arg(&worktree.path).timeout(SLOW).stdout();
        match removed.await {
            Err(GitError::Failed { message, .. }) if message.contains("use --force") => {
                invalid("This worktree has uncommitted changes.")
            }
            // A program that still writes there makes git stop halfway. It has forgotten the
            // worktree by then, so nobody else could finish.
            Err(error) if !matches!(self.find_worktree(path).await, Ok((_, None))) => Err(error),
            Err(error) => {
                tracing::warn!(%error, "git left a part of the worktree, removing it");
                remove_rest(&worktree.path).await
            }
            Ok(_) => Ok(()),
        }
    }

    async fn refuse_lost_commits(&self, worktree: &Listed) -> Result<()> {
        let Some(head) = worktree.head.as_deref().filter(|_| worktree.detached) else {
            return Ok(());
        };
        let holders = self
            .git()
            .args(["for-each-ref", "--count=1", "--contains", head])
            .args(["refs/heads/", "refs/remotes/", "refs/tags/"])
            .stdout()
            .await?;
        if holders.is_empty() {
            return invalid(
                "This worktree has commits that are on no branch. Create a branch there to keep them, or keep the worktree.",
            );
        }
        Ok(())
    }

    /// The main folder first.
    async fn list_worktrees(&self) -> Result<Vec<Listed>> {
        let list = |options: &'static [&'static str]| {
            self.git()
                .args(["worktree", "list", "--porcelain"])
                .args(options.iter().copied())
        };
        let output = list(&["-z"]).output().await?;
        Ok(if output.ok() {
            parse(&output.stdout, 0)
        } else {
            // Git before 2.36. A path with a newline is then not found, and so refused.
            parse(&list(&[]).stdout().await?, b'\n')
        })
    }

    pub(crate) async fn worktree_paths(&self) -> Result<Vec<PathBuf>> {
        let listed = self.list_worktrees().await?;
        Ok(listed.into_iter().map(|worktree| worktree.path).collect())
    }

    /// The main folder, and the worktree at `path`, whose folder may be gone.
    async fn find_worktree(&self, path: &Path) -> Result<(PathBuf, Option<Listed>)> {
        let listed = self.list_worktrees().await?;
        let main = listed
            .first()
            .map_or_else(|| self.top.clone(), |main| main.path.clone());
        let path = resolve(path);
        // Only a worktree itself, or our folder in it: any other path inside is a mistake.
        let found = listed.into_iter().find(|worktree| {
            let top = resolve(&worktree.path);
            path == top || path == top.join(path_of(&self.prefix))
        });
        Ok((main, found))
    }
}

async fn refuse_changes(path: &Path) -> Result<()> {
    let repo = Repo::open(path).await?;
    if let Some(name) = repo.unfinished().await {
        return invalid(format!("A {name} is in progress in this worktree."));
    }
    let changed = repo.changes().await?.entries.len();
    if changed > 0 {
        return invalid(format!(
            "This worktree has uncommitted changes in {changed} file{}.",
            if changed == 1 { "" } else { "s" }
        ));
    }
    Ok(())
}

/// Windows removes nothing that a program works in. Finding that out halfway would lose a
/// part, so the folder is moved away and back first, which takes the same permission.
#[cfg(windows)]
async fn refuse_open(path: PathBuf) -> Result<()> {
    use rustycrew_platform::files;
    if !path.exists() {
        return Ok(());
    }
    crate::exec::blocking(move || {
        let aside = aside(&path);
        match files::replace(&path, &aside) {
            Ok(()) => Ok(files::replace(&aside, &path)?),
            Err(error) if files::is_in_use(&error) => invalid(format!(
                "A program still works in {}. Close the terminals, editors and agents that use it, then try again.",
                path.display()
            )),
            Err(error) => Err(error.into()),
        }
    })
    .await
}

fn aside(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".removed-{}", std::process::id()));
    path.with_file_name(name)
}

/// Removes the folder of a worktree git no longer knows. It gets another name first: what
/// writes to it by its path then stops being in the way.
async fn remove_rest(path: &Path) -> Result<()> {
    const TRIES: u32 = 10;
    let aside = aside(path);
    let rest = match tokio::fs::rename(path, &aside).await {
        Ok(()) => aside.as_path(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => path,
    };
    for attempt in 1.. {
        match tokio::fs::remove_dir_all(rest).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                if attempt < TRIES {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                } else if rest == path {
                    return Err(error.into());
                } else {
                    tracing::warn!(%error, folder = %rest.display(), "could not remove what is left of a worktree");
                    break;
                }
            }
            _ => break,
        }
    }
    Ok(())
}

/// Follows symlinks in the part of the path that exists.
pub(crate) fn resolve(path: &Path) -> PathBuf {
    if let Ok(real) = canonicalize(path) {
        return real;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => resolve(parent).join(name),
        _ => path.to_owned(),
    }
}

fn parse(output: &[u8], end: u8) -> Vec<Listed> {
    let mut listed: Vec<Listed> = Vec::new();
    for line in output.split(|byte| *byte == end) {
        if let Some(path) = line.strip_prefix(b"worktree ") {
            listed.push(Listed {
                path: path_of(path),
                ..Listed::default()
            });
            continue;
        }
        let Some(current) = listed.last_mut() else {
            continue;
        };
        if let Some(head) = line.strip_prefix(b"HEAD ") {
            current.head = Some(lossy(head));
        } else if line == b"detached" {
            current.detached = true;
        } else if line == b"locked" || line.starts_with(b"locked ") {
            current.locked = true;
        }
    }
    listed
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn listing() {
        let output = b"worktree /a\nb\0HEAD 12\0branch refs/heads/x\0\0worktree /c\0HEAD 34\0detached\0locked why\0\0";
        assert_eq!(
            parse(output, 0),
            [
                Listed {
                    path: "/a\nb".into(),
                    head: Some("12".into()),
                    ..Listed::default()
                },
                Listed {
                    path: "/c".into(),
                    head: Some("34".into()),
                    detached: true,
                    locked: true,
                },
            ]
        );
        assert!(parse(b"", 0).is_empty());
    }
}

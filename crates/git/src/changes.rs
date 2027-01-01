//! Commit, discard and switch branch.

use crate::checkpoint::tree_lock;
use crate::exec::{Run, SLOW, blocking, finish};
use crate::files::{RawPath, Tree, lossy, nul_list, records};
use crate::history::split_remote;
use crate::restore::{delete_files, remove_empty, room_for};
use crate::status::{Entry, select};
use crate::{GitError, Repo, Result, invalid};
use rustycrew_proto::*;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::Path;

impl Repo {
    /// Switches to a local branch, or to a new local one that follows the named remote
    /// branch. Git refuses when it would lose changes, ignored files included. Hooks that are
    /// files of the branch do not run.
    pub async fn switch(&self, branch: &str, create: bool) -> Result<()> {
        let (repo, branch) = (self.clone(), branch.to_owned());
        finish(async move {
            repo.check_branch_name(&branch).await?;
            let lock = tree_lock(&repo.top);
            let _alone = lock.write().await;
            let run = repo
                .git_without_foreign_hooks(None)
                .await?
                .args(["switch", "--quiet", "--no-overwrite-ignore", "--no-guess"])
                .timeout(SLOW);
            let run = if create {
                if repo.has_branch(&branch).await? {
                    return invalid(format!("The branch `{branch}` already exists."));
                }
                run.arg("--create").arg(branch)
            } else {
                repo.switch_to_existing(run, branch).await?
            };
            run.stdout().await.map(drop)
        })
        .await
    }

    async fn switch_to_existing(&self, run: Run, branch: String) -> Result<Run> {
        if self.has_branch(&branch).await? {
            return Ok(run.arg(branch));
        }
        let remotes = self.remotes().await?;
        let (remote, twin) = split_remote(&branch, &remotes);
        if remote.is_some() {
            if self.has_branch(twin).await? {
                return Ok(run.arg(twin));
            }
            let reference = format!("refs/remotes/{branch}");
            if self.commit_id(&reference).await?.is_some() {
                return Ok(run.args(["--track", "--create"]).arg(twin).arg(reference));
            }
        }
        invalid(format!("The branch `{branch}` does not exist."))
    }

    /// `None` stages everything. Runs the user's hooks.
    ///
    /// Other staged changes stay staged. When the commit is refused the index is as before,
    /// except during a merge or for a file removed from git but kept on disk: the chosen
    /// files are then staged.
    pub async fn commit(&self, message: &str, paths: Option<&[String]>) -> Result<Commit> {
        if message.trim().is_empty() {
            return invalid("The commit message is empty.");
        }
        let (repo, message) = (self.clone(), message.to_owned());
        let paths = paths.map(<[String]>::to_vec);
        finish(async move {
            let lock = tree_lock(&repo.top);
            let _reading = lock.read().await;
            repo.commit_changes(message, paths).await
        })
        .await
    }

    async fn commit_changes(&self, message: String, paths: Option<Vec<String>>) -> Result<Commit> {
        let changes = self.changes().await?.entries;
        let partial = paths.is_some();
        let chosen = match paths {
            None => changes,
            Some(paths) => named(&changes, &paths)?,
        };
        self.refuse_markers(&chosen).await?;
        let merging = self.whole_commit_only().await;
        if chosen.is_empty() && merging.is_none() {
            return invalid("There is nothing to commit.");
        }
        if let (true, Some(name)) = (partial, merging) {
            return invalid(format!(
                "A {name} is in progress: commit all files together."
            ));
        }

        let all = touched(&chosen);
        let released = self.on_disk(released(&chosen)).await?;
        let whole = merging.is_some() || !released.is_empty();
        if merging.is_none() {
            self.refuse_other_staged(&all, &released).await?;
        }
        let mut new = BTreeSet::new();
        if whole {
            self.stage(all.difference(&released)).await?;
        } else {
            let conflicted = chosen.iter().filter(|entry| entry.conflicted);
            self.stage(&touched(conflicted)).await?;
            new.extend(
                chosen
                    .iter()
                    .filter(|entry| entry.untracked)
                    .map(|entry| entry.path.clone()),
            );
            self.announce(&new).await?;
        }

        let folder = self.scratch()?;
        let file = folder.path().join("message");
        tokio::fs::write(&file, message).await?;
        let mut run = self
            .git()
            .args(["--literal-pathspecs", "commit", "--quiet"])
            .args(["--cleanup=whitespace", "-F"])
            .arg(file)
            .timeout(SLOW);
        if !whole {
            run = run
                .args(["--only", "--pathspec-from-file=-", "--pathspec-file-nul"])
                .stdin(nul_list(&all));
        }
        if let Err(error) = run.stdout().await {
            self.unstage_new(&new).await;
            return Err(explain_identity(error));
        }
        match self.last_commit().await? {
            Some(commit) => Ok(commit),
            None => invalid("The commit was not created."),
        }
    }

    async fn last_commit(&self) -> Result<Option<Commit>> {
        // Not `commits`, which leaves out a commit without files in our folder.
        let top = Repo {
            root: self.top.clone(),
            prefix: Vec::new(),
            ..self.clone()
        };
        Ok(top.commits(1).await?.pop())
    }

    /// `git commit --only` would add a file again that was taken out of git but kept on
    /// disk. The index has to be committed as it is then, without anything else in it.
    async fn refuse_other_staged(
        &self,
        chosen: &BTreeSet<RawPath>,
        released: &BTreeSet<RawPath>,
    ) -> Result<()> {
        let Some(path) = released.first() else {
            return Ok(());
        };
        let staged = self
            .git()
            .args(["diff", "--cached", "--name-only", "-z", "--no-renames"])
            .args(["--no-relative", "HEAD", "--"])
            .stdout()
            .await?;
        let is_chosen = |staged: &[u8]| {
            staged
                .strip_prefix(self.prefix.as_slice())
                .is_some_and(|staged| chosen.contains(staged))
        };
        match records(&staged).find(|staged| !is_chosen(staged)) {
            Some(other) => invalid(format!(
                "`{}` was removed from git but is still on disk. Commit it together with `{}`, which is staged too.",
                lossy(path),
                lossy(other)
            )),
            None => Ok(()),
        }
    }

    /// Makes the index match the disk for these paths.
    async fn stage<'a>(&self, paths: impl IntoIterator<Item = &'a RawPath>) -> Result<()> {
        let list = nul_list(paths);
        if list.is_empty() {
            return Ok(());
        }
        self.git()
            .args(["update-index", "-z", "--add", "--remove", "--replace"])
            .arg("--stdin")
            .stdin(list)
            .timeout(SLOW)
            .stdout()
            .await
            .map(drop)
    }

    /// Tells git about new files without staging them: `commit --only` then accepts them.
    async fn announce(&self, paths: &BTreeSet<RawPath>) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        self.git()
            .args(["--literal-pathspecs", "add", "--intent-to-add"])
            .args(["--sparse", "--force"])
            .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
            .stdin(nul_list(paths))
            .stdout()
            .await
            .map(drop)
    }

    /// Those of `paths` that are files on disk.
    async fn on_disk(&self, mut paths: BTreeSet<RawPath>) -> Result<BTreeSet<RawPath>> {
        let root = self.root.clone();
        blocking(move || {
            let mut tree = Tree::new(&root);
            paths.retain(|path| tree.look(path).is_some_and(|found| !found.is_dir()));
            Ok(paths)
        })
        .await
    }

    /// Takes back [`Repo::announce`].
    async fn unstage_new(&self, paths: &BTreeSet<RawPath>) {
        if paths.is_empty() {
            return;
        }
        if let Err(error) = self.forget(paths).await {
            tracing::warn!(%error, "could not take new files out of the index");
        }
    }

    /// Removes paths from the index only.
    async fn forget(&self, paths: &BTreeSet<RawPath>) -> Result<()> {
        self.git()
            .args(["update-index", "-z", "--force-remove", "--stdin"])
            .stdin(nul_list(paths))
            .stdout()
            .await
            .map(drop)
    }

    /// A conflicted file is ready once its markers are gone, staged or not.
    async fn refuse_markers(&self, entries: &[Entry]) -> Result<()> {
        let conflicted = touched(entries.iter().filter(|entry| entry.conflicted));
        let root = self.root.clone();
        let unresolved = blocking(move || {
            let mut tree = Tree::new(&root);
            for path in conflicted {
                if tree.look(&path).is_some_and(|found| found.is_file())
                    && has_markers(&tree.full(&path))?
                {
                    return Ok(Some(path));
                }
            }
            Ok(None)
        })
        .await?;
        match unresolved {
            Some(path) => invalid(format!(
                "`{}` still has conflict markers. Resolve them before committing.",
                lossy(&path)
            )),
            None => Ok(()),
        }
    }

    /// Puts files back as they are in HEAD, and deletes those that are not in HEAD. Paths
    /// without changes are ignored. Everything is checked first: a refusal changes nothing.
    ///
    /// A file removed from git but kept on disk goes back to git and keeps its content.
    pub async fn discard(&self, paths: &[String]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let (repo, paths) = (self.clone(), paths.to_vec());
        finish(async move {
            let lock = tree_lock(&repo.top);
            let _alone = lock.write().await;
            repo.discard_changes(&paths).await
        })
        .await
    }

    async fn discard_changes(&self, paths: &[String]) -> Result<()> {
        let changes = self.changes().await?.entries;
        let mut restore = BTreeSet::new();
        let mut delete = BTreeSet::new();
        let mut forget = BTreeSet::new();
        let mut released = BTreeSet::new();
        for path in paths {
            let Some(entry) = select(&changes, path)? else {
                continue;
            };
            if entry.submodule {
                return invalid(format!(
                    "`{path}` is a submodule. Discard its changes from inside it."
                ));
            }
            released.extend(entry.out_of_index().cloned());
            restore.extend(entry.old.clone());
            if entry.in_head {
                restore.insert(entry.path.clone());
                continue;
            }
            delete.insert(entry.path.clone());
            if !entry.untracked {
                forget.insert(entry.path.clone());
            }
        }

        let released = self.on_disk(released).await?;
        restore.retain(|path| !released.contains(path));
        let root = self.root.clone();
        let (planned, room) = (restore.clone(), delete.clone());
        blocking(move || room_for(&mut Tree::new(&root), &planned, &room)).await?;
        if !forget.is_empty() {
            self.forget(&forget).await?;
        }
        delete_files(&self.root, delete).await?;
        self.back_to_head(&released, &["--staged"]).await?;
        let root = self.root.clone();
        let planned = restore.clone();
        blocking(move || {
            let mut tree = Tree::new(&root);
            for path in &planned {
                if tree.look(path).is_some_and(|found| found.is_dir()) {
                    remove_empty(&tree.full(path))?;
                }
            }
            Ok(())
        })
        .await?;
        self.back_to_head(&restore, &["--staged", "--worktree"])
            .await
    }

    async fn back_to_head(&self, paths: &BTreeSet<RawPath>, parts: &[&str]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        self.git()
            .args(["--literal-pathspecs", "restore", "--source=HEAD"])
            .args(parts.iter().copied())
            .args(["--ignore-skip-worktree-bits", "--pathspec-from-file=-"])
            .arg("--pathspec-file-nul")
            .stdin(nul_list(paths))
            .timeout(SLOW)
            .stdout()
            .await
            .map(drop)
    }
}

/// The entries of `paths`, each once.
fn named(changes: &[Entry], paths: &[String]) -> Result<Vec<Entry>> {
    let mut chosen: Vec<Entry> = Vec::new();
    for path in paths {
        match select(changes, path)? {
            Some(entry) if chosen.contains(entry) => {}
            Some(entry) => chosen.push(entry.clone()),
            None => return invalid(format!("`{path}` has no change to commit.")),
        }
    }
    Ok(chosen)
}

/// Every path a set of changes is about, both sides of a rename included.
fn touched<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> BTreeSet<RawPath> {
    entries
        .into_iter()
        .flat_map(|entry| entry.old.iter().chain([&entry.path]))
        .cloned()
        .collect()
}

/// Paths that were taken out of the index, see [`Entry::out_of_index`].
fn released(entries: &[Entry]) -> BTreeSet<RawPath> {
    entries
        .iter()
        .filter_map(Entry::out_of_index)
        .cloned()
        .collect()
}

fn has_markers(file: &Path) -> Result<bool> {
    let mut reader = BufReader::new(std::fs::File::open(file)?);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 {
        if line.starts_with(b"<<<<<<< ") || line.starts_with(b">>>>>>> ") {
            return Ok(true);
        }
        line.clear();
    }
    Ok(false)
}

fn explain_identity(error: GitError) -> GitError {
    match error {
        GitError::Failed { message, .. }
            if message.contains("Please tell me who you are")
                || message.contains("empty ident name") =>
        {
            GitError::Invalid(
                "Git does not know who you are. Run `git config --global user.name \"Your Name\"` and `git config --global user.email you@example.com` on the server.".into(),
            )
        }
        error => error,
    }
}

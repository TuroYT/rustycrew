//! Puts the working tree back to a checkpoint.
//!
//! Everything is planned and checked first, and a safety checkpoint holds every file that
//! is about to change or go, so a refusal touches nothing and nothing is ever lost.

use crate::checkpoint::{Capture, reference, tree_lock};
use crate::exec::{Run, blocking, finish};
use crate::files::{RawPath, Tree, lossy, nul_list, parents, path_of, records};
use crate::{GitError, Repo, Result, invalid};
use rustycrew_platform::files;
use rustycrew_proto::*;
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// What turns the current tree into the wanted one.
#[derive(Default)]
struct Plan {
    write: BTreeSet<RawPath>,
    /// Among `write`, those with no current version.
    create: BTreeSet<RawPath>,
    delete: BTreeSet<RawPath>,
}

impl Repo {
    /// Makes the working tree match a checkpoint: restores, and deletes files created since.
    /// Ignored files stay. HEAD and the index stay.
    ///
    /// The state before is kept as another checkpoint of the thread, `before-restore-<time>`.
    pub async fn restore(&self, thread: &ThreadId, name: &str) -> Result<()> {
        let checkpoint = self.checkpoint_id(thread, name).await?;
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_millis());
        let safety = reference(thread, &format!("before-restore-{millis}"))?;
        let repo = self.clone();
        finish(async move {
            let lock = tree_lock(&repo.top);
            let _alone = lock.write().await;
            repo.restore_commit(&checkpoint, &safety).await
        })
        .await
    }

    async fn restore_commit(&self, checkpoint: &str, safety: &str) -> Result<()> {
        let folder = self.scratch()?;
        let index = folder.path().join("index");
        self.indexed(&index)
            .args(["read-tree", checkpoint])
            .stdout()
            .await?;

        let (in_the_way, blockers) = self.in_the_way(&index).await?;
        let now = self.save(safety, &in_the_way).await?;
        let mut plan = self.plan(&now, checkpoint).await?;
        let kept = self.kept(&plan, &blockers, checkpoint, &index).await?;
        plan.delete.retain(|path| !kept.contains(path));
        self.check(&plan, &now).await?;

        let Plan { write, delete, .. } = plan;
        tracing::info!(
            safety,
            written = write.len(),
            deleted = delete.len(),
            "restoring a checkpoint"
        );
        let applied = async {
            delete_files(&self.root, delete).await?;
            self.write_files(&index, write).await
        };
        applied.await.map_err(|error| {
            GitError::Invalid(format!(
                "The restore stopped before the end: {error}\nThe files as they were before are kept in `{safety}`."
            ))
        })
    }

    /// Current files at the places the checkpoint needs, ignored ones included: they will be
    /// replaced, so the safety checkpoint must hold them. The second set is the part that
    /// stands where the checkpoint has a folder.
    async fn in_the_way(&self, index: &Path) -> Result<(BTreeSet<RawPath>, BTreeSet<RawPath>)> {
        let wanted = self
            .indexed(index)
            .args(["ls-files", "-z"])
            .stdout()
            .await?;
        let root = self.root.clone();
        blocking(move || {
            let mut tree = Tree::new(&root);
            let mut existing = BTreeSet::new();
            let mut blockers = BTreeSet::new();
            for path in records(&wanted) {
                if let Some(blocker) = tree.blocker(path) {
                    blockers.insert(blocker);
                } else if tree.look(path).is_some() {
                    existing.insert(path.to_vec());
                }
            }
            existing.extend(blockers.iter().cloned());
            Ok((existing, blockers))
        })
        .await
    }

    async fn plan(&self, now: &Capture, checkpoint: &str) -> Result<Plan> {
        let changes = self
            .silent()
            .args(["diff-tree", "-r", "-z", "--name-status", "--no-renames"])
            .arg("--relative")
            .args([&now.tree, checkpoint])
            .stdout()
            .await?;
        let mut plan = Plan::default();
        let mut fields = records(&changes);
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            if status == b"D" {
                plan.delete.insert(path.to_vec());
                continue;
            }
            if status == b"A" {
                plan.create.insert(path.to_vec());
            }
            plan.write.insert(path.to_vec());
        }
        Ok(plan)
    }

    /// New files that were in fact there when the checkpoint was made: it left them out for
    /// their size, or they were ignored and an edit of `.gitignore` has revealed them.
    async fn kept(
        &self,
        plan: &Plan,
        blockers: &BTreeSet<RawPath>,
        checkpoint: &str,
        index: &Path,
    ) -> Result<BTreeSet<RawPath>> {
        let mut candidates: BTreeSet<RawPath> = plan.delete.difference(blockers).cloned().collect();
        if candidates.is_empty() {
            return Ok(candidates);
        }
        let mut kept = self.skipped_in(checkpoint).await?;
        candidates.retain(|path| !kept.contains(path));
        kept.extend(self.ignored_then(&candidates, index).await?);
        Ok(kept)
    }

    /// Applies the ignore files of the checkpoint, in a folder holding nothing else.
    async fn ignored_then(
        &self,
        paths: &BTreeSet<RawPath>,
        index: &Path,
    ) -> Result<BTreeSet<RawPath>> {
        let folder = self.scratch()?;
        let shadow = folder.path().join("tree");
        let inside = shadow.join(path_of(&self.prefix));
        tokio::fs::create_dir_all(&inside).await?;
        // Above our folder nothing is restored, so the current rules apply.
        let outer = parents(&self.prefix)
            .map(path_of)
            .filter(|folder| shadow.join(folder) != inside)
            .chain((!self.prefix.is_empty()).then(PathBuf::new));
        for folder in outer {
            let rules = self.top.join(&folder).join(".gitignore");
            match tokio::fs::copy(&rules, shadow.join(&folder).join(".gitignore")).await {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }

        let files = self
            .indexed(index)
            .args(["ls-files", "-z"])
            .stdout()
            .await?;
        let rules: Vec<RawPath> = records(&files)
            .filter(|path| *path == b".gitignore" || path.ends_with(b"/.gitignore"))
            .map(<[u8]>::to_vec)
            .collect();
        let mut target = shadow.clone().into_os_string();
        target.push("/");
        let mut prefix = std::ffi::OsString::from("--prefix=");
        prefix.push(target);
        self.indexed(index)
            .args(["checkout-index", "-z", "--stdin"])
            .arg(prefix)
            .stdin(nul_list(&rules))
            .stdout()
            .await?;

        let output = crate::exec::silent(&inside)
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &shadow)
            .args(["check-ignore", "--no-index", "-z", "--stdin"])
            .stdin(nul_list(paths));
        let command = output.describe();
        let output = output.output().await?;
        match output.code {
            // 1 means that none is ignored.
            Some(0 | 1) => Ok(records(&output.stdout).map(<[u8]>::to_vec).collect()),
            _ => Err(crate::exec::failure(command, &output)),
        }
    }

    /// Refuses a plan that would destroy something the safety checkpoint does not hold.
    async fn check(&self, plan: &Plan, now: &Capture) -> Result<()> {
        let root = self.root.clone();
        let (write, delete) = (plan.write.clone(), plan.delete.clone());
        let (create, skipped) = (plan.create.clone(), now.skipped.clone());
        blocking(move || {
            let mut tree = Tree::new(&root);
            for path in &create {
                if skipped.contains(path) {
                    return invalid(format!(
                        "`{}` cannot be read, so it cannot be backed up before the restore.",
                        lossy(path)
                    ));
                }
                refuse_nested(&mut tree, path)?;
            }
            room_for(&mut tree, &write, &delete)
        })
        .await
    }

    /// Writes files of `index` to the working tree.
    async fn write_files(&self, index: &Path, paths: BTreeSet<RawPath>) -> Result<()> {
        let private = self.clear_the_way(paths.clone()).await?;
        // Attributes first: they tell how the others are written.
        let (attributes, others): (Vec<_>, Vec<_>) = paths
            .into_iter()
            .partition(|path| *path == b".gitattributes" || path.ends_with(b"/.gitattributes"));
        self.write_exactly(index, &attributes).await?;
        let (filtered, exact) = self.split_filtered(others).await?;
        self.write_exactly(index, &exact).await?;
        if let Err(error) = check_out(self.indexed(index), &filtered).await {
            tracing::warn!(%error, "a git filter failed, files are written unfiltered");
            self.write_exactly(index, &filtered).await?;
        }
        make_private(&self.root, private).await
    }

    async fn write_exactly(&self, index: &Path, paths: &[RawPath]) -> Result<()> {
        check_out(self.exactly(self.indexed(index)).await?, paths).await
    }

    /// Removes the empty folders standing where a file goes. Returns the files only their
    /// owner may read, a detail git does not record.
    async fn clear_the_way(&self, paths: BTreeSet<RawPath>) -> Result<Vec<RawPath>> {
        let root = self.root.clone();
        blocking(move || {
            let mut tree = Tree::new(&root);
            let mut private = Vec::new();
            for path in paths {
                match tree.look(&path) {
                    Some(found) if found.is_dir() => remove_empty(&tree.full(&path))?,
                    Some(found) if found.is_file() && is_private(&found) => private.push(path),
                    _ => {}
                }
            }
            Ok(private)
        })
        .await
    }
}

async fn check_out(run: Run, paths: &[RawPath]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    run.args(["checkout-index", "--force", "-z", "--stdin"])
        .stdin(nul_list(paths))
        .stdout()
        .await
        .map(drop)
}

/// A repository created inside the project since then is not ours to write into.
fn refuse_nested(tree: &mut Tree, path: &[u8]) -> Result<()> {
    for parent in parents(path) {
        let git = [parent, b"/.git"].concat();
        if tree.look(&git).is_some() {
            return invalid(format!(
                "`{}` is now a git repository of its own. Move it away before restoring `{}`.",
                lossy(parent),
                lossy(path)
            ));
        }
    }
    Ok(())
}

/// Checks that each path of `write` can be written once `delete` is gone, without
/// destroying anything else: git itself would silently remove what stands in the way.
pub(crate) fn room_for(
    tree: &mut Tree,
    write: &BTreeSet<RawPath>,
    delete: &BTreeSet<RawPath>,
) -> Result<()> {
    for path in write {
        if let Some(blocker) = tree.blocker(path)
            && !delete.contains(&blocker)
        {
            return invalid(format!(
                "`{}` stands where the folder of `{}` has to be. Move it away first.",
                lossy(&blocker),
                lossy(path)
            ));
        }
        if tree.look(path).is_some_and(|found| found.is_dir())
            && let Some(extra) = first_other(tree, path, delete)?
        {
            return invalid(format!(
                "`{}` is now a folder that holds `{}`. Move it away first.",
                lossy(path),
                lossy(&extra)
            ));
        }
    }
    Ok(())
}

/// The first file under `folder` that is not in `known`.
fn first_other(tree: &Tree, folder: &[u8], known: &BTreeSet<RawPath>) -> Result<Option<RawPath>> {
    for entry in tree.full(folder).read_dir()? {
        let entry = entry?;
        let path = [folder, b"/", entry.file_name().as_encoded_bytes()].concat();
        let other = if entry.file_type()?.is_dir() {
            first_other(tree, &path, known)?
        } else {
            (!known.contains(&path)).then_some(path)
        };
        if other.is_some() {
            return Ok(other);
        }
    }
    Ok(None)
}

/// Deletes files and symlinks, then the folders this leaves empty.
pub(crate) async fn delete_files(root: &Path, paths: BTreeSet<RawPath>) -> Result<()> {
    let root = root.to_owned();
    blocking(move || {
        let mut tree = Tree::new(&root);
        // The last path first, so that inner folders are emptied before outer ones.
        for path in paths.iter().rev() {
            if tree.look(path).is_none_or(|found| found.is_dir()) {
                continue;
            }
            if let Err(error) = files::remove_file(&tree.full(path))
                && error.kind() != ErrorKind::NotFound
            {
                return invalid(format!("Could not delete `{}`: {error}", lossy(path)));
            }
            let mut folders: Vec<_> = parents(path).collect();
            while let Some(folder) = folders.pop() {
                // Fails when something is left inside, which is the point.
                if std::fs::remove_dir(tree.full(folder)).is_err() {
                    break;
                }
            }
        }
        Ok(())
    })
    .await
}

/// Removes a folder that holds nothing but empty folders.
pub(crate) fn remove_empty(folder: &Path) -> std::io::Result<()> {
    for entry in folder.read_dir()? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            remove_empty(&entry.path())?;
        }
    }
    std::fs::remove_dir(folder)
}

#[cfg(unix)]
fn is_private(found: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    found.permissions().mode() & 0o077 == 0
}

#[cfg(not(unix))]
fn is_private(_: &std::fs::Metadata) -> bool {
    false
}

#[cfg(unix)]
async fn make_private(root: &Path, paths: Vec<RawPath>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root = root.to_owned();
    blocking(move || {
        let mut tree = Tree::new(&root);
        for path in paths {
            let Some(found) = tree.look(&path).filter(|found| found.is_file()) else {
                continue;
            };
            let mut permissions = found.permissions();
            permissions.set_mode(permissions.mode() & 0o700);
            std::fs::set_permissions(tree.full(&path), permissions)?;
        }
        Ok(())
    })
    .await
}

#[cfg(not(unix))]
async fn make_private(_: &Path, _: Vec<RawPath>) -> Result<()> {
    Ok(())
}

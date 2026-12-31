//! Hidden snapshots of the working tree.
//!
//! A checkpoint is a commit without parent under `refs/rustycrew/<thread>/<name>`. It is
//! built in an index of our own, kept next to the user's one so that the next checkpoint
//! only reads files that changed. Files are stored byte for byte, line endings included,
//! except those a filter such as Git LFS handles.

use crate::exec::{Run, blocking, finish};
use crate::files::{RawPath, Tree, nul_list, records};
use crate::text::{decode, encode};
use crate::{GitError, Repo, Result, invalid};
use rustycrew_platform::files;
use rustycrew_proto::*;
use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::RwLock;

const ROOT: &str = "refs/rustycrew";
const TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Untracked files above this are left out. Each version of a file in a checkpoint stays in the
/// repository, so a folder of renders or photos would fill the disk a second time. The limit is
/// for one file and not for their sum: a file must not come and go between two checkpoints
/// because of the others, or the turn would seem to have made or deleted it.
pub(crate) const LARGEST_COPY: u64 = 1000 * 1000;
const SKIPPED: &str = "skipped ";
const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "RustyCrew"),
    ("GIT_AUTHOR_EMAIL", "rustycrew@localhost"),
    ("GIT_COMMITTER_NAME", "RustyCrew"),
    ("GIT_COMMITTER_EMAIL", "rustycrew@localhost"),
];

/// The working tree as git objects.
pub(crate) struct Capture {
    pub tree: String,
    /// Files on disk that are not in `tree`: too large, or unreadable.
    pub skipped: BTreeSet<RawPath>,
}

/// Which files go into a capture.
struct Selection {
    kept: BTreeSet<RawPath>,
    skipped: BTreeSet<RawPath>,
}

impl Repo {
    /// Snapshots the working tree (untracked files included, ignored ones not) under
    /// `refs/rustycrew/<thread>/<name>` without touching the index, HEAD or any branch.
    ///
    /// Untracked files over 1 MB are left out, and a restore leaves them alone.
    pub async fn checkpoint(&self, thread: &ThreadId, name: &str) -> Result<()> {
        let reference = reference(thread, name)?;
        let repo = self.clone();
        finish(async move {
            let lock = tree_lock(&repo.top);
            let _reading = lock.read().await;
            // Two checkpoints can write the same object at once, which Windows refuses to
            // the second one. The object is there by then, so trying again succeeds.
            let mut retries = 2;
            loop {
                match repo.save(&reference, &BTreeSet::new()).await {
                    Err(GitError::Failed { message, .. })
                        if retries > 0 && message.contains("unable to write") =>
                    {
                        retries -= 1;
                    }
                    saved => break saved.map(drop),
                }
            }
        })
        .await
    }

    pub async fn has_checkpoint(&self, thread: &ThreadId, name: &str) -> Result<bool> {
        Ok(self.commit_id(&reference(thread, name)?).await?.is_some())
    }

    pub async fn drop_checkpoints(&self, thread: &ThreadId) -> Result<()> {
        let folder = thread_folder(thread)?;
        let references = self
            .silent()
            .args(["for-each-ref", "--format=delete %(refname)"])
            .arg(format!("{folder}/"))
            .stdout()
            .await?;
        if references.is_empty() {
            return Ok(());
        }
        self.silent()
            .args(["update-ref", "--stdin"])
            .stdin(references)
            .stdout()
            .await
            .map(drop)
    }

    /// The commit behind a checkpoint.
    pub(crate) async fn checkpoint_id(&self, thread: &ThreadId, name: &str) -> Result<String> {
        match self.commit_id(&reference(thread, name)?).await? {
            Some(id) => Ok(id),
            None => invalid(format!("The checkpoint `{name}` does not exist.")),
        }
    }

    /// Captures and stores under `reference`. `extra` paths are kept even when ignored or large.
    pub(crate) async fn save(&self, reference: &str, extra: &BTreeSet<RawPath>) -> Result<Capture> {
        let capture = self.capture(extra).await?;
        let mut message = String::from("RustyCrew checkpoint\n\n");
        for path in &capture.skipped {
            message.push_str(SKIPPED);
            message.push_str(&encode(path));
            message.push('\n');
        }
        let commit = IDENTITY
            .iter()
            .fold(self.silent(), |run, (key, value)| run.env(*key, *value))
            .args(["commit-tree", "--no-gpg-sign", "-F", "-"])
            .arg(&capture.tree)
            .stdin(message)
            .line()
            .await?;
        self.silent()
            .args(["update-ref", "--no-deref", reference])
            .arg(commit)
            .stdout()
            .await?;
        Ok(capture)
    }

    /// Files that were on disk but left out when this checkpoint was made.
    pub(crate) async fn skipped_in(&self, checkpoint: &str) -> Result<BTreeSet<RawPath>> {
        let commit = self
            .silent()
            .args(["cat-file", "commit", checkpoint])
            .stdout()
            .await?;
        Ok(String::from_utf8_lossy(&commit)
            .lines()
            .filter_map(|line| decode(line.strip_prefix(SKIPPED)?))
            .collect())
    }

    async fn capture(&self, extra: &BTreeSet<RawPath>) -> Result<Capture> {
        let folder = self.scratch()?;
        let cache = self.cached_index();
        let mut probe = false;
        let mut attempt = 0;
        let (index, selection) = loop {
            attempt += 1;
            let index = folder.path().join(format!("index-{attempt}"));
            if attempt == 1 {
                copy_index(cache.clone(), index.clone()).await?;
            }
            let selection = self.select_files(extra.clone(), probe).await?;
            match self.fill(&index, &selection.kept).await {
                Ok(()) => break (index, selection),
                // A damaged index of ours, a file that vanished meanwhile or one we may not
                // read: start over without the first, and check the last.
                Err(error @ GitError::Failed { .. }) if attempt < 4 => {
                    tracing::debug!(%error, "checkpoint attempt failed");
                    probe = true;
                }
                Err(error) => return Err(error),
            }
        };
        if let Some(first) = selection.skipped.first() {
            tracing::info!(
                files = selection.skipped.len(),
                first = %String::from_utf8_lossy(first),
                "left out of the checkpoint: larger than 1 MB or unreadable"
            );
        }
        // Even this one reads recent files again, through their filter unless told not to.
        let run = self.exactly(self.indexed(&index)).await?;
        let tree = run.arg("write-tree").line().await?;
        let kept = blocking(move || Ok(files::replace(&index, &cache)?)).await;
        if let Err(error) = kept {
            tracing::debug!(%error, "could not keep the checkpoint index");
        }
        Ok(Capture {
            tree,
            skipped: selection.skipped,
        })
    }

    /// A folder for temporary files, on the same disk as the repository.
    pub(crate) fn scratch(&self) -> Result<TempDir> {
        Ok(tempfile::Builder::new()
            .prefix("rustycrew-tmp-")
            .tempdir_in(&self.git_dir)?)
    }

    /// One per scope: two projects in one repository would otherwise undo each other's work.
    fn cached_index(&self) -> PathBuf {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        self.prefix.hash(&mut hasher);
        self.git_dir
            .join(format!("rustycrew-index-{:016x}", hasher.finish()))
    }

    async fn select_files(&self, extra: BTreeSet<RawPath>, probe: bool) -> Result<Selection> {
        let listing = self.listing().await?;
        let root = self.root.clone();
        blocking(move || {
            let mut tree = Tree::new(&root);
            let mut selection = Selection {
                kept: BTreeSet::new(),
                skipped: BTreeSet::new(),
            };
            let forced = listing.tracked.into_iter().chain(extra);
            let candidates = forced
                .map(|path| (path, true))
                .chain(listing.untracked.into_iter().map(|path| (path, false)));
            for (path, forced) in candidates {
                let Some(found) = tree.look(&path).filter(|found| !found.is_dir()) else {
                    continue;
                };
                let is_kind_of_git =
                    found.is_file() || found.is_symlink() && !is_folder_link(&found);
                if !is_kind_of_git || selection.kept.contains(&path) {
                    continue;
                }
                let large = !forced && found.len() > LARGEST_COPY;
                let unreadable = probe && found.is_file() && File::open(tree.full(&path)).is_err();
                if large || unreadable {
                    selection.skipped.insert(path);
                } else {
                    selection.kept.insert(path);
                }
            }
            Ok(selection)
        })
        .await
    }

    /// Makes the index hold exactly `files`, as they are on disk.
    async fn fill(&self, index: &Path, files: &BTreeSet<RawPath>) -> Result<()> {
        let present = self
            .indexed(index)
            .args(["ls-files", "-z"])
            .stdout()
            .await?;
        let gone: Vec<RawPath> = records(&present)
            .map(<[u8]>::to_vec)
            .filter(|path| !files.contains(path))
            .collect();
        let update = ["update-index", "-z", "--add", "--remove", "--replace"];
        if !gone.is_empty() {
            self.indexed(index)
                .args(["update-index", "-z", "--force-remove", "--stdin"])
                .stdin(nul_list(&gone))
                .stdout()
                .await?;
        }
        let (filtered, exact) = self.split_filtered(files.iter().cloned().collect()).await?;
        self.exactly(self.indexed(index))
            .await?
            .args(update)
            .arg("--stdin")
            .stdin(nul_list(&exact))
            .stdout()
            .await?;
        if filtered.is_empty() {
            return Ok(());
        }
        let run = |run: Run| {
            run.args(update)
                .arg("--stdin")
                .stdin(nul_list(&filtered))
                .stdout()
        };
        if let Err(error) = run(self.indexed(index)).await {
            // The filter program is missing or fails: keep the bytes as they are.
            tracing::warn!(%error, "a git filter failed, files are stored unfiltered");
            run(self.exactly(self.indexed(index)).await?).await?;
        }
        Ok(())
    }

    /// Silent git with another index.
    pub(crate) fn indexed(&self, index: &Path) -> Run {
        self.silent().env("GIT_INDEX_FILE", index).timeout(TIMEOUT)
    }

    /// Turns off every conversion of file contents, line endings above all: attributes are
    /// read from an empty tree instead of `.gitattributes`.
    pub(crate) async fn exactly(&self, run: Run) -> Result<Run> {
        Ok(run
            .env("GIT_ATTR_SOURCE", self.empty_tree().await?)
            .args(["-c", "core.autocrlf=false"])
            .args(["-c", "core.attributesFile=/dev/null"]))
    }

    /// Paths with a `filter` attribute, then all others.
    pub(crate) async fn split_filtered(
        &self,
        paths: Vec<RawPath>,
    ) -> Result<(Vec<RawPath>, Vec<RawPath>)> {
        if paths.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let output = self
            .silent()
            .args(["check-attr", "-z", "--stdin", "filter"])
            .stdin(nul_list(&paths))
            .timeout(TIMEOUT)
            .stdout()
            .await?;
        let mut filters: HashMap<&[u8], &[u8]> = HashMap::new();
        let mut fields = output.split(|byte| *byte == 0);
        while let (Some(path), Some(_), Some(value)) = (fields.next(), fields.next(), fields.next())
        {
            filters.insert(path, value);
        }
        Ok(paths.into_iter().partition(|path| {
            !matches!(
                filters.get(path.as_slice()).copied(),
                None | Some(b"unspecified" | b"unset" | b"set")
            )
        }))
    }
}

/// Windows links folders in ways that git takes for folders, `node_modules` of pnpm for
/// example. They are not files to keep, and what is behind them is somewhere else.
#[cfg(windows)]
fn is_folder_link(found: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::FileTypeExt;
    found.file_type().is_symlink_dir()
}

/// Elsewhere a link is a file for git.
#[cfg(not(windows))]
fn is_folder_link(_: &std::fs::Metadata) -> bool {
    false
}

/// `None` when there is nothing to copy. The time of the copy must stay the one of the
/// original: git compares it with the files to know which ones it has to read again.
pub(crate) async fn copy_index(from: PathBuf, to: PathBuf) -> Result<()> {
    blocking(move || {
        let mut source = match File::open(&from) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let modified = source.metadata()?.modified()?;
        let mut target = File::create_new(&to)?;
        std::io::copy(&mut source, &mut target)?;
        target.set_modified(modified)?;
        Ok(())
    })
    .await
}

fn thread_folder(thread: &ThreadId) -> Result<String> {
    component(thread.as_str()).map(|thread| format!("{ROOT}/{thread}"))
}

pub(crate) fn reference(thread: &ThreadId, name: &str) -> Result<String> {
    Ok(format!("{}/{}", thread_folder(thread)?, component(name)?))
}

/// Any text as one part of a reference name.
fn component(text: &str) -> Result<String> {
    let encoded = encode(text.as_bytes());
    // A loose reference is a file, plus `.lock` while it is written.
    if encoded.is_empty() || encoded.len() > 240 {
        return invalid("A checkpoint name must have between 1 and 240 characters.");
    }
    Ok(encoded)
}

/// Checkpoints share the working tree; what rewrites it waits for them and works alone.
/// The folder can also be the one git keeps a repository in, see [`Repo::worktrees_lock`].
pub(crate) fn tree_lock(top: &Path) -> Arc<RwLock<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Weak<RwLock<()>>>>> =
        LazyLock::new(Mutex::default);
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(lock) = locks.get(top).and_then(Weak::upgrade) {
        return lock;
    }
    locks.retain(|_, lock| lock.strong_count() > 0);
    let lock = Arc::default();
    locks.insert(top.to_owned(), Arc::downgrade(&lock));
    lock
}

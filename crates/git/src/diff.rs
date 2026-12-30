//! Diffs of the working tree, commits and checkpoints.

use crate::checkpoint::copy_index;
use crate::exec::{Run, blocking};
use crate::files::{RawPath, Tree, lossy, nul_list, records};
use crate::patch::{self, Limits};
use crate::{Compare, Repo, Result, invalid, text};
use rustycrew_proto::*;
use std::collections::BTreeSet;
use std::fs::File;
use std::path::PathBuf;
use tempfile::TempDir;
use tokio::sync::{Semaphore, SemaphorePermit};

pub(crate) mod lines;

/// Beyond this git is stopped; the list of files comes before the patches, so it is complete.
const READ_LIMIT: usize = 32 * 1024 * 1024;

/// Files above this are not read.
pub(crate) const HUGE: u64 = 50 * 1000 * 1000;

/// Untracked content one diff reads, smallest files first. To find renames git holds all of it
/// in memory at once, so a folder of renders or photos would cost gigabytes.
pub(crate) const UNTRACKED_BUDGET: u64 = 64 * 1000 * 1000;

/// Diffs that run at the same time, all repositories together. Each one reads whole files.
static RUNNING: Semaphore = Semaphore::const_new(2);

/// What to hand to `git diff`.
struct Sides {
    /// One revision to compare it with the working tree, or two.
    revisions: Vec<String>,
    /// An index that also announces untracked files.
    index: Option<TempIndex>,
    /// Untracked files too large or impossible to read.
    left_out: Vec<RawPath>,
    /// Held until git is done.
    _turn: Option<SemaphorePermit<'static>>,
}

struct TempIndex {
    path: PathBuf,
    /// Deleted on drop.
    _folder: TempDir,
}

impl Repo {
    /// Files over 400 KB of patch, and all files once 4 MB are reached, come without the
    /// end of their patch and are marked as truncated. Counts are always complete.
    pub async fn diff(&self, compare: &Compare, ignore_whitespace: bool) -> Result<Diff> {
        let sides = self.sides(compare).await?;
        let mut run = self.diff_run(&sides);
        if ignore_whitespace {
            run = run.arg("--ignore-all-space");
        }
        let run = run
            .args(["--raw", "--numstat", "--patch", "-z"])
            .args(&sides.revisions)
            .arg("--")
            .limit(READ_LIMIT);
        let command = run.describe();
        let output = run.output().await?;
        if !output.ok() && !output.truncated {
            return Err(crate::exec::failure(command, &output));
        }
        let mut files = patch::parse(&output.stdout, output.truncated, &Limits::DEFAULT);
        files.extend(sides.left_out.iter().map(|path| FileDiff {
            path: lossy(path),
            old_path: None,
            kind: ChangeKind::Added,
            binary: false,
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
            truncated: true,
        }));
        Ok(Diff { files })
    }

    /// What [`Repo::diff`] adds up to, without reading any patch. Untracked files too large to
    /// read count as files and add no line, as in the diff.
    pub async fn diff_totals(&self, compare: &Compare) -> Result<DiffTotals> {
        let sides = self.sides(compare).await?;
        let run = self
            .diff_run(&sides)
            .args(["--numstat", "-z"])
            .args(&sides.revisions)
            .arg("--")
            .limit(READ_LIMIT);
        let command = run.describe();
        let output = run.output().await?;
        if !output.ok() && !output.truncated {
            return Err(crate::exec::failure(command, &output));
        }
        let (files, additions, deletions) = patch::totals(&output.stdout);
        let left_out = u32::try_from(sides.left_out.len()).unwrap_or(u32::MAX);
        Ok(DiffTotals {
            base: match compare {
                Compare::Since { base } => Some(base.clone()),
                _ => None,
            },
            files: files.saturating_add(left_out),
            additions,
            deletions,
        })
    }

    /// The same diff as text for a model, cut to `max_bytes` on a line boundary.
    pub async fn diff_text(&self, compare: &Compare, max_bytes: usize) -> Result<String> {
        let sides = self.sides(compare).await?;
        let run = self
            .diff_run(&sides)
            .arg("--patch")
            .args(&sides.revisions)
            .arg("--")
            // One more than needed tells that something is missing.
            .limit(max_bytes.saturating_add(1));
        let command = run.describe();
        let output = run.output().await?;
        if !output.ok() && !output.truncated {
            return Err(crate::exec::failure(command, &output));
        }
        let mut diff = String::new();
        for path in &sides.left_out {
            diff.push_str(&format!(
                "New file {:?}: too large or unreadable, content left out\n",
                lossy(path)
            ));
        }
        diff.push_str(&String::from_utf8_lossy(&output.stdout));
        if diff.len() > max_bytes {
            let end = text::cut(&diff, max_bytes)
                .rfind('\n')
                .map_or(0, |at| at + 1);
            diff.truncate(end);
        }
        Ok(diff)
    }

    /// `git diff` with every setting that changes its format put back to the default.
    fn diff_run(&self, sides: &Sides) -> Run {
        let run = self
            .git()
            .args(["-c", "core.quotePath=false"])
            .args(["-c", "diff.suppressBlankEmpty=false"])
            // Larger files are not read into memory, and shown as binary.
            .args(["-c", &format!("core.bigFileThreshold={HUGE}")])
            .args(["diff", "--no-color", "--no-ext-diff", "--no-textconv"])
            .args(["--find-renames", "--unified=3", "--inter-hunk-context=0"])
            .args(["--src-prefix=a/", "--dst-prefix=b/", "--relative"])
            .args(["--submodule=short", "--ignore-submodules=dirty"]);
        match &sides.index {
            Some(index) => run.env("GIT_INDEX_FILE", &index.path),
            None => run,
        }
    }

    async fn sides(&self, compare: &Compare) -> Result<Sides> {
        // Only a closed semaphore refuses, and this one never closes.
        let turn = RUNNING.acquire().await.ok();
        match compare {
            Compare::Uncommitted => {
                let head = self.head().await?;
                self.working_tree_since(head, turn).await
            }
            Compare::Since { base } => {
                let start = self.fork_point(base).await?;
                self.working_tree_since(start, turn).await
            }
            Compare::Commit { sha } => {
                let Some(commit) = self.commit_id(sha).await? else {
                    return invalid(format!("The commit `{sha}` does not exist."));
                };
                let parent = match self.commit_id(&format!("{commit}^1")).await? {
                    Some(parent) => parent,
                    None => self.empty_tree().await?,
                };
                Ok(Sides::commits(parent, commit, turn))
            }
            Compare::Checkpoints { thread, from, to } => Ok(Sides::commits(
                self.checkpoint_id(thread, from).await?,
                self.checkpoint_id(thread, to).await?,
                turn,
            )),
        }
    }

    /// Where HEAD left `base`. The local and the remote branch are both looked at, because
    /// either may be behind. `None` before the first commit.
    pub(crate) async fn fork_point(&self, base: &str) -> Result<Option<String>> {
        let mut tips = Vec::new();
        let mut names = vec![format!("refs/heads/{base}")];
        if let Some(remote) = self.main_remote().await? {
            names.push(format!("refs/remotes/{remote}/{base}"));
        }
        for name in names {
            tips.extend(self.commit_id(&name).await?);
        }
        if tips.is_empty() {
            tips.extend(self.commit_id(base).await?);
        }
        let Some(head) = self.head().await? else {
            return Ok(None);
        };
        if tips.is_empty() {
            return invalid(format!("The branch `{base}` does not exist."));
        }
        let fork = self
            .git()
            .args(["merge-base", &head])
            .args(tips)
            .maybe_line()
            .await?;
        match fork {
            Some(fork) => Ok(Some(fork)),
            None => invalid(format!("This branch shares no history with `{base}`.")),
        }
    }

    /// Whether `sha` is the full id of a commit HEAD has and `base` has not. Any other way
    /// to name a commit is refused, even when it leads to one.
    pub async fn is_commit_since(&self, sha: &str, base: &str) -> Result<bool> {
        let full = matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit());
        if !full || self.commit_id(sha).await?.as_deref() != Some(sha) {
            return Ok(false);
        }
        let Some(start) = self.fork_point(base).await? else {
            return Ok(false);
        };
        let holds = async |tip: &str| {
            let run = self.git().args(["merge-base", "--is-ancestor", sha, tip]);
            run.maybe_line().await.map(|found| found.is_some())
        };
        Ok(holds("HEAD").await? && !holds(&start).await?)
    }

    async fn working_tree_since(
        &self,
        commit: Option<String>,
        turn: Option<SemaphorePermit<'static>>,
    ) -> Result<Sides> {
        let start = match commit {
            Some(commit) => commit,
            None => self.empty_tree().await?,
        };
        let (untracked, unmerged) = tokio::try_join!(self.untracked(), self.unmerged())?;
        let (announced, left_out) = self.readable(untracked).await?;
        Ok(Sides {
            index: self.index_with(&announced, &unmerged).await?,
            revisions: vec![start],
            left_out,
            _turn: turn,
        })
    }

    async fn unmerged(&self) -> Result<BTreeSet<RawPath>> {
        let output = self
            .git()
            .args(["ls-files", "-z", "--unmerged"])
            .stdout()
            .await?;
        Ok(records(&output)
            .filter_map(|record| {
                let tab = record.iter().position(|byte| *byte == b'\t')?;
                Some(record[tab + 1..].to_vec())
            })
            .collect())
    }

    /// Splits off untracked files that `git diff` could not read, or not in a sane time.
    async fn readable(
        &self,
        paths: BTreeSet<RawPath>,
    ) -> Result<(BTreeSet<RawPath>, Vec<RawPath>)> {
        let root = self.root.clone();
        blocking(move || {
            let mut tree = Tree::new(&root);
            let mut left_out = Vec::new();
            let mut readable = BTreeSet::new();
            let mut files = Vec::new();
            for path in paths {
                let Some(found) = tree.look(&path) else {
                    continue;
                };
                if !found.is_file() {
                    readable.insert(path);
                } else if found.len() > HUGE || File::open(tree.full(&path)).is_err() {
                    left_out.push(path);
                } else {
                    files.push((found.len(), path));
                }
            }
            files.sort_unstable();
            let mut budget = UNTRACKED_BUDGET;
            for (size, path) in files {
                match budget.checked_sub(size) {
                    Some(rest) => {
                        budget = rest;
                        readable.insert(path);
                    }
                    None => left_out.push(path),
                }
            }
            left_out.sort_unstable();
            Ok((readable, left_out))
        })
        .await
    }

    /// A copy of the user's index that also knows new files, and takes conflicted files as
    /// they are on disk: they then show as one normal diff, markers included.
    async fn index_with(
        &self,
        untracked: &BTreeSet<RawPath>,
        unmerged: &BTreeSet<RawPath>,
    ) -> Result<Option<TempIndex>> {
        if untracked.is_empty() && unmerged.is_empty() {
            return Ok(None);
        }
        let folder = self.scratch()?;
        let path = folder.path().join("index");
        copy_index(self.git_dir.join("index"), path.clone()).await?;
        if !unmerged.is_empty() {
            self.indexed(&path)
                .args(["update-index", "-z", "--add", "--remove", "--stdin"])
                .stdin(nul_list(unmerged))
                .stdout()
                .await?;
        }
        if !untracked.is_empty() {
            self.indexed(&path)
                .args(["--literal-pathspecs", "add", "--intent-to-add", "--force"])
                .args(["--ignore-errors", "--pathspec-from-file=-"])
                .arg("--pathspec-file-nul")
                .stdin(nul_list(untracked))
                .stdout()
                .await?;
        }
        Ok(Some(TempIndex {
            path,
            _folder: folder,
        }))
    }
}

impl Sides {
    fn commits(from: String, to: String, turn: Option<SemaphorePermit<'static>>) -> Self {
        Self {
            revisions: vec![from, to],
            index: None,
            left_out: Vec::new(),
            _turn: turn,
        }
    }
}

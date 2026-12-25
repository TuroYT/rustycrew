//! Branches and commits, and the birth of a repository.

use crate::exec::Run;
use crate::files::{lossy, path_of, records};
use crate::{Repo, Result, invalid};
use rustycrew_proto::*;
use std::collections::BTreeSet;
use std::path::Path;

/// Branches in a page when the client does not say.
pub const DEFAULT_PAGE: u32 = 50;
/// The most branches in a page.
pub const MAX_PAGE: u32 = 200;

pub(crate) async fn init(path: &Path) -> Result<()> {
    let chosen = Run::git(path)
        .args(["config", "--get", "init.defaultBranch"])
        .maybe_line()
        .await?;
    let mut init = Run::git(path).args(["init", "--quiet"]);
    if chosen.is_none() {
        init = init.arg("--initial-branch=main");
    }
    init.stdout().await?;
    Ok(())
}

pub(crate) async fn create(path: &Path) -> Result<Repo> {
    if tokio::fs::symlink_metadata(path).await.is_ok() {
        let empty = tokio::fs::read_dir(path)
            .await?
            .next_entry()
            .await?
            .is_none();
        if !empty {
            return invalid(format!(
                "{} already exists and is not empty.",
                path.display()
            ));
        }
    }
    tokio::fs::create_dir_all(path).await?;
    init(path).await?;

    let name = path.file_name().unwrap_or_default().to_string_lossy();
    tokio::fs::write(path.join("README.md"), format!("# {name}\n")).await?;
    Run::git(path)
        .args(["add", "--", "README.md"])
        .stdout()
        .await?;
    // This commit is ours: it needs no signature, and must work before git knows the user.
    let mut commit = Run::git(path);
    for variable in ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"] {
        if !Run::git(path).args(["var", variable]).output().await?.ok() {
            commit = commit
                .args(["-c", "user.name=RustyCrew"])
                .args(["-c", "user.email=rustycrew@localhost"]);
            break;
        }
    }
    commit
        .args(["commit", "--quiet", "--no-gpg-sign", "--no-verify"])
        .args(["-m", "Initial commit"])
        .stdout()
        .await?;
    Repo::open(path).await
}

impl Repo {
    pub async fn default_branch(&self) -> Result<Option<String>> {
        if let Some(remote) = self.main_remote().await? {
            let folder = format!("refs/remotes/{remote}/");
            let target = self
                .git()
                .args(["symbolic-ref", "--quiet"])
                .arg(format!("{folder}HEAD"))
                .maybe_line()
                .await?;
            if let Some(branch) = target.as_deref().and_then(|t| t.strip_prefix(&folder)) {
                return Ok(Some(branch.to_owned()));
            }
        }
        let configured = self
            .git()
            .args(["config", "--get", "init.defaultBranch"])
            .maybe_line()
            .await?;
        for name in configured
            .iter()
            .map(String::as_str)
            .chain(["main", "master"])
        {
            if self.has_branch(name).await? {
                return Ok(Some(name.to_owned()));
            }
        }
        self.current_branch().await
    }

    pub async fn current_branch(&self) -> Result<Option<String>> {
        let head = self
            .git()
            .args(["symbolic-ref", "--quiet", "HEAD"])
            .maybe_line()
            .await?;
        Ok(head.and_then(|head| head.strip_prefix("refs/heads/").map(str::to_owned)))
    }

    /// Local first, then remote ones without a local twin, newest commit first.
    pub async fn branches(&self) -> Result<Vec<Branch>> {
        let format = "%(refname)%00%(symref)%00%(HEAD)%00%(committerdate:unix)%00%(worktreepath)";
        let list = |folder: &'static str| {
            self.git()
                .args(["for-each-ref", "--sort=-committerdate"])
                .arg(format!("--format={format}"))
                .arg(folder)
                .stdout()
        };
        let (local, remote, remotes) =
            tokio::try_join!(list("refs/heads/"), list("refs/remotes/"), self.remotes())?;
        let mut branches = parse_branches(&lossy(&local), "refs/heads/", false);
        let known: BTreeSet<String> = branches.iter().map(|branch| branch.name.clone()).collect();
        branches.extend(
            parse_branches(&lossy(&remote), "refs/remotes/", true)
                .into_iter()
                .filter(|branch| !known.contains(split_remote(&branch.name, &remotes).1)),
        );
        Ok(branches)
    }

    /// One page of [`Repo::branches`] whose name contains `query`: the current branch
    /// first, then the default one, then the order of `branches`. Each branch says whether it
    /// is the default one and which open pull request it has, when `gh` can tell quickly.
    ///
    /// `cursor` is the `next_cursor` of the previous page. `limit` is 0 for
    /// [`DEFAULT_PAGE`], and at most [`MAX_PAGE`].
    pub async fn branch_page(
        &self,
        query: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<BranchPage> {
        let start = match cursor {
            None => 0,
            Some(cursor) => match cursor.parse::<usize>() {
                Ok(start) => start,
                Err(_) => {
                    return invalid("This page of branches is not valid. Load the list again.");
                }
            },
        };
        let size = match limit {
            0 => DEFAULT_PAGE,
            limit => limit.min(MAX_PAGE),
        } as usize;
        let (all, default, remotes, open) = tokio::try_join!(
            self.branches(),
            self.default_branch(),
            self.remotes(),
            async { Ok::<_, crate::GitError>(self.open_pull_requests().await) }
        )?;
        let mut found = matching(all, query);
        for branch in &mut found {
            let short = match branch.remote {
                true => split_remote(&branch.name, &remotes).1.to_owned(),
                false => branch.name.clone(),
            };
            branch.default = default.as_deref() == Some(short.as_str());
            branch.pr = open
                .iter()
                .find(|(head, _)| *head == short)
                .map(|(_, pr)| *pr);
        }
        // Stable: what is not current or default keeps the order of `branches`.
        found.sort_by_key(|branch| (!branch.current, !branch.default));
        Ok(page(found, start, size))
    }

    /// The commits leading to HEAD, newest first; only those that touch our folder when it
    /// is a part of the repository.
    pub async fn commits(&self, limit: u32) -> Result<Vec<Commit>> {
        self.log(None, limit).await
    }

    /// Those that HEAD has and `base` has not: the ones [`Repo::is_commit_since`] accepts.
    pub async fn commits_since(&self, base: &str, limit: u32) -> Result<Vec<Commit>> {
        match self.fork_point(base).await? {
            Some(start) => self.log(Some(&start), limit).await,
            None => Ok(Vec::new()),
        }
    }

    async fn log(&self, start: Option<&str>, limit: u32) -> Result<Vec<Commit>> {
        if limit == 0 || self.head().await?.is_none() {
            return Ok(Vec::new());
        }
        let left_out = start.map(|start| format!("^{start}"));
        let mut run = self
            .git()
            .args(["log", "-z", "--no-show-signature", "--encoding=UTF-8"])
            .args(["--no-color", "--format=%H%x1f%ct%x1f%an%x1f%s"])
            .arg(format!("--max-count={limit}"))
            .arg("HEAD")
            .args(left_out)
            .arg("--");
        if !self.prefix.is_empty() {
            run = run.arg(".");
        }
        let output = run.stdout().await?;
        Ok(records(&output)
            .filter_map(|record| {
                let record = lossy(record);
                let mut fields = record.splitn(4, '\u{1f}');
                Some(Commit {
                    sha: fields.next()?.to_owned(),
                    committed_at: seconds(fields.next()?),
                    author: fields.next()?.to_owned(),
                    subject: fields.next()?.to_owned(),
                })
            })
            .collect())
    }

    /// Commits of HEAD that `base` lacks, counting the remote's copy of `base` when there is
    /// one: the local branch may be behind it. 0 before the first commit or without `base`.
    pub(crate) async fn commits_ahead_of(&self, base: &str) -> Result<u32> {
        let mut tip = None;
        if let Some(remote) = self.main_remote().await? {
            tip = self
                .commit_id(&format!("refs/remotes/{remote}/{base}"))
                .await?
                .map(|_| format!("refs/remotes/{remote}/{base}"));
        }
        if tip.is_none() && self.has_branch(base).await? {
            tip = Some(format!("refs/heads/{base}"));
        }
        let Some(tip) = tip else { return Ok(0) };
        if self.head().await?.is_none() {
            return Ok(0);
        }
        let count = self
            .git()
            .args(["rev-list", "--count"])
            .arg(format!("{tip}..HEAD"))
            .line()
            .await?;
        Ok(count.parse().unwrap_or(0))
    }

    pub(crate) async fn has_branch(&self, name: &str) -> Result<bool> {
        Ok(self
            .commit_id(&format!("refs/heads/{name}"))
            .await?
            .is_some())
    }

    pub(crate) async fn check_branch_name(&self, name: &str) -> Result<()> {
        let valid = !name.starts_with('-')
            && name != "HEAD"
            && self
                .git()
                .arg("check-ref-format")
                .arg(format!("refs/heads/{name}"))
                .output()
                .await?
                .ok();
        if valid {
            Ok(())
        } else {
            invalid(format!("`{name}` is not a valid branch name."))
        }
    }
}

/// `origin/feat/x` to `origin` and `feat/x`. A remote name may hold slashes too.
pub(crate) fn split_remote<'a>(name: &'a str, remotes: &[String]) -> (Option<&'a str>, &'a str) {
    remotes
        .iter()
        .filter_map(|remote| {
            let branch = name.strip_prefix(remote.as_str())?.strip_prefix('/')?;
            Some((Some(&name[..remote.len()]), branch))
        })
        .max_by_key(|(remote, _)| remote.map(str::len))
        .unwrap_or((None, name))
}

/// Branches whose name contains `query`, ignoring case. All of them for an empty query.
fn matching(branches: Vec<Branch>, query: &str) -> Vec<Branch> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return branches;
    }
    branches
        .into_iter()
        .filter(|branch| branch.name.to_lowercase().contains(&query))
        .collect()
}

/// `size` branches from `start`, and where the next page starts. A `start` past the end
/// gives an empty last page: branches may have been deleted since the previous one.
fn page(found: Vec<Branch>, start: usize, size: usize) -> BranchPage {
    let total = u32::try_from(found.len()).unwrap_or(u32::MAX);
    let branches: Vec<Branch> = found.into_iter().skip(start).take(size).collect();
    let end = start.saturating_add(branches.len());
    BranchPage {
        next_cursor: (end < total as usize).then(|| end.to_string()),
        branches,
        total,
    }
}

fn parse_branches(output: &str, folder: &str, remote: bool) -> Vec<Branch> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(5, '\0');
            let name = fields.next()?.strip_prefix(folder)?;
            let link = fields.next()?;
            let current = fields.next()? == "*";
            let committed_at = seconds(fields.next()?);
            let path = fields.next()?;
            // `origin/HEAD` only points to another branch.
            (!remote || link.is_empty()).then(|| Branch {
                name: name.to_owned(),
                remote,
                current,
                checked_out_at: (!path.is_empty())
                    .then(|| path_of(path.as_bytes()).to_string_lossy().into_owned()),
                committed_at,
                default: false,
                pr: None,
            })
        })
        .collect()
}

fn seconds(text: &str) -> Millis {
    text.parse::<Millis>().unwrap_or(0) * 1000
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn the_longest_remote_name_wins() {
        let remotes = ["up".to_owned(), "up/stream".to_owned()];
        assert_eq!(
            split_remote("up/stream/feat/x", &remotes),
            (Some("up/stream"), "feat/x")
        );
        assert_eq!(split_remote("up/x", &remotes), (Some("up"), "x"));
        assert_eq!(split_remote("upx/x", &remotes), (None, "upx/x"));
        assert_eq!(split_remote("up", &[]), (None, "up"));
    }
}

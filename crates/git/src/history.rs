//! Branches and commits, and the birth of a repository.

use crate::exec::Run;
use crate::files::{lossy, records};
use crate::{Repo, Result, invalid};
use rustycrew_proto::*;
use std::collections::BTreeSet;
use std::path::Path;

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

    let chosen = Run::git(path)
        .args(["config", "--get", "init.defaultBranch"])
        .maybe_line()
        .await?;
    let mut init = Run::git(path).args(["init", "--quiet"]);
    if chosen.is_none() {
        init = init.arg("--initial-branch=main");
    }
    init.stdout().await?;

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

    /// The commits leading to HEAD, newest first; only those that touch our folder when it
    /// is a part of the repository.
    pub async fn commits(&self, limit: u32) -> Result<Vec<Commit>> {
        if limit == 0 || self.head().await?.is_none() {
            return Ok(Vec::new());
        }
        let mut run = self
            .git()
            .args(["log", "-z", "--no-show-signature", "--encoding=UTF-8"])
            .args(["--no-color", "--format=%H%x1f%ct%x1f%an%x1f%s"])
            .arg(format!("--max-count={limit}"))
            .args(["HEAD", "--"]);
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
                checked_out_at: (!path.is_empty()).then(|| path.to_owned()),
                committed_at,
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

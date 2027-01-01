//! Hooks that a branch brings.
//!
//! `core.hooksPath` can name a folder of the working tree, as husky does. Whoever wrote the branch
//! that is checked out then wrote the hooks too, and a pull request is often of a stranger.

use crate::exec::{Run, failure};
use crate::files::path_of;
use crate::worktree::resolve;
use crate::{Repo, Result, without_newline};
use std::path::{Path, PathBuf};

impl Repo {
    /// `git` for what moves branches or puts other files in a folder. The hooks of the user run,
    /// unless they are in a working tree. `new` is the worktree that it makes.
    pub(crate) async fn git_without_foreign_hooks(&self, new: Option<&Path>) -> Result<Run> {
        Ok(if self.hooks_are_in_a_tree(new).await? {
            self.git().without_hooks(&self.git_dir)
        } else {
            self.git()
        })
    }

    async fn hooks_are_in_a_tree(&self, new: Option<&Path>) -> Result<bool> {
        let common = self.common_dir().await;
        let hooks = match self.hooks_path().await? {
            Some(path) => path,
            None => {
                let usual = common.join("hooks");
                // The usual case, which needs no list of the worktrees.
                if !usual.is_symlink() {
                    return Ok(false);
                }
                usual
            }
        };
        let own = [Some(self.top.as_path()), new];
        let mut trees: Vec<PathBuf> = own.into_iter().flatten().map(resolve).collect();
        // The folder of another branch is no better than this one.
        trees.extend(
            self.worktree_paths()
                .await?
                .iter()
                .map(|path| resolve(path)),
        );
        // A relative path starts at the top of the worktree where the hook runs.
        let mut places = own.into_iter().flatten().map(|top| top.join(&hooks));
        Ok(places.any(|place| leads_into(&place, &trees, &common)))
    }

    /// As git understands it, `~` included.
    async fn hooks_path(&self) -> Result<Option<PathBuf>> {
        let run = self
            .git()
            .args(["config", "--type=path", "--get", "core.hooksPath"]);
        let command = run.describe();
        let output = run.output().await?;
        match output.code {
            Some(0) => Ok(Some(path_of(&without_newline(output.stdout)))),
            Some(1) => Ok(None),
            _ => Err(failure(command, &output)),
        }
    }
}

/// Whether a commit can decide what is at `place`: it is in one of `trees`, or a step of the way
/// there is, which could be a symlink. `trees` and `common` are resolved.
fn leads_into(place: &Path, trees: &[PathBuf], common: &Path) -> bool {
    let is_tracked = |place: &Path, top_too: bool| {
        // Git never puts anything into its own folder.
        !place.starts_with(common)
            && trees.iter().any(|tree| {
                place.strip_prefix(tree).is_ok_and(|rest| {
                    let mut names = rest.components();
                    (top_too || names.clone().next().is_some())
                        && !names.any(|name| name.as_os_str().eq_ignore_ascii_case(".git"))
                })
            })
    };
    is_tracked(&resolve(place), true)
        || place.ancestors().any(|step| {
            let (Some(parent), Some(name)) = (step.parent(), step.file_name()) else {
                return false;
            };
            is_tracked(&resolve(parent).join(name), false)
        })
}

#[cfg(all(test, unix))]
mod unit {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn only_what_a_commit_can_change_is_foreign() {
        let dir = tempfile::tempdir().unwrap();
        let root = resolve(dir.path());
        let top = root.join("repo");
        let common = top.join(".git");
        for folder in ["repo/.git/hooks", "repo/sub", "repo-hooks", "other"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        symlink(root.join("repo-hooks"), top.join("link")).unwrap();
        symlink(top.join("sub"), root.join("into")).unwrap();
        symlink(&top, root.join("alias")).unwrap();
        let trees = [top.clone(), root.join("other")];
        let foreign = |path: &str| leads_into(&top.join(path), &trees, &common);
        let absolute = |path: &str| leads_into(&root.join(path), &trees, &common);
        for path in [
            "sub",
            "sub/",
            "./sub",
            "none/yet",
            ".",
            "",
            "link",
            "sub/../../repo-hooks",
            "../other",
            "../other/hooks",
            ".github/hooks",
        ] {
            assert!(foreign(path), "{path}");
        }
        for path in [".git/hooks", ".git", "../repo-hooks", "../none/yet"] {
            assert!(!foreign(path), "{path}");
        }
        for path in [
            "repo/sub",
            "repo",
            "into",
            "into/none",
            "alias/sub",
            "alias/link",
        ] {
            assert!(absolute(path), "{path}");
        }
        for path in ["repo-hooks", "none", "alias/.git/hooks", ""] {
            assert!(!absolute(path), "{path}");
        }
    }
}

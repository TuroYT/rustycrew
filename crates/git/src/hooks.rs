//! Hooks that a branch brings.
//!
//! `core.hooksPath` and symlinks can lead to files of the working tree. Whoever wrote the branch
//! that is checked out then wrote the hooks too, and a pull request is often of a stranger.

use crate::Repo;
use crate::exec::{Run, blocking};
use std::path::Path;

impl Repo {
    /// `git` for what moves branches or puts other files in a folder. Hooks run only when they are
    /// plain files of the usual folder, where no commit can write. Any doubt turns them off.
    pub(crate) async fn git_with_own_hooks(&self) -> Run {
        if self.hooks_are_own().await {
            self.git()
        } else {
            self.git().without_hooks(&self.git_dir)
        }
    }

    async fn hooks_are_own(&self) -> bool {
        if !matches!(self.setting("core.hooksPath").await, Ok(None)) {
            return false;
        }
        let hooks = self.common_dir().await.join("hooks");
        blocking(move || Ok(holds_only_files(&hooks)?))
            .await
            .unwrap_or(false)
    }
}

/// Whether this is a real folder with nothing but real files. Follows no symlink.
fn holds_only_files(folder: &Path) -> std::io::Result<bool> {
    if !folder.symlink_metadata()?.is_dir() {
        return Ok(false);
    }
    for entry in folder.read_dir()? {
        if !entry?.file_type()?.is_file() {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod unit {
    use super::*;
    use std::fs;

    #[test]
    fn only_a_real_folder_of_real_files_will_do() {
        let dir = tempfile::tempdir().unwrap();
        let hooks = dir.path().join("hooks");
        assert!(holds_only_files(&hooks).is_err());
        fs::create_dir(&hooks).unwrap();
        assert!(holds_only_files(&hooks).unwrap());
        fs::write(hooks.join("post-checkout"), "").unwrap();
        assert!(holds_only_files(&hooks).unwrap());
        assert!(!holds_only_files(&hooks.join("post-checkout")).unwrap());
        fs::create_dir(hooks.join("more")).unwrap();
        assert!(!holds_only_files(&hooks).unwrap());
    }
}

//! Paths as bytes, and a look at the working tree that never goes through a symlink.

use crate::exec::blocking;
use crate::{Repo, Result};
use std::collections::{BTreeSet, HashMap};
use std::fs::Metadata;
use std::path::{Path, PathBuf};

/// A path as git writes it: relative, with `/`, not always UTF-8.
pub(crate) type RawPath = Vec<u8>;

pub(crate) fn path_of(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(bytes).into()
    }
    #[cfg(not(unix))]
    {
        String::from_utf8_lossy(bytes).replace('/', "\\").into()
    }
}

pub(crate) fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Splits NUL terminated output.
pub(crate) fn records(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
}

/// Joins paths for a `-z --stdin` command.
pub(crate) fn nul_list<'a>(paths: impl IntoIterator<Item = &'a RawPath>) -> Vec<u8> {
    let mut list = Vec::new();
    for path in paths {
        list.extend_from_slice(path);
        list.push(0);
    }
    list
}

/// `a/b/c` to `a`, `a/b`: the folders that hold a path, outermost first.
pub(crate) fn parents(path: &[u8]) -> impl Iterator<Item = &[u8]> {
    path.iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'/')
        .map(|(at, _)| &path[..at])
}

/// Looks paths up under a folder. A path behind a symlink does not exist for git, and
/// following one could read or delete files outside of the project.
pub(crate) struct Tree {
    root: PathBuf,
    folders: HashMap<RawPath, bool>,
}

impl Tree {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            folders: HashMap::new(),
        }
    }

    pub fn full(&self, path: &[u8]) -> PathBuf {
        self.root.join(path_of(path))
    }

    /// `None` when nothing is there or when one of the parents is not a real folder.
    pub fn look(&mut self, path: &[u8]) -> Option<Metadata> {
        if let Some(cut) = path.iter().rposition(|byte| *byte == b'/')
            && !self.is_folder(&path[..cut])
        {
            return None;
        }
        self.full(path).symlink_metadata().ok()
    }

    pub fn is_folder(&mut self, path: &[u8]) -> bool {
        if let Some(known) = self.folders.get(path) {
            return *known;
        }
        let is_folder = self.look(path).is_some_and(|found| found.is_dir());
        self.folders.insert(path.to_vec(), is_folder);
        is_folder
    }

    /// The file or symlink standing where `path` needs a folder.
    pub fn blocker(&mut self, path: &[u8]) -> Option<RawPath> {
        parents(path)
            .find(|parent| !self.is_folder(parent))
            .filter(|parent| self.look(parent).is_some())
            .map(<[u8]>::to_vec)
    }
}

/// Files git knows or would add.
#[derive(Default)]
pub(crate) struct Listing {
    pub tracked: BTreeSet<RawPath>,
    pub untracked: BTreeSet<RawPath>,
}

impl Repo {
    /// Tracked and untracked files, ignored ones left out, relative paths with `/`.
    pub async fn files(&self) -> Result<Vec<String>> {
        let listing = self.listing().await?;
        let root = self.root.clone();
        blocking(move || {
            let mut tree = Tree::new(&root);
            Ok(listing
                .tracked
                .union(&listing.untracked)
                .filter(|path| tree.look(path).is_some_and(|found| !found.is_dir()))
                .map(|path| lossy(path))
                .collect())
        })
        .await
    }

    /// Tracked paths include deleted files and submodules; the caller looks at the disk.
    pub(crate) async fn listing(&self) -> Result<Listing> {
        let tracked = self.git().args(["ls-files", "-z", "--cached"]).stdout();
        let (tracked, untracked) = tokio::try_join!(tracked, self.untracked())?;
        Ok(Listing {
            tracked: records(&tracked).map(<[u8]>::to_vec).collect(),
            untracked,
        })
    }

    pub(crate) async fn untracked(&self) -> Result<BTreeSet<RawPath>> {
        let output = self
            .git()
            .args(["ls-files", "-z", "--others", "--exclude-standard"])
            .stdout()
            .await?;
        Ok(records(&output)
            // `folder/` is a repository of its own.
            .filter(|path| !path.ends_with(b"/"))
            .map(<[u8]>::to_vec)
            .collect())
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn parents_are_listed_outermost_first() {
        let all = |path: &'static [u8]| parents(path).collect::<Vec<_>>();
        assert!(all(b"").is_empty());
        assert!(all(b"a").is_empty());
        assert_eq!(all(b"a/b/c"), [&b"a"[..], b"a/b"]);
    }

    #[test]
    fn lists_round_trip() {
        let paths = vec![b"a\nb".to_vec(), b"\xff".to_vec()];
        assert_eq!(records(&nul_list(&paths)).collect::<Vec<_>>(), paths);
        assert_eq!(records(b"").count(), 0);
    }
}

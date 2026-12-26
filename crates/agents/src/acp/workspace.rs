//! The working folder, as the agent sees it.

use rustycrew_platform::path;
use std::path::{Component, Path, PathBuf};

/// Used to shorten the paths an agent reports and to tell whether one is inside.
#[derive(Clone, Debug)]
pub(super) struct Root {
    /// As the user gave it.
    path: PathBuf,
    /// With links resolved, which is how agents report paths.
    real: PathBuf,
}

impl Root {
    pub fn new(folder: &Path) -> Self {
        Self {
            path: folder.to_owned(),
            real: path::canonicalize(folder).unwrap_or_else(|_| folder.to_owned()),
        }
    }

    /// The folder to give the agent: absolute, links resolved.
    pub fn agent_path(&self) -> &Path {
        &self.real
    }

    /// Relative inside the working folder, untouched outside.
    pub fn shorten(&self, path: &str) -> String {
        path::shorten(path, [&self.path, &self.real])
    }

    /// Whether the path leads to a place inside the folder, links and `..` included.
    /// Relative paths are taken from the folder.
    pub fn contains(&self, wanted: &str) -> bool {
        if wanted.is_empty() {
            return false;
        }
        let wanted = Path::new(wanted);
        // Windows reads `file:stream`, `NUL` and the like as something else than a file here.
        let is_odd = |part: Component<'_>| matches!(part, Component::Normal(name) if !name.to_str().is_some_and(path::is_plain_name));
        if cfg!(windows) && wanted.components().any(is_odd) {
            return false;
        }
        // Only asking whether `\\server\share` is there tells that server who the user is.
        if wanted.is_absolute() && !path::is_same_disk(wanted, &self.real) {
            return false;
        }
        let full = if wanted.is_absolute() {
            wanted.to_owned()
        } else {
            self.real.join(wanted)
        };
        resolve(&full).starts_with(&self.real)
    }
}

/// The path with `..` applied and links followed as far as the file system knows them,
/// step by step as the system would: a file that does not exist yet is judged by the
/// folder it will be created in.
fn resolve(path: &Path) -> PathBuf {
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                current = path::canonicalize(&current).unwrap_or(current);
                current.pop();
            }
            Component::CurDir => {}
            other => {
                current.push(other);
                if let Ok(real) = path::canonicalize(&current) {
                    current = real;
                }
            }
        }
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> (tempfile::TempDir, Root) {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path());
        (dir, root)
    }

    #[test]
    fn containment_follows_the_file_system() {
        let (dir, root) = root();
        let inside = dir.path().join("src");
        std::fs::create_dir(&inside).unwrap();
        let name = |path: &Path| path.to_string_lossy().into_owned();
        assert!(
            root.contains(&name(&inside.join("new.rs"))),
            "not created yet"
        );
        assert!(root.contains("src/a.rs"), "relative to the folder");
        assert!(root.contains(&name(dir.path())));
        assert!(!root.contains("../outside"));
        assert!(!root.contains(&name(&inside.join("../../elsewhere"))));
        assert!(!root.contains("/etc/passwd"));
        #[cfg(windows)]
        for odd in [
            "a.txt:stream",
            "nul",
            "src/COM1.txt",
            "C:a.txt",
            r"\x",
            "a. ",
            r"D:\a",
            r"\\localhost\C$\a",
            r"\\?\UNC\localhost\C$\a",
        ] {
            assert!(!root.contains(odd), "{odd}");
        }
        assert!(!root.contains(""), "an empty path is not a place");
    }

    #[test]
    fn a_link_out_of_the_folder_is_outside() {
        let (dir, root) = root();
        let outside = tempfile::tempdir().unwrap();
        rustycrew_platform::testing::link_folder(outside.path(), &dir.path().join("link"));
        assert!(!root.contains("link/secret"));
        assert!(!root.contains(&dir.path().join("link").to_string_lossy()));
    }
}

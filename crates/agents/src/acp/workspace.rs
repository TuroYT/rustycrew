//! The working folder, as the agent sees it.

use rustycrew_platform::path;
use std::path::{Component, Path, PathBuf};

/// Used to shorten the paths an agent reports and to tell whether one is inside.
#[derive(Clone, Debug)]
pub(crate) struct Root {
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
        self.inside(wanted).is_some()
    }

    /// The names that lead there from the folder, links and `..` applied. `None` outside.
    pub fn inside(&self, wanted: &str) -> Option<Vec<String>> {
        if wanted.is_empty() {
            return None;
        }
        let wanted = Path::new(wanted);
        // Windows reads `file:stream`, `NUL` and the like as something else than a file here.
        let is_odd = |part: Component<'_>| matches!(part, Component::Normal(name) if !name.to_str().is_some_and(path::is_plain_name));
        if cfg!(windows) && wanted.components().any(is_odd) {
            return None;
        }
        // Only asking whether `\\server\share` is there tells that server who the user is.
        if wanted.is_absolute() && !path::is_same_disk(wanted, &self.real) {
            return None;
        }
        let full = if wanted.is_absolute() {
            wanted.to_owned()
        } else {
            self.real.join(wanted)
        };
        let full = resolve(&full)?;
        let inside = full.strip_prefix(&self.real).ok()?;
        let names = inside.components();
        Some(
            names
                .map(|name| name.as_os_str().to_string_lossy().into_owned())
                .collect(),
        )
    }
}

/// The path with `..` applied and links followed as far as the file system knows them,
/// step by step as the system would: a file that does not exist yet is judged by the
/// folder it will be created in. `None` for a link to nothing: writing to it makes a file
/// wherever it points.
fn resolve(path: &Path) -> Option<PathBuf> {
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
                match path::canonicalize(&current) {
                    Ok(real) => current = real,
                    Err(_) if current.is_symlink() => return None,
                    Err(_) => {}
                }
            }
        }
    }
    Some(current)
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
    fn the_way_inside_is_told_with_links_followed() {
        let (dir, root) = root();
        std::fs::create_dir_all(dir.path().join(".git/hooks")).unwrap();
        let link = dir.path().join("link");
        rustycrew_platform::testing::link_folder(&dir.path().join(".git"), &link);
        assert_eq!(
            root.inside("link/hooks/new").unwrap(),
            [".git", "hooks", "new"]
        );
        assert_eq!(root.inside("a/../b").unwrap(), ["b"]);
        assert_eq!(root.inside("../b"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_nothing_is_not_a_place() {
        let (dir, root) = root();
        let outside = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(outside.path().join("later"), &link).unwrap();
        assert!(!root.contains("link"));
        assert!(!root.contains("link/below"));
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

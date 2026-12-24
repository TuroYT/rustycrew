//! The working folder, as the agent sees it.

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
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            real: path.canonicalize().unwrap_or_else(|_| path.to_owned()),
        }
    }

    /// The folder to give the agent: absolute, links resolved.
    pub fn agent_path(&self) -> &Path {
        &self.real
    }

    /// Relative inside the working folder, untouched outside.
    pub fn shorten(&self, path: &str) -> String {
        let inside = [&self.path, &self.real]
            .into_iter()
            .find_map(|root| Path::new(path).strip_prefix(root).ok());
        match inside {
            Some(inside) if inside.as_os_str().is_empty() => ".".to_owned(),
            Some(inside) => inside.to_string_lossy().into_owned(),
            None => path.to_owned(),
        }
    }

    /// Whether the path leads to a place inside the folder, links and `..` included.
    /// Relative paths are taken from the folder.
    pub fn contains(&self, path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        let wanted = Path::new(path);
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
                current = current.canonicalize().unwrap_or(current);
                current.pop();
            }
            Component::CurDir => {}
            other => {
                current.push(other);
                if let Ok(real) = current.canonicalize() {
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
    fn paths_are_shortened_inside_only() {
        let root = Root::new(Path::new("/work"));
        assert_eq!(root.shorten("/work/src/a.rs"), "src/a.rs");
        assert_eq!(root.shorten("/work"), ".");
        assert_eq!(root.shorten("/workshop/a"), "/workshop/a");
        assert_eq!(root.shorten("/etc/hosts"), "/etc/hosts");
        assert_eq!(root.shorten("a.rs"), "a.rs");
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
        assert!(!root.contains(""), "an empty path is not a place");
    }

    #[test]
    fn a_link_out_of_the_folder_is_outside() {
        let (dir, root) = root();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        assert!(!root.contains("link/secret"));
        assert!(!root.contains(&dir.path().join("link").to_string_lossy()));
    }
}

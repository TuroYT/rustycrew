//! Whether a folder may become a project.
//!
//! A folder that was copied or unpacked can hold a `.git/config` that names programs, and
//! settings that an agent obeys. Everything that starts a program in a folder needs a project,
//! so a folder that nobody vouched for never becomes one: here it is only looked at, by reading
//! files and never by starting git. What is a project already was vouched for before.

use super::{Reply, paths};
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::{ErrorCode, Project, RpcError, UntrustedFolder};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

/// More than the path in a `.git` file ever takes.
const MAX_GIT_FILE: u64 = 64 * 1024;

/// Who vouches for a folder.
#[derive(Clone, Copy, Debug)]
pub enum Word<'a> {
    /// RustyCrew made the folder itself.
    Ours,
    /// The folder that a person was asked about and said yes to.
    Person(Option<&'a str>),
}

/// Refuses a folder that nobody vouched for. `folder` is canonical.
pub fn check(folder: &Path, word: Word<'_>, projects: &[Project]) -> Reply<()> {
    let path = paths::text(folder)?;
    let vouched = match word {
        Word::Ours => true,
        // Compared in full: a link that leads elsewhere since the question is another folder.
        Word::Person(said) => said == Some(path.as_str()),
    };
    if vouched
        || projects
            .iter()
            .any(|project| is_worktree_of(folder, Path::new(&project.path)))
    {
        return Ok(());
    }
    Err(refusal(UntrustedFolder {
        repository: outside(folder),
        path,
    }))
}

fn refusal(folder: UntrustedFolder) -> RpcError {
    let message = format!(
        "Nobody said yet that {} can be trusted, so it was not opened. If this page did not ask you, update the app and try again.",
        folder.path
    );
    RpcError {
        untrusted: Some(folder),
        ..RpcError::new(ErrorCode::Conflict, message)
    }
}

/// Where a `.git` file leads, read as git does.
fn git_file(file: &Path) -> Option<PathBuf> {
    // Anything else, such as a pipe, could keep the reader waiting.
    if !file.is_file() {
        return None;
    }
    let mut text = String::new();
    let mut head = File::open(file).ok()?.take(MAX_GIT_FILE);
    head.read_to_string(&mut text).ok()?;
    let path = text.strip_prefix("gitdir: ")?;
    Some(file.parent()?.join(path.trim_end_matches(['\n', '\r'])))
}

/// Whether `folder` is a linked worktree of the repository in `project`. The `.git` file of the
/// folder can claim anything: the repository must name the folder too.
pub fn is_worktree_of(folder: &Path, project: &Path) -> bool {
    let linked = || {
        let entry = canonicalize(git_file(&folder.join(".git"))?).ok()?;
        let all = canonicalize(project.join(".git/worktrees")).ok()?;
        if entry.parent()? != all {
            return None;
        }
        let mut named = String::new();
        let mut file = File::open(entry.join("gitdir")).ok()?.take(MAX_GIT_FILE);
        file.read_to_string(&mut named).ok()?;
        let named = entry.join(named.trim_end_matches(['\n', '\r']));
        Some(canonicalize(named.parent()?).ok()? == canonicalize(folder).ok()?)
    };
    linked() == Some(true)
}

/// The repository that git would use for `folder`, when it is not inside of it.
fn outside(folder: &Path) -> Option<String> {
    let git = folder
        .ancestors()
        .map(|folder| folder.join(".git"))
        .find(|git| git.exists())?;
    let real = canonicalize(git_file(&git).unwrap_or(git)).ok()?;
    if real.starts_with(folder) {
        return None;
    }
    let shown = match real.parent() {
        Some(parent) if real.ends_with(".git") => parent,
        _ => &real,
    };
    Some(shown.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn world() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize(dir.path()).unwrap();
        for folder in [
            "app/.git/worktrees/fix",
            "trees/fix",
            "copy",
            "zip/.git",
            "zip/sub/deep",
            "plain",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let entry = root.join("app/.git/worktrees/fix");
        let link = format!("gitdir: {}\n", entry.display());
        fs::write(root.join("trees/fix/.git"), &link).unwrap();
        fs::write(root.join("copy/.git"), &link).unwrap();
        let named = format!("{}\n", root.join("trees/fix/.git").display());
        fs::write(entry.join("gitdir"), named).unwrap();
        (dir, root)
    }

    fn asked(folder: &Path, said: Option<&str>) -> Option<UntrustedFolder> {
        let refused = check(folder, Word::Person(said), &[]).err()?;
        assert_eq!(refused.code, ErrorCode::Conflict);
        Some(refused.untrusted.unwrap())
    }

    #[test]
    fn only_the_very_folder_that_was_asked_about_is_trusted() {
        let (_dir, root) = world();
        let folder = root.join("zip");
        let path = folder.to_str().unwrap();
        assert_eq!(asked(&folder, None).unwrap().path, path);
        assert_eq!(asked(&folder, Some(path)), None);
        let parent = root.to_str().unwrap();
        for other in ["", ".", parent, &format!("{path}/"), &format!("{path}/sub")] {
            assert!(asked(&folder, Some(other)).is_some(), "{other}");
        }
        // Neither the folder above nor the one below comes along.
        assert!(asked(&folder.join("sub"), Some(path)).is_some());
        assert!(asked(&root, Some(path)).is_some());
        assert!(check(&folder, Word::Ours, &[]).is_ok());
    }

    #[test]
    fn a_worktree_counts_only_when_its_repository_names_it() {
        let (_dir, root) = world();
        let app = root.join("app");
        assert!(is_worktree_of(&root.join("trees/fix"), &app));
        assert!(!is_worktree_of(&root.join("trees/fix"), &root.join("zip")));
        assert!(!is_worktree_of(&root.join("copy"), &app), "it only claims");
        assert!(!is_worktree_of(&root.join("plain"), &app));
        assert!(!is_worktree_of(&app, &app));
        #[cfg(unix)]
        {
            let linked = root.join("plain/.git");
            std::os::unix::fs::symlink(root.join("trees/fix/.git"), linked).unwrap();
            assert!(!is_worktree_of(&root.join("plain"), &app));
        }
    }

    #[test]
    fn a_repository_somewhere_else_is_named() {
        let (_dir, root) = world();
        let text = |path: &str| Some(root.join(path).to_str().unwrap().to_owned());
        assert_eq!(outside(&root.join("zip")), None);
        assert_eq!(outside(&root.join("zip/sub/deep")), text("zip"));
        assert_eq!(outside(&root.join("copy")), text("app/.git/worktrees/fix"));
        fs::write(root.join("plain/.git"), "gitdir: ../zip/.git").unwrap();
        assert_eq!(outside(&root.join("plain")), text("zip"));
        fs::write(root.join("plain/.git"), "").unwrap();
        assert_eq!(outside(&root.join("plain")), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_place_of_a_file_does_not_block() {
        let (_dir, root) = world();
        let pipe = root.join("plain/.git");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert_eq!(git_file(&pipe), None);
        assert!(asked(&root.join("plain"), None).is_some());
    }
}

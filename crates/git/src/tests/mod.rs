//! Against real git, in temporary folders.

mod actions;
mod branches;
mod changes;
mod checkpoints;
mod diffs;
mod github;
mod lines;
mod process;
mod remotes;
mod repositories;
mod worktrees;

use crate::{GitError, Repo, Result};
use rustycrew_platform::{
    files,
    path::{canonicalize, with_slashes},
    program,
};
use rustycrew_proto::*;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

/// A repository with a fixed identity, deleted with the test.
struct Sandbox {
    dir: TempDir,
    path: PathBuf,
}

impl Sandbox {
    /// No commit yet.
    fn unborn() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = canonicalize(dir.path()).unwrap().join("repo");
        fs::create_dir(&path).unwrap();
        let sandbox = Self { dir, path };
        sandbox.git(["init", "-q", "-b", "main"]);
        identify(&sandbox.path);
        sandbox
    }

    /// One commit holding `a.txt` and `dir/b.txt`.
    fn new() -> Self {
        let sandbox = Self::unborn();
        sandbox.write("a.txt", "one\ntwo\nthree\n");
        sandbox.write("dir/b.txt", "b\n");
        sandbox.commit_all("first");
        sandbox
    }

    fn outside(&self, name: &str) -> PathBuf {
        canonicalize(self.dir.path()).unwrap().join(name)
    }

    fn git<const N: usize>(&self, args: [&str; N]) -> String {
        git(&self.path, args)
    }

    fn commit_all(&self, message: &str) {
        self.git(["add", "-A"]);
        self.git(["commit", "-qm", message]);
    }

    fn write(&self, path: impl AsRef<Path>, content: impl AsRef<[u8]>) {
        let path = self.path.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(&self, path: impl AsRef<Path>) -> String {
        String::from_utf8_lossy(&fs::read(self.path.join(path)).unwrap()).into_owned()
    }

    fn has(&self, path: impl AsRef<Path>) -> bool {
        self.path.join(path).symlink_metadata().is_ok()
    }

    fn remove(&self, path: impl AsRef<Path>) {
        let path = self.path.join(path);
        if path.symlink_metadata().unwrap().is_dir() {
            fs::remove_dir_all(path).unwrap();
        } else {
            files::remove_file(&path).unwrap();
        }
    }

    async fn repo(&self) -> Repo {
        open(&self.path).await
    }

    /// Index and HEAD, to prove that nothing touched them.
    fn state(&self) -> (Option<Vec<u8>>, Vec<u8>, String) {
        let git_dir = PathBuf::from(self.git(["rev-parse", "--absolute-git-dir"]));
        (
            fs::read(git_dir.join("index")).ok(),
            fs::read(git_dir.join("HEAD")).unwrap(),
            self.git(["for-each-ref", "refs/heads", "refs/tags", "refs/remotes"]),
        )
    }

    /// Fails loudly if any hook runs.
    fn trap_hooks(&self) {
        for hook in [
            "pre-commit",
            "commit-msg",
            "post-commit",
            "post-checkout",
            "post-index-change",
            "reference-transaction",
            "post-rewrite",
            "pre-auto-gc",
        ] {
            script(
                &self.path.join(".git/hooks").join(hook),
                &format!(
                    "echo {hook} >> '{}'; exit 1",
                    self.outside("trap").display()
                ),
            );
        }
    }

    fn trapped(&self) -> bool {
        self.outside("trap").exists()
    }
}

fn identify(path: &Path) {
    git(path, ["config", "user.name", "Test"]);
    git(path, ["config", "user.email", "test@example.invalid"]);
}

fn git<const N: usize>(dir: &Path, args: [&str; N]) -> String {
    let (ok, text) = try_git(dir, args);
    assert!(ok, "git {args:?}: {text}");
    text
}

fn try_git<const N: usize>(dir: &Path, args: [&str; N]) -> (bool, String) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let text = if output.status.success() {
        output.stdout
    } else {
        output.stderr
    };
    (
        output.status.success(),
        String::from_utf8_lossy(&text).trim().to_owned(),
    )
}

async fn open(path: &Path) -> Repo {
    Repo::discover(path).await.unwrap().unwrap()
}

/// The `sh` of the system, and on Windows that of Git.
fn sh_program() -> PathBuf {
    let bash = program::git_bash();
    bash.map_or_else(|| "sh".into(), |bash| bash.with_file_name("sh.exe"))
}

/// Writes an executable shell script. The write goes through another process, because a
/// file still open for writing in a sibling of a forking test cannot be executed.
fn script(path: &Path, body: &str) {
    let status = Command::new(sh_program())
        .args([
            OsStr::new("-c"),
            OsStr::new(r#"printf '%s\n' "$2" > "$1" && chmod +x "$1""#),
        ])
        .args([OsStr::new("sh"), path.as_os_str()])
        .arg(format!("#!/bin/sh\n{body}"))
        .status()
        .unwrap();
    assert!(status.success());
    // Only git reads the first line of a script there.
    #[cfg(windows)]
    {
        let (sh, script) = (sh_program(), path.display());
        let start = format!("@\"{}\" \"{script}\" %*\r\n", sh.display());
        fs::write(path.with_extension("cmd"), start).unwrap();
    }
}

/// Windows does not know which files are programs.
#[cfg(windows)]
fn executable(_: &Path) -> bool {
    false
}

#[cfg(windows)]
fn set_mode(_: &Path, _: u32) {}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().unwrap().permissions().mode() & 0o111 != 0
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Opens a file so that nobody else can.
#[cfg(windows)]
fn hold(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = fs::OpenOptions::new();
    options.read(true).share_mode(0).open(path).unwrap()
}

/// A folder of the system that holds `hosts`.
const OUTSIDE: &str = if cfg!(windows) {
    r"C:\Windows\System32\drivers\etc"
} else {
    "/etc"
};

#[cfg(unix)]
fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// What stands for a link on Windows, where making one takes a right that few have: a
/// junction to a folder, and a file with the target in it, as git writes it.
#[cfg(windows)]
fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    let (target, link) = (target.as_ref(), link.as_ref());
    if !target.is_absolute() {
        return fs::write(link, target.to_str().unwrap());
    }
    let made = Command::new("cmd")
        .args(["/d", "/c", "mklink", "/j"])
        .args([link, target])
        .output()?;
    assert!(made.status.success(), "{made:?}");
    Ok(())
}

/// The address of a repository on this machine.
fn file_url(path: &Path) -> String {
    let path = with_slashes(path.to_str().unwrap());
    format!("file:///{}", path.trim_start_matches('/'))
}

/// The least friendly name that the system takes.
const ODD_NAME: &str = if cfg!(windows) {
    "-new 'é' &%"
} else {
    "-new \"é\"\n"
};

/// The message of a refusal.
fn refused<T: std::fmt::Debug>(result: Result<T>) -> String {
    match result {
        Err(GitError::Invalid(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn thread() -> ThreadId {
    ThreadId::new("thread-1")
}

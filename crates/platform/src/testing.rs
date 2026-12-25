//! What the tests of several crates need from the system.

use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

/// A link from `link` to the folder `target`.
pub fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    // A junction, which any user may make.
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/j"])
            // It takes `/` for the start of an option.
            .args([link, target].map(|path| path.components().collect::<PathBuf>()))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// A link from `link` to the file `target`, or to nothing. Says whether there is one now:
/// Windows leaves this to administrators and to its developer mode.
#[must_use]
pub fn link_file(target: impl AsRef<Path>, link: impl AsRef<Path>) -> bool {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_file(target, link) {
        const PRIVILEGE_NOT_HELD: i32 = 1314;
        assert_eq!(error.raw_os_error(), Some(PRIVILEGE_NOT_HELD), "{error}");
        return false;
    }
    true
}

/// Takes the right to list a folder and to write in it from everybody.
pub fn lock_folder(folder: &Path) {
    #[cfg(unix)]
    set_mode(folder, 0o000);
    #[cfg(windows)]
    icacls(folder, &["/deny", "*S-1-1-0:(RD,W,DC)"]);
}

/// Takes the right to write in a folder from everybody.
pub fn freeze_folder(folder: &Path) {
    #[cfg(unix)]
    set_mode(folder, 0o555);
    #[cfg(windows)]
    icacls(folder, &["/deny", "*S-1-1-0:(W,DC)"]);
}

/// Gives back what `lock_folder` or `freeze_folder` took.
pub fn unlock_folder(folder: &Path) {
    #[cfg(unix)]
    set_mode(folder, 0o755);
    #[cfg(windows)]
    icacls(folder, &["/remove:d", "*S-1-1-0"]);
}

/// Whether nothing is refused to this user, so that locks have no effect.
pub fn is_root() -> bool {
    #[cfg(unix)]
    return std::fs::metadata("/proc/self")
        .is_ok_and(|found| std::os::unix::fs::MetadataExt::uid(&found) == 0);
    #[cfg(windows)]
    false
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
    std::fs::set_permissions(path, mode).unwrap();
}

#[cfg(windows)]
fn icacls(path: &Path, args: &[&str]) {
    let mut command = std::process::Command::new("icacls");
    let done = command.arg(path).args(args).output().unwrap();
    assert!(done.status.success(), "{done:?}");
}

/// Writes the script of a git hook that git can run.
pub fn write_hook(repo: &Path, name: &str, script: &str) {
    let hook = repo.join(".git/hooks").join(name);
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, script).unwrap();
    // On Windows git asks for no such right.
    #[cfg(unix)]
    set_mode(&hook, 0o755);
}

/// A shell that reads the commands of the tests, on every system.
pub const SHELL: &str = if cfg!(windows) { "bash" } else { "/bin/sh" };

/// Who may use a file, in the words of the system.
#[cfg(windows)]
fn rules(path: &Path) -> Vec<String> {
    let output = std::process::Command::new("icacls")
        .arg(path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let shown = path.to_str().unwrap();
    text.lines()
        .map(|line| line.trim_start_matches(shown).trim().to_owned())
        .take_while(|line| !line.is_empty())
        .collect()
}

/// That nobody else may read a file or a folder.
#[cfg(windows)]
#[track_caller]
pub fn assert_private(path: &Path) {
    let user = std::env::var("USERNAME").unwrap().to_lowercase();
    let rules = rules(path);
    assert_eq!(rules.len(), 2, "{rules:?}");
    assert!(
        rules.iter().any(|rule| rule.to_lowercase().contains(&user)),
        "{rules:?}"
    );
    assert!(
        rules.iter().any(|rule| rule.contains("SYSTEM")),
        "{rules:?}"
    );
}

/// That nobody else may read a file or a folder.
#[cfg(unix)]
#[track_caller]
pub fn assert_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "{mode:o}");
}

/// Lets everybody read a file or a folder.
pub fn expose(path: &Path) {
    #[cfg(unix)]
    set_mode(path, if path.is_dir() { 0o755 } else { 0o644 });
    #[cfg(windows)]
    icacls(path, &["/grant", "*S-1-1-0:R"]);
}

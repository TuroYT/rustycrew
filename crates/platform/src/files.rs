//! Moving and removing files that other programs may hold open. Windows refuses both for as
//! long as they do, which for a virus scanner or an indexer is a moment.

use std::{
    fs, io,
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};

const PATIENCE: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(20);

/// Whether somebody else has the file open, on Windows. Never on Unix.
pub fn is_in_use(error: &io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    const DIR_NOT_EMPTY: i32 = 145;
    let codes = [
        ACCESS_DENIED,
        SHARING_VIOLATION,
        LOCK_VIOLATION,
        DIR_NOT_EMPTY,
    ];
    cfg!(windows)
        && error
            .raw_os_error()
            .is_some_and(|code| codes.contains(&code))
}

/// Puts `from` in the place of `to` in one step: readers see the old file or the new one.
pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to))
}

/// Removes a folder with all that is in it. One that is not there is fine.
pub fn remove_dir_all(folder: &Path) -> io::Result<()> {
    match patiently(|| fs::remove_dir_all(folder)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Removes a file, or a link of any kind without what it leads to. Windows has another way
/// for links to folders.
pub fn remove_file(path: &Path) -> io::Result<()> {
    let is_link = || {
        path.symlink_metadata()
            .is_ok_and(|found| found.is_symlink())
    };
    patiently(|| match fs::remove_file(path) {
        Err(_) if cfg!(windows) && is_link() && fs::remove_dir(path).is_ok() => Ok(()),
        done => done,
    })
}

/// Tries again for two seconds while somebody else has the file open.
pub fn patiently<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match attempt() {
            Err(error) if is_in_use(&error) && Instant::now() < deadline => sleep(PAUSE),
            done => return done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_and_a_missing_one_is_told_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (new, old) = (dir.path().join("new"), dir.path().join("old"));
        fs::write(&new, "new").unwrap();
        fs::write(&old, "old").unwrap();
        replace(&new, &old).unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"new");
        let started = Instant::now();
        assert!(replace(&new, &old).is_err());
        assert!(started.elapsed() < PATIENCE);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_somebody_holds_for_a_moment_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (new, old) = (dir.path().join("new"), dir.path().join("old"));
        fs::write(&new, "new").unwrap();
        fs::write(&old, "old").unwrap();
        let mut options = fs::OpenOptions::new();
        let held = options.read(true).share_mode(1).open(&old).unwrap();
        let error = fs::rename(&new, &old).unwrap_err();
        assert!(is_in_use(&error), "{error}");
        let release = std::thread::spawn(move || {
            sleep(Duration::from_millis(200));
            drop(held);
        });
        replace(&new, &old).unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"new");
    }
}

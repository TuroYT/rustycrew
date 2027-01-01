//! Keeps the computer from falling asleep by itself, for as long as a [`Hold`] lives.
//!
//! The screen may still turn off and lock. The hold also ends when this process does,
//! whatever ended it.

use std::ffi::OsStr;

/// Why the computer could not be kept awake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The program that does it is not installed.
    Missing,
    /// The system said no, in its words.
    Refused(String),
}

/// Holds the computer awake until dropped.
pub struct Hold(system::Hold);

impl Hold {
    /// `path` is where programs are looked for. `who` and `why` are shown by the system.
    pub async fn take(path: &OsStr, who: &str, why: &str) -> Result<Self, Failure> {
        system::take(path, who, why).await.map(Self)
    }

    /// Whether the system let go of it by itself, for instance because its program was ended.
    pub fn is_lost(&mut self) -> bool {
        system::is_lost(&mut self.0)
    }
}

/// logind gives the lock to `systemd-inhibit`, which keeps it while `cat` runs, and `cat`
/// runs until its input closes: when the hold is dropped, or when this process dies.
#[cfg(target_os = "linux")]
mod system {
    use super::{Failure, OsStr};
    use crate::program;
    use std::{process::Stdio, time::Duration};
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, BufReader},
        process::{Child, Command},
        time::timeout,
    };

    const PATIENCE: Duration = Duration::from_secs(20);
    /// Of what the system says when it refuses.
    const MOST: u64 = 2000;

    pub type Hold = Child;

    pub async fn take(path: &OsStr, who: &str, why: &str) -> Result<Hold, Failure> {
        let program = program::find(OsStr::new("systemd-inhibit"), path).ok_or(Failure::Missing)?;
        let mut child = Command::new(program)
            .arg("--what=sleep")
            .arg(format!("--who={who}"))
            .arg(format!("--why={why}"))
            // The line says that the lock was granted.
            .args(["--mode=block", "sh", "-c", "echo && exec cat"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Ctrl+C in the terminal of the server is not for it.
            .process_group(0)
            .spawn()
            .map_err(|error| Failure::Refused(error.to_string()))?;
        let mut granted = String::new();
        if let Some(stdout) = child.stdout.as_mut() {
            let mut lines = BufReader::new(stdout);
            let _ = timeout(PATIENCE, lines.read_line(&mut granted)).await;
        }
        if granted.ends_with('\n') {
            return Ok(child);
        }
        let _ = child.start_kill();
        let mut said = Vec::new();
        if let Some(stderr) = child.stderr.take() {
            let _ = timeout(PATIENCE, stderr.take(MOST).read_to_end(&mut said)).await;
        }
        let _ = child.wait().await;
        Err(Failure::Refused(
            String::from_utf8_lossy(&said).trim().to_owned(),
        ))
    }

    pub fn is_lost(child: &mut Hold) -> bool {
        !matches!(child.try_wait(), Ok(None))
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::{Failure, OsStr};
    use crate::program;
    use std::process::Stdio;
    use tokio::process::{Child, Command};

    pub type Hold = Child;

    pub async fn take(path: &OsStr, _who: &str, _why: &str) -> Result<Hold, Failure> {
        let program = program::find(OsStr::new("caffeinate"), path).ok_or(Failure::Missing)?;
        Command::new(program)
            // No idle sleep, until this process ends.
            .args(["-i", "-w", &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| Failure::Refused(error.to_string()))
    }

    pub fn is_lost(child: &mut Hold) -> bool {
        !matches!(child.try_wait(), Ok(None))
    }
}

#[cfg(windows)]
mod system {
    use super::{Failure, OsStr};
    use std::os::windows::io::OwnedHandle;

    pub type Hold = OwnedHandle;

    pub async fn take(_path: &OsStr, who: &str, why: &str) -> Result<Hold, Failure> {
        crate::win32::stay_awake(&format!("{who}: {why}"))
            .map_err(|error| Failure::Refused(error.to_string()))
    }

    pub fn is_lost(_: &mut Hold) -> bool {
        false
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod system {
    use super::{Failure, OsStr};

    pub type Hold = ();

    pub async fn take(_: &OsStr, _: &str, _: &str) -> Result<Hold, Failure> {
        Err(Failure::Missing)
    }

    pub fn is_lost(_: &mut Hold) -> bool {
        false
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};

    /// A `systemd-inhibit` that does what `script` says, and the search path that finds it.
    fn fake(folder: &Path, script: &str) -> std::ffi::OsString {
        let program = folder.join("systemd-inhibit");
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        folder.as_os_str().to_owned()
    }

    async fn appears(file: &Path) -> bool {
        for _ in 0..500 {
            if file.exists() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    // One test: a script that is being written while another test forks cannot be run.
    #[tokio::test]
    async fn a_hold_is_taken_refused_or_missing() {
        let folder = tempfile::tempdir().unwrap();
        let empty = folder.path().as_os_str().to_owned();
        let missing = Hold::take(&empty, "who", "why").await;
        assert_eq!(missing.err(), Some(Failure::Missing));

        let released = folder.path().join("released");
        let held = format!(
            "while [ \"${{1#--}}\" != \"$1\" ]; do shift; done\n\"$@\"\n: > '{}'",
            released.display()
        );
        let path = fake(folder.path(), &held);
        let mut hold = Hold::take(&path, "who", "why").await.unwrap();
        assert!(!hold.is_lost() && !released.exists());
        drop(hold);
        assert!(appears(&released).await, "dropping must let go");

        let path = fake(folder.path(), "echo 'Access denied é' >&2\nexit 1");
        let refused = Hold::take(&path, "who", "why").await;
        assert_eq!(
            refused.err(),
            Some(Failure::Refused("Access denied é".into()))
        );

        let path = fake(folder.path(), "echo");
        let mut gone = Hold::take(&path, "who", "why").await.unwrap();
        for _ in 0..500 {
            if gone.is_lost() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("a program that ended holds nothing");
    }
}

// These systems grant it to anybody, so the real one is tried.
#[cfg(all(test, any(windows, target_os = "macos")))]
mod native_tests {
    use super::*;

    #[tokio::test]
    async fn the_system_grants_a_hold() {
        let path = crate::program::search_path();
        let mut hold = Hold::take(&path, "RustyCrew", "Tests are running")
            .await
            .unwrap();
        assert!(!hold.is_lost());
        drop(hold);
    }
}

//! Signalling everything a terminal started.
//!
//! An interactive shell puts each job in a process group of its own, so signalling the
//! shell's group would miss `npm run dev &`. The shell is a session leader and its jobs
//! stay in its session, so on Linux the session is swept through `/proc`. Elsewhere only
//! the shell's own group is signalled.
//!
//! A pid is only safe to signal while it cannot belong to someone else. The shell is
//! therefore reaped last: until [`Leader`] is dropped it stays a zombie, which keeps its
//! pid, and with it the session and group ids, reserved.

use std::{
    io,
    sync::{Mutex, PoisonError},
};

use nix::{
    errno::Errno,
    sys::signal::{Signal, kill, killpg},
    unistd::Pid,
};
use portable_pty::Child;

/// The shell. It leads its session, so its pid is also its session and group id.
pub(crate) struct Leader {
    pid: Pid,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    #[cfg(not(target_os = "linux"))]
    reaped: std::sync::atomic::AtomicBool,
}

impl Leader {
    pub(crate) fn new(pid: Pid, child: Box<dyn Child + Send + Sync>) -> Self {
        Self {
            pid,
            child: Mutex::new(child),
            #[cfg(not(target_os = "linux"))]
            reaped: false.into(),
        }
    }

    /// Blocks until the shell exits and returns its code, or 128 plus the signal that
    /// ended it. Leaves the zombie in place.
    #[cfg(target_os = "linux")]
    pub(crate) fn wait_exit(&self) -> io::Result<i32> {
        use nix::sys::wait::{Id, WaitPidFlag, WaitStatus, waitid};
        loop {
            match waitid(
                Id::Pid(self.pid),
                WaitPidFlag::WEXITED | WaitPidFlag::WNOWAIT,
            ) {
                Ok(WaitStatus::Exited(_, code)) => return Ok(code),
                Ok(WaitStatus::Signaled(_, signal, _)) => return Ok(128 + signal as i32),
                Ok(_) | Err(Errno::EINTR) => {}
                Err(err) => return Err(err.into()),
            }
        }
    }

    /// Without `waitid` the shell is reaped here, and never signalled again.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn wait_exit(&self) -> io::Result<i32> {
        loop {
            let status = self.child().try_wait()?;
            if let Some(status) = status {
                self.reaped
                    .store(true, std::sync::atomic::Ordering::Release);
                return Ok(i32::try_from(status.exit_code()).unwrap_or(1));
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    pub(crate) fn signal_session(&self, signal: Signal) {
        #[cfg(not(target_os = "linux"))]
        if self.reaped.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        report(self.pid, signal, killpg(self.pid, signal));
        for pid in session_members(self.pid) {
            report(pid, signal, kill(pid, signal));
        }
    }

    /// Whether `group` is the shell's own process group: the shell is in front.
    pub(crate) fn leads(&self, group: i32) -> bool {
        self.pid.as_raw() == group
    }

    /// Whether anything in the shell's session still runs. A zombie does not count.
    #[cfg(target_os = "linux")]
    pub(crate) fn session_alive(&self) -> bool {
        !session_members(self.pid).is_empty()
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn session_alive(&self) -> bool {
        !self.reaped.load(std::sync::atomic::Ordering::Acquire)
    }

    fn child(&self) -> std::sync::MutexGuard<'_, Box<dyn Child + Send + Sync>> {
        self.child.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The last holder is the thread that saw the exit, or a failed start that was just
/// killed, so this does not wait for a running shell.
impl Drop for Leader {
    fn drop(&mut self) {
        if let Err(err) = self.child().wait() {
            tracing::warn!(pid = %self.pid, "could not reap the shell: {err}");
        }
    }
}

fn report(pid: Pid, signal: Signal, result: nix::Result<()>) {
    match result {
        Ok(()) | Err(Errno::ESRCH) => {}
        Err(err) => tracing::warn!(%pid, ?signal, "could not signal a terminal process: {err}"),
    }
}

#[cfg(target_os = "linux")]
fn session_members(leader: Pid) -> Vec<Pid> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        .filter(|pid| session_of(*pid) == Some(leader.as_raw()))
        .map(Pid::from_raw)
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn session_members(_leader: Pid) -> Vec<Pid> {
    Vec::new()
}

/// The name of a process, as the system keeps it: at most 15 bytes of its program's name.
#[cfg(target_os = "linux")]
pub(crate) fn name_of(pid: i32) -> Option<String> {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn name_of(_pid: i32) -> Option<String> {
    None
}

/// The session id of a live process. Zombies have nothing left to signal, so they count
/// as gone.
#[cfg(target_os = "linux")]
fn session_of(pid: i32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name may hold spaces and parentheses: fields start after the last `)`.
    let (_, rest) = stat.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    let state = fields.next()?;
    let session = fields.nth(2)?;
    (state != "Z").then(|| session.parse().ok()).flatten()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn exists(pid: Pid) -> bool {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }

    #[test]
    fn the_pid_stays_reserved_until_the_leader_is_dropped() {
        for (script, code) in [("exit 7", 7), ("kill -USR1 $$", 138), ("true", 0)] {
            let child = std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .spawn()
                .unwrap();
            let pid = Pid::from_raw(i32::try_from(child.id()).unwrap());
            let leader = Leader::new(pid, Box::new(child));
            assert_eq!(leader.wait_exit().unwrap(), code, "{script}");
            assert!(exists(pid), "{script}: the zombie holds the pid");
            assert!(!leader.session_alive());
            drop(leader);
            assert!(!exists(pid), "{script}: reaped");
        }
    }
}

//! Signalling everything a terminal started.
//!
//! An interactive shell puts each job in a process group of its own, so signalling the
//! shell's group would miss `npm run dev &`. The shell is a session leader and its jobs
//! stay in its session, so on Linux the session is swept through `/proc`. Elsewhere the
//! shell's descendants are listed with `ps`, which misses a job that left its parent.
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
    unistd::{Pid, getsid},
};
use portable_pty::{Child, MasterPty};

/// The shell. It leads its session, so its pid is also its session and group id.
pub(crate) struct Leader {
    pid: Pid,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    #[cfg(not(target_os = "linux"))]
    reaped: std::sync::atomic::AtomicBool,
}

impl Leader {
    pub(crate) fn new(child: Box<dyn Child + Send + Sync>) -> io::Result<Self> {
        let pid = child
            .process_id()
            .and_then(|pid| i32::try_from(pid).ok())
            .ok_or_else(|| io::Error::other("it has no process id"))?;
        Ok(Self {
            pid: Pid::from_raw(pid),
            child: Mutex::new(child),
            #[cfg(not(target_os = "linux"))]
            reaped: false.into(),
        })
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
        use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
        loop {
            match waitpid(self.pid, Some(WaitPidFlag::WNOHANG)) {
                Ok(WaitStatus::Exited(_, code)) => return Ok(self.reaped(code)),
                Ok(WaitStatus::Signaled(_, signal, _)) => {
                    return Ok(self.reaped(128 + signal as i32));
                }
                Ok(_) | Err(Errno::EINTR) => {}
                Err(err) => return Err(err.into()),
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn reaped(&self, code: i32) -> i32 {
        self.reaped
            .store(true, std::sync::atomic::Ordering::Release);
        code
    }

    /// Asks the shell and its jobs to leave.
    pub(crate) fn hang_up(&self) {
        self.signal_session(Signal::SIGHUP);
    }

    pub(crate) fn kill(&self) {
        self.signal_session(Signal::SIGKILL);
    }

    fn signal_session(&self, signal: Signal) {
        #[cfg(not(target_os = "linux"))]
        if self.reaped.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        // Listed first: a killed shell leaves its jobs to init, and they are lost.
        let members = session_members(self.pid);
        report(self.pid, signal, killpg(self.pid, signal));
        for pid in members {
            report(pid, signal, kill(pid, signal));
        }
    }

    /// `Some(name)` for a program the shell started and waits for, `Some("")` when its name
    /// cannot be read, `None` when the shell is in front.
    pub(crate) fn foreground(&self, terminal: &dyn MasterPty) -> Option<String> {
        let group = terminal.process_group_leader()?;
        if group <= 0 || self.pid.as_raw() == group {
            return None;
        }
        Some(name_of(group).unwrap_or_default())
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

    pub(crate) fn holds(&self, pid: u32) -> bool {
        let pid = i32::try_from(pid).map(Pid::from_raw);
        pid.is_ok_and(|pid| getsid(Some(pid)) == Ok(self.pid))
    }

    fn child(&self) -> std::sync::MutexGuard<'_, Box<dyn Child + Send + Sync>> {
        self.child.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The last holder is the thread that saw the exit, or a failed start that was just
/// killed, so this does not wait for a running shell.
impl Drop for Leader {
    fn drop(&mut self) {
        #[cfg(not(target_os = "linux"))]
        if self.reaped.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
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
fn session_members(leader: Pid) -> Vec<Pid> {
    let table = ps(&["-A", "-o", "pid=,ppid="]).unwrap_or_default();
    descendants(leader.as_raw(), &table)
        .into_iter()
        .map(Pid::from_raw)
        .collect()
}

/// The output of `ps`, when it can run and succeeds.
#[cfg(not(target_os = "linux"))]
fn ps(args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("ps").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Everything below `root` in a table of `pid ppid` lines, as `ps` prints it. Lines that
/// are not two numbers are skipped.
#[cfg(any(test, not(target_os = "linux")))]
fn descendants(root: i32, table: &str) -> Vec<i32> {
    let pairs: Vec<(i32, i32)> = table
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (pid, parent) = (fields.next()?.parse().ok()?, fields.next()?.parse().ok()?);
            fields.next().is_none().then_some((pid, parent))
        })
        .collect();
    let mut found = Vec::new();
    let mut parents = vec![root];
    while let Some(wanted) = parents.pop() {
        for &(pid, parent) in &pairs {
            if parent == wanted && pid != root && !found.contains(&pid) {
                found.push(pid);
                parents.push(pid);
            }
        }
    }
    found
}

/// The name of a process, as the system keeps it: at most 15 bytes of its program's name.
#[cfg(target_os = "linux")]
fn name_of(pid: i32) -> Option<String> {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(not(target_os = "linux"))]
fn name_of(pid: i32) -> Option<String> {
    let command = ps(&["-o", "comm=", "-p", &pid.to_string()])?;
    let name = std::path::Path::new(command.trim()).file_name()?;
    Some(name.to_string_lossy().into_owned())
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
            let leader = Leader::new(Box::new(child)).unwrap();
            let pid = leader.pid;
            assert_eq!(leader.wait_exit().unwrap(), code, "{script}");
            assert!(exists(pid), "{script}: the zombie holds the pid");
            assert!(!leader.session_alive());
            drop(leader);
            assert!(!exists(pid), "{script}: reaped");
        }
    }
}

#[cfg(test)]
mod table_tests {
    use super::descendants;

    #[test]
    fn descendants_follow_the_parents_down() {
        let table = "  1 0\n 10 1\n 11 10\n 12 11\n 13 10\n 20 1\n 21 20\n";
        let mut found = descendants(10, table);
        found.sort_unstable();
        assert_eq!(found, [11, 12, 13]);
        assert_eq!(descendants(12, table), Vec::<i32>::new());
        assert_eq!(descendants(99, table), Vec::<i32>::new());
    }

    #[test]
    fn odd_tables_are_harmless() {
        assert!(descendants(10, "").is_empty());
        assert!(descendants(10, "garbage\n\n 11\n a b\n 11 10 extra\n").is_empty());
        // A process that is its own parent, and a loop, must not run forever.
        let mut found = descendants(10, "10 10\n11 10\n12 11\n11 12\n");
        found.sort_unstable();
        assert_eq!(found, [11, 12]);
        assert_eq!(descendants(10, " 11 10\n 11 10\n"), [11]);
    }
}

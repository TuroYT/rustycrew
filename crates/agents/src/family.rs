//! Processes below another one, found through `/proc`. Only Linux has it: elsewhere the
//! process group is all that can be ended.

use rustix::process::{Pid, Signal, kill_process};

/// A process that cannot be confused with a later one reusing its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ProcessId {
    pid: i32,
    started: u64,
}

impl ProcessId {
    pub fn new(pid: i32, stat: &Stat) -> Self {
        let started = stat.started;
        Self { pid, started }
    }

    pub fn pid(&self) -> i32 {
        self.pid
    }

    pub fn kill(&self) {
        if stat(self.pid).is_some_and(|stat| stat.started == self.started)
            && let Some(pid) = Pid::from_raw(self.pid)
        {
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

/// Everything started below `root`. Agents run commands in their own sessions, which
/// signals to the process group miss. Empty where there is no `/proc`.
pub(crate) fn descendants(root: i32) -> Vec<ProcessId> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let all: Vec<(ProcessId, i32)> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter_map(|pid| stat(pid).map(|stat| (ProcessId::new(pid, &stat), stat.parent)))
        .collect();
    let mut found = Vec::new();
    let mut parents = vec![root];
    while let Some(wanted) = parents.pop() {
        for &(process, parent) in &all {
            if parent == wanted {
                found.push(process);
                parents.push(process.pid);
            }
        }
    }
    found
}

/// What the system says about a process.
pub(crate) struct Stat {
    pub parent: i32,
    pub session: i32,
    pub started: u64,
}

pub(crate) fn stat(pid: i32) -> Option<Stat> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name sits between parentheses and may contain anything, spaces included.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    Some(Stat {
        parent: fields.nth(1)?.parse().ok()?,
        session: fields.nth(1)?.parse().ok()?,
        started: fields.nth(15)?.parse().ok()?,
    })
}

//! Signalling everything a terminal started.
//!
//! An interactive shell puts each job in a process group of its own, so signalling the
//! shell's group would miss `npm run dev &`. The shell is a session leader and its jobs
//! stay in its session, so on Linux the session is swept through `/proc`. Elsewhere only
//! the shell's own group is signalled.

use nix::{
    errno::Errno,
    sys::signal::{Signal, kill, killpg},
    unistd::Pid,
};

pub(crate) fn signal_session(leader: Pid, signal: Signal) {
    report(leader, signal, killpg(leader, signal));
    for pid in session_members(leader) {
        report(pid, signal, kill(pid, signal));
    }
}

/// Whether the shell's group or any other member of its session still runs.
pub(crate) fn session_alive(leader: Pid) -> bool {
    killpg(leader, None) != Err(Errno::ESRCH) || !session_members(leader).is_empty()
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

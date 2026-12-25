//! Agents that outlived their server. One that is killed cannot end what it started, and
//! not every agent leaves by itself when nobody reads it any more.

use crate::process::{self, ProcessId};
use std::collections::HashSet;

/// Given to every agent of a server: the data folder it works for. Only one server uses a
/// folder at a time, so agents found with it at startup belong to nobody.
pub const OWNER: &str = "RUSTYCREW_AGENT_OF";

/// Ends the agents that an earlier server left behind, with everything they started, and
/// returns how many processes that was. Programs that an agent put in a session of their
/// own, and that survived it, stay: the user may have asked for them. Does nothing where
/// there is no `/proc`.
pub fn end_orphans(owner: &str) -> usize {
    if std::env::var(OWNER).is_ok_and(|own| own == owner) {
        // This server was started by one of those agents.
        return 0;
    }
    let ours = marked(owner);
    let known: HashSet<i32> = ours.iter().map(|(process, _)| process.pid()).collect();
    let left = ours
        .iter()
        .filter(|(_, session)| !known.contains(session))
        .map(|(process, _)| *process);
    let left: Vec<ProcessId> = left.collect();
    let below = left
        .iter()
        .flat_map(|process| process::descendants(process.pid()));
    let all: HashSet<ProcessId> = left.iter().copied().chain(below).collect();
    all.iter().for_each(ProcessId::kill);
    all.len()
}

/// Processes started for `owner`, with their session.
fn marked(owner: &str) -> Vec<(ProcessId, i32)> {
    let mark = format!("{OWNER}={owner}");
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            // Before its environment: a number used again meanwhile then does not match.
            let stat = process::stat(pid)?;
            // Not readable for processes of other users.
            let environment = std::fs::read(entry.path().join("environ")).ok()?;
            let is_ours = environment
                .split(|byte| *byte == 0)
                .any(|var| var == mark.as_bytes());
            is_ours.then(|| (ProcessId::new(pid, &stat), stat.session))
        })
        .collect()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{
        os::unix::process::{CommandExt, ExitStatusExt},
        process::{Child, Command},
    };

    fn sleeper(owner: Option<&str>) -> Child {
        let mut command = Command::new("sleep");
        command.arg("600").process_group(0).env_remove(OWNER);
        if let Some(owner) = owner {
            command.env(OWNER, owner);
        }
        command.spawn().unwrap()
    }

    #[test]
    fn only_agents_of_the_same_folder_end() {
        let folder = tempfile::tempdir().unwrap();
        let owner = folder.path().to_str().unwrap();
        assert_eq!(end_orphans(owner), 0);
        let mut ours = sleeper(Some(owner));
        let longer = format!("{owner}-other");
        let mut others = [sleeper(None), sleeper(Some(&longer))];
        // The child has its environment once `spawn` returned.
        assert_eq!(end_orphans(owner), 1);
        assert_eq!(ours.wait().unwrap().signal(), Some(9));
        for other in &mut others {
            assert!(other.try_wait().unwrap().is_none());
            other.kill().unwrap();
            other.wait().unwrap();
        }
    }
}

//! Agents that outlived their server. One that is killed cannot end what it started, and
//! not every agent leaves by itself when nobody reads it any more.

use crate::{
    Launch,
    family::{self, ProcessId},
};
use std::collections::HashSet;

/// Given to every agent of a server: the data folder it works for. Only one server uses a
/// folder at a time, so agents found with it at startup belong to nobody.
const OWNER: &str = "RUSTYCREW_AGENT_OF";
/// The session of the server that started the agent, which the agent shares. Programs that
/// an agent runs apart have another one.
const SESSION: &str = "RUSTYCREW_AGENT_SESSION";

/// Lets the next server of `owner` find the agent, should this one be killed.
pub fn mark(launch: &mut Launch, owner: &str) {
    launch.env.insert(OWNER.into(), owner.into());
    if let Ok(session) = rustix::process::getsid(None) {
        let session = session.as_raw_nonzero().to_string();
        launch.env.insert(SESSION.into(), session);
    }
}

/// Ends the agents that a killed server left behind, with everything below them, and
/// returns how many processes that was. A program that an agent put in a session of its own
/// stays once the agent and the shell that started it are gone: the user may have asked for
/// it. Does nothing where there is no `/proc`.
pub fn end_orphans(owner: &str) -> usize {
    if std::env::var(OWNER).is_ok_and(|own| own == owner) {
        // This server was started by one of those agents.
        return 0;
    }
    let agents = agents_of(owner);
    let below = agents
        .iter()
        .flat_map(|process| family::descendants(process.pid()));
    let all: HashSet<ProcessId> = agents.iter().copied().chain(below).collect();
    // The agents first: one that sees its program end would go on with something else.
    agents.iter().chain(&all).for_each(ProcessId::kill);
    all.len()
}

/// Processes started for `owner` that are still in the session of their server.
fn agents_of(owner: &str) -> Vec<ProcessId> {
    let mark = format!("{OWNER}={owner}");
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            // Before its environment: a number used again meanwhile then does not match.
            let stat = family::stat(pid)?;
            // Not readable for processes of other users.
            let environment = std::fs::read(entry.path().join("environ")).ok()?;
            let session = format!("{SESSION}={}", stat.session);
            let has = |wanted: &str| {
                environment
                    .split(|byte| *byte == 0)
                    .any(|var| var == wanted.as_bytes())
            };
            (has(&mark) && has(&session)).then(|| ProcessId::new(pid, &stat))
        })
        .collect()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        os::unix::process::{CommandExt, ExitStatusExt},
        process::{Child, Command, Stdio},
    };

    fn agent(owner: &str, program: &str, args: &[&str]) -> Command {
        let mut launch = Launch {
            driver: rustycrew_proto::Driver::Claude,
            command: program.into(),
            args: Vec::new(),
            env: Default::default(),
        };
        mark(&mut launch, owner);
        let mut command = Command::new(program);
        command.args(args).process_group(0).envs(launch.env);
        command
    }

    fn sleeper(owner: Option<&str>) -> Child {
        let mut command = match owner {
            Some(owner) => agent(owner, "sleep", &["600"]),
            None => Command::new("sleep"),
        };
        if owner.is_none() {
            command.arg("600").env_remove(OWNER).env_remove(SESSION);
        }
        let child = command.spawn().unwrap();
        // `spawn` returns a moment before the environment of the new program can be read.
        let environment = format!("/proc/{}/environ", child.id());
        while std::fs::read(&environment).unwrap().is_empty() {
            std::thread::yield_now();
        }
        child
    }

    #[test]
    fn only_agents_of_the_same_folder_end() {
        let folder = tempfile::tempdir().unwrap();
        let owner = folder.path().to_str().unwrap();
        assert_eq!(end_orphans(owner), 0);
        let mut ours = sleeper(Some(owner));
        let longer = format!("{owner}-other");
        let mut others = [sleeper(None), sleeper(Some(&longer))];
        assert_eq!(end_orphans(owner), 1);
        assert_eq!(ours.wait().unwrap().signal(), Some(9));
        for other in &mut others {
            assert!(other.try_wait().unwrap().is_none());
            other.kill().unwrap();
            other.wait().unwrap();
        }
    }

    /// Runs a shell that starts a program in a session of its own, and gives its number.
    fn detached(owner: &str, script: &str) -> (Child, i32) {
        let mut shell = agent(owner, "sh", &["-c", script])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(shell.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        (shell, line.trim().parse().unwrap())
    }

    #[test]
    fn a_background_program_outlives_the_shell_that_started_it() {
        let folder = tempfile::tempdir().unwrap();
        let owner = folder.path().to_str().unwrap();
        let script = "setsid sh -c 'sleep 600 >/dev/null & echo $!'";
        let (mut shell, server) = detached(owner, script);
        shell.wait().unwrap();
        let id = ProcessId::new(server, &family::stat(server).unwrap());
        assert_eq!(end_orphans(owner), 0);
        assert!(family::stat(server).is_some());
        id.kill();
    }

    #[test]
    fn what_a_living_agent_runs_apart_ends_with_it() {
        let folder = tempfile::tempdir().unwrap();
        let owner = folder.path().to_str().unwrap();
        let script = "setsid sh -c 'echo $$; exec sleep 600 >/dev/null' & wait";
        let (mut agent, _) = detached(owner, script);
        assert!(end_orphans(owner) >= 2);
        assert_eq!(agent.wait().unwrap().signal(), Some(9));
    }
}

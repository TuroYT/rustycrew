//! Which conversations are open in a running agent.
//!
//! Each Claude Code describes itself in a file named after the number of its process, which
//! stays behind when it is killed. Codex says nothing, but keeps the file of its conversation
//! open, which only Linux shows.

use rustycrew_proto::SessionHolder;
use serde_json::Value;
use std::{collections::HashMap, fs, path::Path};

pub(super) fn claude(
    folder: &Path,
    is_ours: impl Fn(u32) -> bool,
) -> HashMap<String, SessionHolder> {
    let mut open = HashMap::new();
    for path in super::entries(folder) {
        let text = fs::read_to_string(&path).unwrap_or_default();
        let Ok(process) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(id) = process["sessionId"].as_str() else {
            continue;
        };
        let pid = process["pid"].as_u64().and_then(|pid| pid.try_into().ok());
        if is_running(&process) && !pid.is_some_and(&is_ours) {
            let holder = match process["entrypoint"].as_str() {
                Some("cli") => SessionHolder::Terminal,
                _ => SessionHolder::Program,
            };
            open.insert(id.to_owned(), holder);
        }
    }
    open
}

/// Only looks at programs called like Codex: the others hold thousands of files.
#[cfg(target_os = "linux")]
pub(super) fn codex(
    folder: &Path,
    is_ours: impl Fn(u32) -> bool,
) -> HashMap<String, SessionHolder> {
    let mut open = HashMap::new();
    // The system names files by their real place.
    let Ok(folder) = fs::canonicalize(folder) else {
        return open;
    };
    for process in super::entries(Path::new("/proc")) {
        let name = fs::read_to_string(process.join("comm")).unwrap_or_default();
        let pid = process
            .file_name()
            .and_then(|pid| pid.to_str()?.parse().ok());
        let Some(pid) = pid.filter(|_| name.starts_with("codex")) else {
            continue;
        };
        let files = super::entries(&process.join("fd"));
        let files = files.iter().filter_map(|file| fs::read_link(file).ok());
        let held: Vec<String> = files
            .filter(|file| file.starts_with(&folder))
            .filter_map(|file| {
                let id = crate::codex::history::id_of(file.file_stem()?.to_str()?)?;
                Some(id.to_owned())
            })
            .collect();
        if held.is_empty() || is_ours(pid) {
            continue;
        }
        let input = fs::read_link(process.join("fd/0"));
        let in_terminal = input.is_ok_and(|file| {
            ["/dev/pts/", "/dev/tty"].iter().any(|place| {
                file.as_os_str()
                    .as_encoded_bytes()
                    .starts_with(place.as_bytes())
            })
        });
        let holder = if in_terminal {
            SessionHolder::Terminal
        } else {
            SessionHolder::Program
        };
        open.extend(held.into_iter().map(|id| (id, holder)));
    }
    open
}

#[cfg(unix)]
fn is_running(process: &Value) -> bool {
    let Some(pid) = process["pid"].as_i64().and_then(|pid| pid.try_into().ok()) else {
        return false;
    };
    // Numbers are used again: where the system tells when a process began, it must agree.
    if cfg!(target_os = "linux") {
        let began = match &process["procStart"] {
            Value::String(ticks) => ticks.parse().ok(),
            ticks => ticks.as_u64(),
        };
        return crate::family::stat(pid)
            .is_some_and(|stat| began.is_none_or(|began: u64| stat.started == began));
    }
    // A process of another user is there too, but cannot be signalled.
    let pid = rustix::process::Pid::from_raw(pid);
    pid.is_some_and(|pid| {
        !matches!(
            rustix::process::test_kill_process(pid),
            Err(rustix::io::Errno::SRCH)
        )
    })
}

#[cfg(windows)]
fn is_running(process: &Value) -> bool {
    use std::time::{Duration, UNIX_EPOCH};
    // Numbers are used again: the process must be as old as the file says.
    let (Some(pid), Some(began)) = (process["pid"].as_u64(), process["startedAt"].as_u64()) else {
        return false;
    };
    let began = UNIX_EPOCH + Duration::from_millis(began);
    u32::try_from(pid)
        .is_ok_and(|pid| rustycrew_platform::group::is_running_since_before(pid, began))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_processes_that_still_run_hold_a_session() {
        let dir = tempfile::tempdir().unwrap();
        let own = i32::try_from(std::process::id()).unwrap();
        let began = crate::family::stat(own).unwrap().started;
        let mut child = std::process::Command::new("true").spawn().unwrap();
        child.wait().unwrap();
        let write = |name: &str, value: Value| {
            fs::write(dir.path().join(name), value.to_string()).unwrap();
        };
        write(
            "1.json",
            json!({"pid": own, "sessionId": "a", "entrypoint": "cli",
            "procStart": began.to_string()}),
        );
        write(
            "2.json",
            json!({"pid": own, "sessionId": "b", "entrypoint": "sdk-cli"}),
        );
        write(
            "3.json",
            json!({"pid": own, "sessionId": "reused", "entrypoint": "cli",
            "procStart": (began + 1).to_string()}),
        );
        write(
            "4.json",
            json!({"pid": child.id(), "sessionId": "gone", "entrypoint": "cli"}),
        );
        write("5.json", json!({"sessionId": "no pid"}));
        fs::write(dir.path().join("6.json"), "{\"pid\":").unwrap();
        let open = claude(dir.path(), |_| false);
        assert_eq!(
            open,
            HashMap::from([
                ("a".to_owned(), SessionHolder::Terminal),
                ("b".to_owned(), SessionHolder::Program),
            ])
        );
        assert!(claude(&dir.path().join("missing"), |_| false).is_empty());
        // Our own agents do not count.
        assert!(claude(dir.path(), |pid| i64::from(pid) == i64::from(own)).is_empty());
    }

    #[test]
    fn a_codex_that_runs_holds_the_file_it_writes() {
        const ID: &str = "11111111-2222-4333-8444-555555555555";
        let dir = tempfile::tempdir().unwrap();
        let day = dir.path().join("sessions/2026/12/01");
        fs::create_dir_all(&day).unwrap();
        let file = day.join(format!("rollout-2026-12-01T10-00-00-{ID}.jsonl"));
        fs::write(&file, "{}\n").unwrap();
        // A program called like it, which keeps the file open. A shell, because `sleep` can be
        // one program with many others, which does nothing under a name it does not know.
        let program = dir.path().join("codex");
        std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
        let hold = || fs::File::options().append(true).open(&file).unwrap();
        let mut child = std::process::Command::new(&program)
            .args(["-c", "read -r line"])
            .stdin(std::process::Stdio::piped())
            .stdout(hold())
            .spawn()
            .unwrap();
        let sessions = dir.path().join("sessions");
        // Its name changes once it is started, which takes a moment.
        let open = (0..500).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            Some(codex(&sessions, |_| false)).filter(|open| !open.is_empty())
        });
        let ours = codex(&sessions, |pid| pid == child.id());
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(
            open,
            Some(HashMap::from([(ID.to_owned(), SessionHolder::Program)]))
        );
        assert!(ours.is_empty());
        assert!(codex(&sessions, |_| false).is_empty());
        assert!(codex(&dir.path().join("missing"), |_| false).is_empty());
    }
}

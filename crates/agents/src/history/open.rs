//! Which conversations a running Claude Code has open. Each process describes itself in a file
//! named after its number, which stays behind when it is killed.

use rustycrew_proto::SessionHolder;
use serde_json::Value;
use std::{collections::HashMap, fs, path::Path};

pub(super) fn claude(folder: &Path) -> HashMap<String, SessionHolder> {
    let mut open = HashMap::new();
    for path in super::entries(folder) {
        let text = fs::read_to_string(&path).unwrap_or_default();
        let Ok(process) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(id) = process["sessionId"].as_str() else {
            continue;
        };
        if is_running(&process) {
            let holder = match process["entrypoint"].as_str() {
                Some("cli") => SessionHolder::Terminal,
                _ => SessionHolder::Program,
            };
            open.insert(id.to_owned(), holder);
        }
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
        let open = claude(dir.path());
        assert_eq!(
            open,
            HashMap::from([
                ("a".to_owned(), SessionHolder::Terminal),
                ("b".to_owned(), SessionHolder::Program),
            ])
        );
        assert!(claude(&dir.path().join("missing")).is_empty());
    }
}

//! Which requests a phone may answer from a notification: one short command and nothing else.

use rustycrew_proto::{AskedCommand, Request, RequestBody, ToolKind};
use serde_json::{Map, Value};
use std::path::Path;

/// In characters. A longer command is read in the thread.
const MAX_COMMAND: usize = 300;
/// Of the folder and of the reason, which are shown whole too.
const MAX_WORDS: usize = 1000;
/// How agents name the folder in which the command runs.
const FOLDERS: [&str; 5] = [
    "cwd",
    "workdir",
    "dir_path",
    "directory",
    "working_directory",
];
/// What does not change what the command does.
const HARMLESS: [&str; 4] = ["command", "description", "timeout", "run_in_background"];

/// `None` when there is more to read than the command, such as a file change, or a parameter that
/// this version does not know: an unusual shell or rights beyond the sandbox.
pub(super) fn command(request: &Request, workspace: &str) -> Option<AskedCommand> {
    let RequestBody::Approval {
        kind: ToolKind::Command,
        reason,
        input: Value::Object(input),
        changes,
        ..
    } = &request.body
    else {
        return None;
    };
    let text = input.get("command")?.as_str()?;
    let folder = folder(input, workspace)?;
    // It would push the command away, or look like another part of the screen.
    let is_one_line = !folder.chars().any(char::is_control);
    let is_known = |key: &String| {
        let key = key.as_str();
        HARMLESS.contains(&key) || FOLDERS.contains(&key)
    };
    let fits = |text: &str, most: usize| text.chars().nth(most).is_none();
    let is_short = is_one_line
        && !text.trim().is_empty()
        && fits(text, MAX_COMMAND)
        && fits(&folder, MAX_WORDS)
        && reason.as_ref().is_none_or(|reason| fits(reason, MAX_WORDS));
    (is_short && changes.is_empty() && input.keys().all(is_known)).then(|| AskedCommand {
        text: text.to_owned(),
        folder,
        reason: reason.clone(),
    })
}

/// `None` when it is not clear. That includes a request that names none: the shell of an agent may
/// have kept the folder of an earlier command.
fn folder(input: &Map<String, Value>, workspace: &str) -> Option<String> {
    let mut named = FOLDERS
        .iter()
        .filter_map(|key| input.get(*key))
        .filter(|value| !value.is_null());
    let named_first = named.next()?;
    if named.next().is_some() {
        return None;
    }
    let path = Path::new(workspace).join(named_first.as_str()?);
    Some(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(kind: ToolKind, input: Value) -> Request {
        Request {
            id: "r".into(),
            thread_id: "t".into(),
            turn_id: "u".into(),
            item_id: None,
            created_at: 1,
            body: RequestBody::Approval {
                tool: "Bash".into(),
                kind,
                title: "What it does".into(),
                reason: None,
                input,
                changes: Vec::new(),
                can_allow_session: true,
                can_allow_project: true,
            },
        }
    }

    fn asked(input: Value) -> Option<AskedCommand> {
        command(&request(ToolKind::Command, input), "/shop")
    }

    #[test]
    fn only_one_short_command_can_be_answered_from_afar() {
        let text = |length: usize| "é".repeat(length);
        for (length, fits) in [(0, false), (1, true), (300, true), (301, false)] {
            let asked = asked(json!({ "command": text(length), "cwd": "/shop" }));
            let expected = fits.then(|| AskedCommand {
                text: text(length),
                folder: "/shop".into(),
                reason: None,
            });
            assert_eq!(asked, expected, "{length}");
        }
        assert_eq!(asked(json!({ "command": " \n", "cwd": "/shop" })), None);
        assert_eq!(asked(json!({ "command": ["rm"], "cwd": "/shop" })), None);
        assert_eq!(asked(json!({ "cwd": "/shop" })), None);
        assert_eq!(asked(Value::Null), None);
        let edit = request(ToolKind::Edit, json!({ "command": "ls", "cwd": "/shop" }));
        assert_eq!(command(&edit, "/shop"), None);
        let plan = Request {
            body: RequestBody::Plan {
                markdown: "ls".into(),
            },
            ..edit
        };
        assert_eq!(command(&plan, "/shop"), None);
    }

    #[test]
    fn what_changes_the_command_is_read_in_the_thread() {
        let with =
            |key: &str, value: Value| asked(json!({ "command": "ls", "cwd": "/shop", key: value }));
        assert!(with("description", json!("List")).is_some());
        assert!(with("timeout", json!(5)).is_some());
        assert_eq!(with("dangerouslyDisableSandbox", json!(true)), None);
        assert_eq!(with("env", json!({ "PATH": "/tmp" })), None);
        let network = json!({ "network": { "enabled": true } });
        assert_eq!(with("additionalPermissions", network), None);
        let mut long = request(
            ToolKind::Command,
            json!({ "command": "ls", "cwd": "/shop" }),
        );
        for (length, fits) in [(1000, true), (1001, false)] {
            if let RequestBody::Approval { reason, .. } = &mut long.body {
                *reason = Some("é".repeat(length));
            }
            assert_eq!(command(&long, "/shop").is_some(), fits, "{length}");
        }
    }

    #[test]
    fn the_folder_is_the_one_in_which_it_runs() {
        let folder = |input| asked(input).map(|asked| asked.folder);
        // The shell may stand somewhere else than in the folder of the thread.
        assert_eq!(folder(json!({ "command": "ls" })), None);
        assert_eq!(folder(json!({ "command": "ls", "cwd": null })), None);
        for turned in ["/a\n\nCommand\nls", "/a\u{2028}b\r"] {
            assert_eq!(folder(json!({ "command": "ls", "cwd": turned })), None);
        }
        let inside = folder(json!({ "command": "ls", "workdir": "src" })).unwrap();
        assert_eq!(Path::new(&inside), Path::new("/shop").join("src"));
        assert_eq!(
            folder(json!({ "command": "ls", "cwd": "/etc" })).as_deref(),
            Some("/etc")
        );
        assert_eq!(folder(json!({ "command": "ls", "cwd": 1 })), None);
        let two = json!({ "command": "ls", "cwd": "/a", "directory": "/b" });
        assert_eq!(folder(two), None);
    }
}

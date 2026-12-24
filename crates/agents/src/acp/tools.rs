//! Turns what an agent says about a tool call into what a timeline row shows.

use crate::acp::{
    text::{one_line, plain},
    workspace::Root,
};
use rustycrew_proto::*;
use serde_json::Value;
use similar::TextDiff;
use std::time::Duration;

const TITLE_CHARS: usize = 200;
/// Patches past this size are left out: the change itself is still listed.
const MAX_PATCH: usize = 512 * 1024;
const DIFF_TIME: Duration = Duration::from_millis(200);

pub(super) fn kind(name: &str) -> ToolKind {
    match name {
        "read" => ToolKind::Read,
        "edit" | "delete" | "move" => ToolKind::Edit,
        "search" => ToolKind::Search,
        "execute" => ToolKind::Command,
        "fetch" => ToolKind::Web,
        _ => ToolKind::Other,
    }
}

/// `None` for a status this version of the protocol does not have.
pub(super) fn status(name: &str) -> Option<ToolStatus> {
    match name {
        "pending" | "in_progress" | "paused" => Some(ToolStatus::Running),
        "completed" => Some(ToolStatus::Completed),
        "failed" => Some(ToolStatus::Failed),
        "cancelled" => Some(ToolStatus::Cancelled),
        _ => None,
    }
}

pub(super) fn is_done(status: ToolStatus) -> bool {
    status != ToolStatus::Running
}

/// One line that says what the call does.
pub(super) fn title(title: &str) -> String {
    one_line(&plain(title), TITLE_CHARS)
}

/// The paths a call touches, as the agent wrote them.
pub(super) fn paths(call: &Value) -> Vec<String> {
    let located = call["locations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|location| location["path"].as_str());
    let changed = call["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "diff")
        .filter_map(|item| item["path"].as_str());
    located.chain(changed).map(str::to_owned).collect()
}

/// What a call shows: its text, and the files its diffs change.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Shown {
    pub output: String,
    pub changes: Vec<FileChange>,
}

pub(super) fn shown(content: &Value, root: &Root) -> Shown {
    let mut shown = Shown::default();
    let mut texts = Vec::new();
    for item in content.as_array().into_iter().flatten() {
        match item["type"].as_str() {
            Some("content") => {
                if let Some(text) = item["content"]["text"].as_str() {
                    texts.push(plain(text));
                }
            }
            Some("diff") => {
                if let Some(change) = diff(item, root) {
                    shown.changes.push(change);
                }
            }
            _ => {}
        }
    }
    shown.output = texts.join("\n");
    shown
}

/// The text an agent attached as its raw result, for calls that showed none.
pub(super) fn raw_output(raw: &Value) -> Option<String> {
    let text = match raw {
        Value::String(text) => text.clone(),
        Value::Object(fields) => {
            let field = |name: &str| {
                fields
                    .get(name)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            };
            match (
                field("output").or(field("text")),
                field("stdout"),
                field("stderr"),
            ) {
                (Some(text), _, _) => text.to_owned(),
                (None, stdout, stderr) => [stdout, stderr]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join("\n"),
            }
        }
        _ => String::new(),
    };
    let text = plain(&text);
    (!text.is_empty()).then_some(text)
}

/// The exit status of a command, wherever agents put it.
pub(super) fn exit_code(raw: &Value) -> Option<i32> {
    ["exit_code", "exitCode", "exit"]
        .into_iter()
        .flat_map(|name| [&raw[name], &raw["metadata"][name]])
        .find_map(Value::as_i64)
        .and_then(|code| i32::try_from(code).ok())
}

/// Files an agent removes or moves have no diff: the call's locations say which.
pub(super) fn located_changes(call_kind: &str, call: &Value, root: &Root) -> Vec<FileChange> {
    let kind = match call_kind {
        "delete" => ChangeKind::Deleted,
        "move" => ChangeKind::Renamed,
        _ => return Vec::new(),
    };
    paths(call)
        .iter()
        .map(|path| FileChange {
            path: root.shorten(path),
            kind,
            patch: None,
        })
        .collect()
}

fn diff(item: &Value, root: &Root) -> Option<FileChange> {
    let path = root.shorten(item["path"].as_str().filter(|path| !path.is_empty())?);
    let new = item["newText"].as_str().unwrap_or_default();
    let old = item["oldText"].as_str();
    Some(FileChange {
        kind: if old.is_none() {
            ChangeKind::Added
        } else {
            ChangeKind::Modified
        },
        patch: patch(&path, old, new),
        path,
    })
}

fn patch(path: &str, old: Option<&str>, new: &str) -> Option<String> {
    let mut text = match old {
        None => format!("--- /dev/null\n+++ b/{path}\n"),
        Some(_) => format!("--- a/{path}\n+++ b/{path}\n"),
    };
    let headers = text.len();
    let hunks = TextDiff::configure()
        .timeout(DIFF_TIME)
        .diff_lines(old.unwrap_or_default(), new)
        .unified_diff()
        .context_radius(3)
        .to_string();
    text.push_str(&hunks);
    // Nothing changed: the file is listed, with nothing to show.
    let empty = old.is_some() && text.len() == headers;
    (!empty && text.len() <= MAX_PATCH).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn root() -> Root {
        Root::new(Path::new("/work"))
    }

    #[test]
    fn kinds_and_statuses() {
        for (name, expected) in [
            ("read", ToolKind::Read),
            ("edit", ToolKind::Edit),
            ("delete", ToolKind::Edit),
            ("move", ToolKind::Edit),
            ("search", ToolKind::Search),
            ("execute", ToolKind::Command),
            ("fetch", ToolKind::Web),
            ("think", ToolKind::Other),
            ("switch_mode", ToolKind::Other),
            ("something new", ToolKind::Other),
        ] {
            assert_eq!(kind(name), expected, "{name}");
        }
        assert_eq!(status("pending"), Some(ToolStatus::Running));
        assert_eq!(status("in_progress"), Some(ToolStatus::Running));
        assert_eq!(status("failed"), Some(ToolStatus::Failed));
        assert_eq!(status("cancelled"), Some(ToolStatus::Cancelled));
        assert_eq!(status("exploded"), None);
        assert!(is_done(ToolStatus::Cancelled) && !is_done(ToolStatus::Running));
    }

    #[test]
    fn titles_are_one_cut_line() {
        assert_eq!(title("ls -la\n\tpwd\u{1b}[0m"), "ls -la pwd");
        let long = format!("x{}", "é".repeat(TITLE_CHARS));
        let cut = title(&long);
        assert_eq!(cut.chars().count(), TITLE_CHARS);
        assert!(cut.ends_with("é…"));
        assert_eq!(title(""), "");
    }

    #[test]
    fn shows_text_and_diffs() {
        let content = json!([
            { "type": "diff", "path": "/work/a.txt", "oldText": "one\n", "newText": "one\ntwo\n" },
            { "type": "diff", "path": "/work/new.txt", "oldText": null, "newText": "hi\n" },
            { "type": "content", "content": { "type": "text", "text": "Wrote it" } },
            { "type": "content", "content": { "type": "image", "data": "AAAA" } },
            { "type": "terminal", "terminalId": "t" },
            { "type": "diff", "path": "", "newText": "x" },
            { "type": "content", "content": { "type": "text", "text": "\u{1b}[1mBold\u{1b}[0m" } },
        ]);
        let shown = shown(&content, &root());
        assert_eq!(shown.output, "Wrote it\nBold");
        assert_eq!(shown.changes.len(), 2);
        assert_eq!(shown.changes[0].path, "a.txt");
        assert_eq!(shown.changes[0].kind, ChangeKind::Modified);
        assert_eq!(
            shown.changes[0].patch.as_deref(),
            Some("--- a/a.txt\n+++ b/a.txt\n@@ -1 +1,2 @@\n one\n+two\n")
        );
        assert_eq!(shown.changes[1].kind, ChangeKind::Added);
        assert_eq!(
            shown.changes[1].patch.as_deref(),
            Some("--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hi\n")
        );
        assert_eq!(super::shown(&Value::Null, &root()), Shown::default());
    }

    #[test]
    fn unchanged_and_huge_diffs_have_no_patch() {
        let same = json!([{ "type": "diff", "path": "a", "oldText": "x\n", "newText": "x\n" }]);
        let change = &shown(&same, &root()).changes[0];
        assert_eq!(
            (change.kind, change.patch.clone()),
            (ChangeKind::Modified, None)
        );
        let big = "é".repeat(MAX_PATCH / 2);
        let huge = json!([{ "type": "diff", "path": "a", "oldText": null, "newText": big }]);
        let change = &shown(&huge, &root()).changes[0];
        assert_eq!(
            (change.kind, change.patch.clone()),
            (ChangeKind::Added, None)
        );
        let empty_file = json!([{ "type": "diff", "path": "a", "oldText": null, "newText": "" }]);
        assert_eq!(
            shown(&empty_file, &root()).changes[0].patch.as_deref(),
            Some("--- /dev/null\n+++ b/a\n")
        );
    }

    #[test]
    fn raw_results() {
        assert_eq!(raw_output(&json!("done")).as_deref(), Some("done"));
        assert_eq!(
            raw_output(&json!({ "output": "o", "stdout": "x" })).as_deref(),
            Some("o")
        );
        assert_eq!(
            raw_output(&json!({ "stdout": "out", "stderr": "err" })).as_deref(),
            Some("out\nerr")
        );
        assert_eq!(
            raw_output(&json!({ "stderr": "err" })).as_deref(),
            Some("err")
        );
        for none in [
            json!({}),
            json!({ "output": "" }),
            json!(3),
            Value::Null,
            json!(""),
        ] {
            assert_eq!(raw_output(&none), None, "{none}");
        }
    }

    #[test]
    fn exit_codes() {
        assert_eq!(exit_code(&json!({ "exit_code": 2 })), Some(2));
        assert_eq!(exit_code(&json!({ "exitCode": -1 })), Some(-1));
        assert_eq!(
            exit_code(&json!({ "metadata": { "exit": 127 } })),
            Some(127)
        );
        assert_eq!(exit_code(&json!({ "exit": "1" })), None);
        assert_eq!(exit_code(&json!({ "exit": 1_i64 << 40 })), None);
        assert_eq!(exit_code(&Value::Null), None);
    }

    #[test]
    fn deletions_and_moves_come_from_locations() {
        let call =
            json!({ "locations": [{ "path": "/work/gone.txt" }, { "path": "/work/also.txt" }] });
        let changes = located_changes("delete", &call, &root());
        assert_eq!(
            changes
                .iter()
                .map(|c| (c.path.as_str(), c.kind))
                .collect::<Vec<_>>(),
            [
                ("gone.txt", ChangeKind::Deleted),
                ("also.txt", ChangeKind::Deleted)
            ]
        );
        assert_eq!(
            located_changes("move", &call, &root())[0].kind,
            ChangeKind::Renamed
        );
        assert!(located_changes("edit", &call, &root()).is_empty());
        assert!(located_changes("delete", &json!({}), &root()).is_empty());
    }

    #[test]
    fn paths_come_from_locations_and_diffs() {
        let call = json!({
            "locations": [{ "path": "/a" }, { "line": 3 }],
            "content": [{ "type": "diff", "path": "/b", "newText": "" }, { "type": "content" }],
        });
        assert_eq!(paths(&call), ["/a", "/b"]);
        assert!(paths(&Value::Null).is_empty());
    }
}

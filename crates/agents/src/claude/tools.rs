//! Turns Claude Code's tool inputs and results into what a timeline row shows.

use crate::{
    changes::{MAX_PATCH, Root, hunks},
    text::{cut, one_line},
};
use rustycrew_proto::*;
use serde_json::Value;
use std::{fmt::Write, io::Read};

/// The tool that runs the scripts of Code Mode.
pub(super) const SCRIPT: &str = "REPL";
const TITLE_CHARS: usize = 200;
/// Files past this size are not read to draw a diff.
const MAX_DIFFED: u64 = 1024 * 1024;

pub(super) fn kind(name: &str) -> ToolKind {
    match name {
        "Bash" | "PowerShell" | "BashOutput" | "KillShell" | "Monitor" => ToolKind::Command,
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => ToolKind::Edit,
        "Read" => ToolKind::Read,
        "Grep" | "Glob" | "LS" | "LSP" | "ToolSearch" => ToolKind::Search,
        "WebFetch" | "WebSearch" => ToolKind::Web,
        "Agent" | "Task" | "Workflow" => ToolKind::Subagent,
        "ListMcpResourcesTool" | "ReadMcpResourceTool" | "ReadMcpResourceDirTool" => ToolKind::Mcp,
        _ if name.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

enum Current {
    Missing,
    Text(String),
    /// Too large, binary, or not a file.
    Unreadable,
}

/// The file as it is now.
fn current(root: &Root, path: &str) -> Current {
    let Ok(file) = std::fs::File::open(root.join(path)) else {
        return Current::Missing;
    };
    let small = file
        .metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_DIFFED);
    let mut text = String::new();
    if small && file.take(MAX_DIFFED).read_to_string(&mut text).is_ok() {
        Current::Text(text)
    } else {
        Current::Unreadable
    }
}

/// One line that says what the call does.
pub(super) fn title(name: &str, input: &Value, root: &Root) -> String {
    let field = |key: &str| input[key].as_str().filter(|text| !text.trim().is_empty());
    let path = |key: &str| field(key).map(|path| root.shorten(path));
    let title = match name {
        "Bash" | "PowerShell" | "Monitor" => field("command").map(str::to_owned),
        "Edit" | "Write" | "MultiEdit" | "Read" => path("file_path"),
        "NotebookEdit" => path("notebook_path"),
        "Grep" | "Glob" => field("pattern").map(|pattern| match path("path") {
            Some(path) => format!("{pattern} in {path}"),
            None => pattern.to_owned(),
        }),
        "LS" => path("path"),
        "ToolSearch" | "WebSearch" => field("query").map(str::to_owned),
        "WebFetch" => field("url").map(str::to_owned),
        "Agent" | "Task" => field("description").or(field("prompt")).map(str::to_owned),
        "Workflow" => Some(workflow_name(input)),
        "StructuredOutput" => Some("Hand in the result".to_owned()),
        SCRIPT => Some(field("description").unwrap_or("Run a script").to_owned()),
        "Skill" => field("skill").map(|skill| format!("Skill {skill}")),
        "AskUserQuestion" => input["questions"][0]["question"]
            .as_str()
            .map(str::to_owned),
        "EnterPlanMode" => Some("Switch to plan mode".to_owned()),
        "ExitPlanMode" => Some("Start working on the plan".to_owned()),
        _ => mcp_title(name),
    };
    let title = title
        .or_else(|| field("description").map(str::to_owned))
        .unwrap_or_else(|| name.to_owned());
    one_line(&title, TITLE_CHARS)
}

/// `mcp__github__list_issues` reads better as `github: list_issues`.
fn mcp_title(name: &str) -> Option<String> {
    let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
    Some(format!("{server}: {tool}"))
}

/// What an edit is about to do, compared with the files as they are now.
pub(super) fn proposed(name: &str, input: &Value, root: &Root) -> Vec<FileChange> {
    let text = |key: &str| input[key].as_str().unwrap_or_default();
    let change = match name {
        "Write" => proposed_write(text("file_path"), text("content"), root),
        "Edit" => proposed_edits(text("file_path"), std::slice::from_ref(input), root),
        "MultiEdit" => {
            let edits = input["edits"].as_array().map_or(&[][..], Vec::as_slice);
            proposed_edits(text("file_path"), edits, root)
        }
        "NotebookEdit" => FileChange {
            path: root.shorten(text("notebook_path")),
            kind: ChangeKind::Modified,
            patch: None,
        },
        _ => return Vec::new(),
    };
    if change.path.is_empty() {
        return Vec::new();
    }
    vec![change]
}

fn proposed_write(path: &str, content: &str, root: &Root) -> FileChange {
    let short = root.shorten(path);
    let (kind, patch) = match current(root, path) {
        Current::Missing => (ChangeKind::Added, patch(&short, None, content)),
        Current::Text(old) => (ChangeKind::Modified, patch(&short, Some(&old), content)),
        Current::Unreadable => (ChangeKind::Modified, None),
    };
    FileChange {
        path: short,
        kind,
        patch,
    }
}

fn proposed_edits(path: &str, edits: &[Value], root: &Root) -> FileChange {
    let short = root.shorten(path);
    let (kind, patch) = match current(root, path) {
        Current::Missing => {
            let created = edits
                .iter()
                .all(|edit| edit["old_string"].as_str().unwrap_or_default().is_empty());
            if created {
                let content: String = edits
                    .iter()
                    .filter_map(|edit| edit["new_string"].as_str())
                    .collect();
                (ChangeKind::Added, patch(&short, None, &content))
            } else {
                (ChangeKind::Modified, fragments(&short, edits))
            }
        }
        Current::Text(old) => {
            let patch = match apply(&old, edits) {
                Some(new) => patch(&short, Some(&old), &new),
                // Already applied, or about to fail: show the requested text by itself.
                None => fragments(&short, edits),
            };
            (ChangeKind::Modified, patch)
        }
        Current::Unreadable => (ChangeKind::Modified, fragments(&short, edits)),
    };
    FileChange {
        path: short,
        kind,
        patch,
    }
}

fn apply(content: &str, edits: &[Value]) -> Option<String> {
    let mut content = content.to_owned();
    for edit in edits {
        let old = edit["old_string"].as_str().filter(|old| !old.is_empty())?;
        let new = edit["new_string"].as_str()?;
        if !content.contains(old) {
            return None;
        }
        content = if edit["replace_all"].as_bool().unwrap_or(false) {
            content.replace(old, new)
        } else {
            content.replacen(old, new, 1)
        };
    }
    Some(content)
}

/// Hunks made from the replaced strings alone. Their line numbers are relative.
fn fragments(path: &str, edits: &[Value]) -> Option<String> {
    let mut text = headers(path, false);
    let empty = text.len();
    for edit in edits {
        let old = edit["old_string"].as_str().unwrap_or_default();
        let new = edit["new_string"].as_str().unwrap_or_default();
        text.push_str(&hunks(old, new));
    }
    (text.len() > empty && text.len() <= MAX_PATCH).then_some(text)
}

fn patch(path: &str, old: Option<&str>, new: &str) -> Option<String> {
    let mut text = headers(path, old.is_none());
    text.push_str(&hunks(old.unwrap_or_default(), new));
    (text.len() <= MAX_PATCH).then_some(text)
}

fn headers(path: &str, added: bool) -> String {
    if added {
        format!("--- /dev/null\n+++ b/{path}\n")
    } else {
        format!("--- a/{path}\n+++ b/{path}\n")
    }
}

/// The change as Claude Code made it, from the structured result of an edit tool.
pub(super) fn applied(result: &Value, root: &Root) -> Option<FileChange> {
    let path = root.shorten(result["filePath"].as_str()?);
    if result["type"] == "create" {
        let patch = patch(&path, None, result["content"].as_str().unwrap_or_default());
        return Some(FileChange {
            path,
            kind: ChangeKind::Added,
            patch,
        });
    }
    let hunks = result["structuredPatch"].as_array()?;
    if hunks.is_empty() {
        return None;
    }
    let mut patch = headers(&path, false);
    for hunk in hunks {
        let at = |key: &str| hunk[key].as_u64().unwrap_or_default();
        // Writing to a String cannot fail.
        let _ = writeln!(
            patch,
            "@@ -{},{} +{},{} @@",
            at("oldStart"),
            at("oldLines"),
            at("newStart"),
            at("newLines")
        );
        for line in hunk["lines"].as_array().into_iter().flatten() {
            patch.push_str(line.as_str().unwrap_or_default());
            patch.push('\n');
        }
    }
    Some(FileChange {
        path,
        kind: ChangeKind::Modified,
        patch: (patch.len() <= MAX_PATCH).then_some(patch),
    })
}

/// The change that a call of the past asked for. Files have changed since, so they are not
/// read: a new file and an edited one look alike until the result tells.
pub(super) fn recorded(name: &str, input: &Value, root: &Root) -> Vec<FileChange> {
    let path = match kind(name) {
        ToolKind::Edit => input["file_path"]
            .as_str()
            .or(input["notebook_path"].as_str()),
        _ => None,
    };
    let Some(path) = path.filter(|path| !path.is_empty()) else {
        return Vec::new();
    };
    let path = root.shorten(path);
    let patch = match name {
        "Edit" => fragments(&path, std::slice::from_ref(input)),
        "MultiEdit" => input["edits"]
            .as_array()
            .and_then(|edits| fragments(&path, edits)),
        _ => None,
    };
    vec![FileChange {
        path,
        kind: ChangeKind::Modified,
        patch,
    }]
}

/// Writes what came back into the row of a call. `stopped` tells that a failure is the
/// user's doing.
pub(super) fn settle(
    call: &mut ToolCall,
    block: &Value,
    result: &Value,
    root: &Root,
    stopped: bool,
) {
    if call.name == SCRIPT && result.is_object() {
        return settle_script(call, result, stopped);
    }
    let failed = block["is_error"].as_bool().unwrap_or(false);
    call.output = output(&block["content"]);
    call.status = match (failed, stopped) {
        (false, _) => ToolStatus::Completed,
        (true, true) => ToolStatus::Cancelled,
        (true, false) => ToolStatus::Failed,
    };
    match call.kind {
        ToolKind::Command => {
            if let Some((code, rest)) = exit_code(&call.output).filter(|_| failed) {
                let rest = rest.to_owned();
                call.exit_code = Some(code);
                call.output = rest;
            } else if !failed && result["returnCodeInterpretation"].is_null() {
                // A code with a meaning, such as grep's 1, is not given.
                call.exit_code = Some(0);
            }
            if call.output == NO_OUTPUT {
                call.output.clear();
            }
        }
        ToolKind::Edit if !failed => {
            if let Some(change) = applied(result, root) {
                call.changes = vec![change];
            }
        }
        ToolKind::Subagent if !failed => {
            if let Some(report) = report(result) {
                call.output = report;
            }
            if let Some(agent) = &mut call.agent {
                agent.tokens = result["totalTokens"].as_u64().or(agent.tokens);
                agent.tool_calls = count(&result["totalToolUseCount"]).or(agent.tool_calls);
                if let Some(name) = result["workflowName"].as_str() {
                    agent.title = one_line(name, TITLE_CHARS);
                    call.title.clone_from(&agent.title);
                }
            }
        }
        _ => {}
    }
    call.background = !failed && in_background(result);
    if call.background {
        call.status = ToolStatus::Running;
        call.exit_code = None;
    }
}

/// The same for a script of Code Mode, from what it printed and returned.
pub(super) fn settle_script(call: &mut ToolCall, result: &Value, stopped: bool) {
    let text = |key: &str| match &result[key] {
        Value::Null => String::new(),
        Value::String(text) => text.trim_end().to_owned(),
        other => other.to_string(),
    };
    let error = text("error");
    call.status = match (error.is_empty(), stopped) {
        (true, _) => ToolStatus::Completed,
        (false, true) => ToolStatus::Cancelled,
        (false, false) => ToolStatus::Failed,
    };
    let parts = [text("stdout"), text("result"), text("stderr"), error];
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    call.output = parts.collect::<Vec<_>>().join("\n");
}

/// What the model is told when a command printed nothing.
pub(super) const NO_OUTPUT: &str = "(Bash completed with no output)";

/// The text of a tool result, which is a string or a list of blocks. Images are left out.
pub(super) fn output(content: &Value) -> String {
    let text = match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    match text
        .strip_prefix("<tool_use_error>")
        .and_then(|text| text.strip_suffix("</tool_use_error>"))
    {
        Some(error) => error.to_owned(),
        None => text,
    }
}

/// Splits the `Exit code N` line Claude Code puts before the output of a failed command.
pub(super) fn exit_code(output: &str) -> Option<(i32, &str)> {
    let rest = output.strip_prefix("Exit code ")?;
    let (code, rest) = rest.split_once('\n').unwrap_or((rest, ""));
    Some((code.trim().parse().ok()?, rest))
}

/// The final report of a subagent, without the bookkeeping meant for the model.
pub(super) fn report(result: &Value) -> Option<String> {
    let report = output(result.get("content").filter(|content| content.is_array())?);
    (!report.is_empty()).then_some(report)
}

/// The title of a call of which only the name and a few words are known.
pub(super) fn titled(name: &str, about: &str) -> String {
    let title = match about.trim() {
        "" => mcp_title(name).unwrap_or_else(|| match name {
            "StructuredOutput" => "Hand in the result".to_owned(),
            _ => name.to_owned(),
        }),
        about if kind(name) == ToolKind::Mcp => {
            let tool = mcp_title(name).unwrap_or_else(|| name.to_owned());
            format!("{tool} {about}")
        }
        about => about.to_owned(),
    };
    one_line(&title, TITLE_CHARS)
}

/// A saved workflow is called by its name. A new one has it at the top of its script.
fn workflow_name(input: &Value) -> String {
    let given = input["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty());
    let name = given.or_else(|| {
        let (_, after) = input["script"].as_str()?.split_once("name:")?;
        let after = after.trim_start();
        let quote = after
            .chars()
            .next()
            .filter(|c| matches!(c, '\'' | '"' | '`'))?;
        after[1..]
            .split(quote)
            .next()
            .filter(|name| !name.is_empty())
    });
    one_line(name.unwrap_or("Workflow"), TITLE_CHARS)
}

pub(super) fn count(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok()
}

pub(super) fn subagent(name: &str, input: &Value) -> SubagentInfo {
    if name == "Workflow" {
        return SubagentInfo {
            title: workflow_name(input),
            run: true,
            ..SubagentInfo::default()
        };
    }
    let text = |key: &str| {
        let text = input[key].as_str().map(str::trim);
        text.filter(|text| !text.is_empty()).map(str::to_owned)
    };
    SubagentInfo {
        title: text("description")
            .or_else(|| text("subagent_type"))
            .unwrap_or_else(|| "Subagent".to_owned()),
        model: text("model"),
        ..SubagentInfo::default()
    }
}

/// A finished call whose work goes on in the background.
pub(super) fn in_background(result: &Value) -> bool {
    matches!(
        result["status"].as_str(),
        Some("async_launched" | "remote_launched")
    ) || result["backgroundTaskId"].is_string()
}

/// The file that a command in the background prints to, which its answer names.
pub fn output_file(call: &ToolCall) -> Option<std::path::PathBuf> {
    const END: &str = ".output";
    let (_, rest) = call.output.split_once("Output is being written to: ")?;
    let line = rest.lines().next()?;
    let end = line.rfind(END)? + END.len();
    Some(line[..end].into())
}

pub(super) fn questions(input: &Value) -> Vec<Question> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    list(&input["questions"])
        .iter()
        .enumerate()
        .map(|(index, question)| Question {
            id: index.to_string(),
            header: cut(&text(&question["header"]), 60).to_owned(),
            text: text(&question["question"]),
            options: list(&question["options"])
                .iter()
                .map(|option| QuestionOption {
                    label: text(&option["label"]),
                    description: text(&option["description"]),
                })
                .collect(),
            multiple: question["multiSelect"].as_bool().unwrap_or(false),
            allow_other: true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn root() -> (tempfile::TempDir, Root) {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path());
        (dir, root)
    }

    fn patch_of(changes: &[FileChange]) -> &str {
        changes[0].patch.as_deref().unwrap()
    }

    #[test]
    fn the_file_of_a_background_command_is_read_from_its_answer() {
        let file = |output: &str| {
            output_file(&ToolCall {
                output: output.into(),
                ..ToolCall::new("Bash", ToolKind::Command, "x")
            })
        };
        let said = "Command running in background with ID: b1. Output is being written to: ";
        let after = " You will be notified when it completes.\nSession cwd remains /a.output";
        for path in ["/tmp/my.output dir/tasks/b1.output", r"C:\Temp\é\b1.output"] {
            assert_eq!(file(&format!("{said}{path}.{after}")), Some(path.into()));
            assert_eq!(file(&format!("{said}{path}")), Some(path.into()));
        }
        for text in ["", said, "b1.output", "Monitor started (task b1)"] {
            assert_eq!(file(text), None, "{text}");
        }
        assert_eq!(file(&format!("{said}\n/tmp/b1.output")), None);
    }

    #[test]
    fn titles() {
        let root = Root::new(Path::new("/work"));
        for (name, input, expected) in [
            ("Bash", json!({"command": "ls -la\npwd"}), "ls -la pwd"),
            ("Edit", json!({"file_path": "/work/src/a.rs"}), "src/a.rs"),
            ("Read", json!({"file_path": "/etc/hosts"}), "/etc/hosts"),
            (
                "Grep",
                json!({"pattern": "fn", "path": "/work/src"}),
                "fn in src",
            ),
            ("Glob", json!({"pattern": "*.rs"}), "*.rs"),
            ("LS", json!({"path": "/work"}), "."),
            (
                "Agent",
                json!({"description": "Look around"}),
                "Look around",
            ),
            ("mcp__git__log", json!({}), "git: log"),
            ("mcp__odd", json!({}), "mcp__odd"),
            ("Bash", json!({}), "Bash"),
            ("Bash", Value::Null, "Bash"),
            ("Brand", json!({"description": "New tool"}), "New tool"),
        ] {
            assert_eq!(title(name, &input, &root), expected);
        }
    }

    #[test]
    fn title_is_cut_between_characters() {
        let command = format!("x{}", "é".repeat(TITLE_CHARS));
        let title = title(
            "Bash",
            &json!({ "command": command }),
            &Root::new(Path::new("/")),
        );
        assert_eq!(title.chars().count(), TITLE_CHARS);
        assert!(title.ends_with("é…"));
    }

    #[test]
    fn write_new_file() {
        let (_dir, root) = root();
        let changes = proposed(
            "Write",
            &json!({"file_path": "a.txt", "content": "hi\n"}),
            &root,
        );
        assert_eq!(changes[0].kind, ChangeKind::Added);
        assert_eq!(
            patch_of(&changes),
            "--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1 @@\n+hi\n"
        );
        let empty = proposed(
            "Write",
            &json!({"file_path": "a.txt", "content": ""}),
            &root,
        );
        assert_eq!(patch_of(&empty), "--- /dev/null\n+++ b/a.txt\n");
    }

    #[test]
    fn edit_shows_real_line_numbers() {
        let (dir, root) = root();
        let lines: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        std::fs::write(dir.path().join("a.txt"), lines).unwrap();
        let path = dir.path().join("a.txt");
        let input = json!({"file_path": path, "old_string": "line 10\n", "new_string": "é\n"});
        let changes = proposed("Edit", &input, &root);
        assert_eq!(changes[0].path, "a.txt");
        assert!(patch_of(&changes).contains("@@ -7,7 +7,7 @@"));
        assert!(patch_of(&changes).contains("-line 10\n+é\n"));
    }

    #[test]
    fn edit_that_does_not_match_still_shows_the_request() {
        let (dir, root) = root();
        std::fs::write(dir.path().join("a.txt"), "other").unwrap();
        let input = json!({"file_path": "a.txt", "old_string": "x", "new_string": "y"});
        assert!(patch_of(&proposed("Edit", &input, &root)).contains("-x"));
        let missing = json!({"file_path": "b.txt", "old_string": "x", "new_string": "y"});
        assert!(patch_of(&proposed("Edit", &missing, &root)).contains("+y"));
        assert!(proposed("Edit", &json!({}), &root).is_empty());
        assert!(proposed("Bash", &json!({"command": "ls"}), &root).is_empty());
    }

    #[test]
    fn multi_edit_applies_in_order() {
        let (dir, root) = root();
        std::fs::write(dir.path().join("a.txt"), "a a\n").unwrap();
        let input = json!({"file_path": "a.txt", "edits": [
            {"old_string": "a", "new_string": "b", "replace_all": true},
            {"old_string": "b", "new_string": "c"},
        ]});
        assert!(patch_of(&proposed("MultiEdit", &input, &root)).contains("+c b"));
    }

    #[test]
    fn large_and_binary_files_are_not_diffed() {
        let (dir, root) = root();
        let path = dir.path().join("a");
        let edit = json!({"file_path": "a", "old_string": "a\n", "new_string": "b\n"});
        let limit = usize::try_from(MAX_DIFFED).unwrap();
        for (size, header) in [(limit, "@@ -1,4 +1,4 @@"), (limit + 2, "@@ -1 +1 @@")] {
            std::fs::write(&path, "a\n".repeat(size / 2)).unwrap();
            let changes = proposed("Edit", &edit, &root);
            assert!(patch_of(&changes).contains(header), "{size}");
        }
        for content in [vec![b'a'; limit + 1], vec![0xff, 0xfe]] {
            std::fs::write(&path, content).unwrap();
            let changes = proposed("Write", &json!({"file_path": "a", "content": "x"}), &root);
            assert_eq!(
                (changes[0].kind, &changes[0].patch),
                (ChangeKind::Modified, &None)
            );
        }
    }

    #[test]
    fn huge_patches_are_left_out() {
        let (_dir, root) = root();
        let content = "é".repeat(MAX_PATCH / 2);
        let changes = proposed(
            "Write",
            &json!({"file_path": "a", "content": content}),
            &root,
        );
        assert_eq!(
            (changes[0].kind, &changes[0].patch),
            (ChangeKind::Added, &None)
        );
    }

    #[test]
    fn applied_changes_come_from_the_result() {
        let root = Root::new(Path::new("/work"));
        let result = json!({"filePath": "/work/a", "structuredPatch": [
            {"oldStart": 3, "oldLines": 1, "newStart": 3, "newLines": 2,
             "lines": ["-a", "+b", "+c", "\\ No newline at end of file"]}]});
        let change = applied(&result, &root).unwrap();
        assert_eq!(
            change.patch.unwrap(),
            "--- a/a\n+++ b/a\n@@ -3,1 +3,2 @@\n-a\n+b\n+c\n\\ No newline at end of file\n"
        );
        let created = json!({"type": "create", "filePath": "/work/b", "content": "x\n",
            "structuredPatch": []});
        assert_eq!(applied(&created, &root).unwrap().kind, ChangeKind::Added);
        assert_eq!(applied(&json!({"stdout": ""}), &root), None);
        assert_eq!(applied(&json!("Error: no"), &root), None);
    }

    #[test]
    fn outputs() {
        let blocks = json!([
            {"type": "text", "text": "a"},
            {"type": "image", "source": {"data": "AAAA"}},
            {"type": "text", "text": "b"},
        ]);
        assert_eq!(output(&blocks), "a\nb");
        assert_eq!(output(&json!([])), "");
        assert_eq!(output(&Value::Null), "");
        assert_eq!(
            output(&json!("<tool_use_error>No such tool</tool_use_error>")),
            "No such tool"
        );
        assert_eq!(exit_code("Exit code 2\nboom"), Some((2, "boom")));
        assert_eq!(exit_code("Exit code 127"), Some((127, "")));
        assert_eq!(exit_code("Exit code unknown\nx"), None);
        assert_eq!(exit_code("hi"), None);
    }
}

//! Turns Codex's thread items into what a timeline row shows.

use super::{
    patch,
    text::{cut_middle, inner_command},
};
use crate::changes::Root;
use crate::text::{one_line, plain};
use rustycrew_proto::*;
use serde_json::{Value, json};

const TITLE_CHARS: usize = 200;
/// Output kept per tool call, in bytes.
pub(super) const MAX_OUTPUT: usize = 256 * 1024;

/// One row, or nothing.
#[derive(Debug, PartialEq)]
pub(super) enum Shape {
    Text {
        thought: bool,
        text: String,
    },
    Tool(Box<ToolCall>),
    Compacted,
    /// The user's own message, and the items this driver does not draw.
    Ignore,
}

/// `done` tells that the item is final: some items have no status of their own.
pub(super) fn shape(item: &Value, root: &Root, done: bool, now: Millis) -> Shape {
    let text = |key: &str| item[key].as_str().unwrap_or_default().to_owned();
    let call = match item["type"].as_str().unwrap_or_default() {
        "agentMessage" | "plan" => {
            return Shape::Text {
                thought: false,
                text: text("text"),
            };
        }
        "reasoning" => {
            return Shape::Text {
                thought: true,
                text: reasoning(item),
            };
        }
        "contextCompaction" => return Shape::Compacted,
        "commandExecution" => command(item, done),
        "fileChange" => file_change(item, root, done),
        "mcpToolCall" => mcp(item, done),
        "dynamicToolCall" => dynamic(item, done),
        "collabAgentToolCall" => collab(item, done),
        "webSearch" => web_search(item, done),
        "imageView" => image_view(item, root, done),
        _ => return Shape::Ignore,
    };
    Shape::Tool(Box::new(ended(call, now)))
}

fn reasoning(item: &Value) -> String {
    // The summary is what Codex wants shown. Raw content only exists on some models.
    let parts = |key: &str| -> Vec<&str> {
        let list = item[key].as_array().into_iter().flatten();
        list.filter_map(Value::as_str)
            .filter(|part| !part.trim().is_empty())
            .collect()
    };
    let summary = parts("summary");
    if summary.is_empty() {
        parts("content")
    } else {
        summary
    }
    .join("\n\n")
}

pub(super) fn status(status: &str) -> Option<ToolStatus> {
    match status {
        "inProgress" => Some(ToolStatus::Running),
        "completed" => Some(ToolStatus::Completed),
        "failed" => Some(ToolStatus::Failed),
        "declined" | "interrupted" => Some(ToolStatus::Cancelled),
        _ => None,
    }
}

/// Items without a status are running until they are completed.
fn status_of(item: &Value, done: bool) -> ToolStatus {
    item["status"].as_str().and_then(status).unwrap_or(if done {
        ToolStatus::Completed
    } else {
        ToolStatus::Running
    })
}

fn ended(mut call: ToolCall, now: Millis) -> ToolCall {
    if call.status != ToolStatus::Running {
        call.ended_at = Some(now);
    }
    call
}

/// A call that never got its result, because the turn ended first.
pub(super) fn abandoned(mut call: ToolCall, now: Millis) -> ToolCall {
    call.status = ToolStatus::Cancelled;
    call.ended_at = Some(now);
    call
}

fn call(name: &str, kind: ToolKind, title: String, status: ToolStatus) -> ToolCall {
    ToolCall {
        status,
        ..ToolCall::new(name, kind, title)
    }
}

/// The command as the user typed it, without the shell around it.
pub(super) fn command_title(command: &str) -> String {
    one_line(inner_command(command), TITLE_CHARS)
}

fn command(item: &Value, done: bool) -> ToolCall {
    let command = item["command"].as_str().unwrap_or_default();
    let mut row = call(
        "shell",
        ToolKind::Command,
        command_title(command),
        status_of(item, done),
    );
    row.input = json!({ "command": inner_command(command), "cwd": item["cwd"] });
    row.exit_code = item["exitCode"]
        .as_i64()
        .and_then(|code| i32::try_from(code).ok());
    set_output(
        &mut row,
        item["aggregatedOutput"].as_str().unwrap_or_default(),
    );
    row
}

fn set_output(row: &mut ToolCall, output: &str) {
    let (output, cut) = cut_middle(&plain(output), MAX_OUTPUT);
    row.output = output;
    row.output_truncated = cut;
}

fn file_change(item: &Value, root: &Root, done: bool) -> ToolCall {
    let changes = patch::changes(&item["changes"], root);
    let mut row = call(
        "apply_patch",
        ToolKind::Edit,
        patch::title(&changes),
        status_of(item, done),
    );
    row.input = json!({ "paths": changes.iter().map(|change| &change.path).collect::<Vec<_>>() });
    row.changes = changes;
    row
}

fn mcp(item: &Value, done: bool) -> ToolCall {
    let server = item["server"].as_str().unwrap_or("mcp");
    let tool = item["tool"].as_str().unwrap_or("tool");
    let mut row = call(
        &format!("mcp__{server}__{tool}"),
        ToolKind::Mcp,
        one_line(&format!("{server}: {tool}"), TITLE_CHARS),
        status_of(item, done),
    );
    row.input = item["arguments"].clone();
    let output = match item["error"]["message"].as_str() {
        Some(error) => error.to_owned(),
        None => content_text(&item["result"]["content"]),
    };
    set_output(&mut row, &output);
    row
}

fn dynamic(item: &Value, done: bool) -> ToolCall {
    let tool = item["tool"].as_str().unwrap_or("tool");
    let mut status = status_of(item, done);
    if status == ToolStatus::Completed && item["success"] == false {
        status = ToolStatus::Failed;
    }
    let mut row = call(tool, ToolKind::Other, one_line(tool, TITLE_CHARS), status);
    row.input = item["arguments"].clone();
    set_output(&mut row, &content_text(&item["contentItems"]));
    row
}

/// Starts an agent, or deals with those that are there already.
fn collab(item: &Value, done: bool) -> ToolCall {
    let tool = item["tool"].as_str().unwrap_or("agent");
    let prompt = item["prompt"].as_str().unwrap_or_default();
    let status = status_of(item, done);
    if tool == "spawnAgent" {
        let mut row = agent("Agent", prompt, item["model"].as_str());
        row.status = status;
        return row;
    }
    let title = match tool {
        "wait" => "Wait for the agents",
        "sendInput" | "sendMessage" | "followupTask" => "Send an agent a message",
        "resumeAgent" => "Wake an agent up",
        "closeAgent" => "Close an agent",
        "interruptAgent" => "Interrupt an agent",
        "listAgents" => "List the agents",
        other => other,
    };
    let title = match prompt.trim() {
        "" => title.to_owned(),
        prompt => format!("{title}: {prompt}"),
    };
    let title = one_line(&title, TITLE_CHARS);
    let mut row = call(tool, ToolKind::Other, title, status);
    row.input = json!({ "prompt": prompt });
    row
}

/// The row of an agent that works.
pub(super) fn agent(name: &str, prompt: &str, model: Option<&str>) -> ToolCall {
    let title = match prompt.trim() {
        "" => name,
        prompt => prompt,
    };
    let title = one_line(title, TITLE_CHARS);
    let kind = ToolKind::Subagent;
    let mut row = call("spawnAgent", kind, title, ToolStatus::Running);
    row.agent = Some(SubagentInfo {
        title: row.title.clone(),
        model: model.map(str::to_owned),
        ..SubagentInfo::default()
    });
    row.input = json!({ "prompt": prompt });
    row
}

fn web_search(item: &Value, done: bool) -> ToolCall {
    let query = item["query"].as_str().unwrap_or_default();
    let mut row = call(
        "web_search",
        ToolKind::Web,
        one_line(query, TITLE_CHARS),
        status_of(item, done),
    );
    row.input = json!({ "query": query });
    row
}

fn image_view(item: &Value, root: &Root, done: bool) -> ToolCall {
    let path = root.shorten(item["path"].as_str().unwrap_or_default());
    let mut row = call(
        "view_image",
        ToolKind::Read,
        one_line(&path, TITLE_CHARS),
        status_of(item, done),
    );
    row.input = json!({ "path": path });
    row
}

/// The text of MCP content blocks. Images and other blocks are named, not shown.
fn content_text(content: &Value) -> String {
    let blocks = content.as_array().into_iter().flatten();
    let lines: Vec<String> = blocks
        .filter_map(
            |block| match (block["text"].as_str(), block["type"].as_str()) {
                (Some(text), _) => Some(text.to_owned()),
                (None, Some(kind)) if kind.to_ascii_lowercase().contains("image") => {
                    Some("[image]".to_owned())
                }
                _ => None,
            },
        )
        .collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn shape_of(item: &Value, done: bool) -> Shape {
        shape(item, &Root::new(Path::new("/work")), done, 9)
    }

    fn tool(item: &Value, done: bool) -> ToolCall {
        match shape_of(item, done) {
            Shape::Tool(call) => *call,
            other => panic!("not a tool: {other:?}"),
        }
    }

    #[test]
    fn messages_and_thoughts() {
        let message = json!({"type": "agentMessage", "id": "m", "text": "Hello"});
        assert_eq!(
            shape_of(&message, true),
            Shape::Text {
                thought: false,
                text: "Hello".into()
            }
        );
        let thought = json!({"type": "reasoning", "summary": ["First", " ", "Second"],
            "content": ["raw"]});
        assert_eq!(
            shape_of(&thought, true),
            Shape::Text {
                thought: true,
                text: "First\n\nSecond".into()
            }
        );
        let raw = json!({"type": "reasoning", "summary": [], "content": ["raw"]});
        assert_eq!(
            shape_of(&raw, true),
            Shape::Text {
                thought: true,
                text: "raw".into()
            }
        );
        assert_eq!(
            shape_of(&json!({"type": "contextCompaction"}), true),
            Shape::Compacted
        );
        for ignored in ["userMessage", "somethingNew", ""] {
            assert_eq!(shape_of(&json!({"type": ignored}), true), Shape::Ignore);
        }
        assert_eq!(shape_of(&Value::Null, true), Shape::Ignore);
    }

    #[test]
    fn commands() {
        let item = json!({"type": "commandExecution", "status": "completed", "exitCode": 2,
            "command": "/bin/bash -lc 'cargo test  --all'", "cwd": "/work",
            "aggregatedOutput": "\u{1b}[31mred\u{1b}[0m\nok"});
        let row = tool(&item, true);
        assert_eq!((row.name.as_str(), row.kind), ("shell", ToolKind::Command));
        assert_eq!(row.title, "cargo test --all");
        assert_eq!(row.status, ToolStatus::Completed);
        assert_eq!((row.exit_code, row.ended_at), (Some(2), Some(9)));
        assert_eq!(row.output, "red\nok");
        assert_eq!(row.input["command"], "cargo test  --all");
        let running = json!({"type": "commandExecution", "status": "inProgress",
            "command": "sleep 5", "aggregatedOutput": null, "exitCode": null});
        let row = tool(&running, false);
        assert_eq!(
            (row.status, row.ended_at, row.exit_code),
            (ToolStatus::Running, None, None)
        );
        assert_eq!(row.output, "");
    }

    #[test]
    fn long_output_is_cut_in_the_middle() {
        let output = format!("{}é{}", "a".repeat(MAX_OUTPUT), "z".repeat(MAX_OUTPUT));
        let item = json!({"type": "commandExecution", "status": "completed", "command": "x",
            "aggregatedOutput": output});
        let row = tool(&item, true);
        assert!(row.output_truncated);
        assert!(row.output.len() < MAX_OUTPUT + 100);
        assert!(row.output.starts_with('a') && row.output.ends_with('z'));
    }

    #[test]
    fn statuses() {
        for (text, expected) in [
            ("inProgress", ToolStatus::Running),
            ("completed", ToolStatus::Completed),
            ("failed", ToolStatus::Failed),
            ("declined", ToolStatus::Cancelled),
            ("interrupted", ToolStatus::Cancelled),
        ] {
            assert_eq!(status(text), Some(expected));
        }
        assert_eq!(status("later"), None);
        // No status of its own: the event decides.
        let search = json!({"type": "webSearch", "query": "rust  async"});
        assert_eq!(tool(&search, false).status, ToolStatus::Running);
        let row = tool(&search, true);
        assert_eq!(
            (row.status, row.title.as_str(), row.kind),
            (ToolStatus::Completed, "rust async", ToolKind::Web)
        );
        let strange = json!({"type": "webSearch", "status": "weird"});
        assert_eq!(tool(&strange, true).status, ToolStatus::Completed);
    }

    #[test]
    fn file_changes() {
        let item = json!({"type": "fileChange", "status": "inProgress", "changes": [
            {"path": "/work/a.txt", "kind": {"type": "add"}, "diff": "hi\n"},
            {"path": "/work/b.txt", "kind": {"type": "delete"}, "diff": "bye\n"},
        ]});
        let row = tool(&item, false);
        assert_eq!(
            (row.name.as_str(), row.kind),
            ("apply_patch", ToolKind::Edit)
        );
        assert_eq!(row.title, "a.txt and 1 more");
        assert_eq!(row.changes.len(), 2);
        assert_eq!(row.changes[0].kind, ChangeKind::Added);
        assert_eq!(row.input["paths"], json!(["a.txt", "b.txt"]));
        let empty = tool(&json!({"type": "fileChange", "changes": []}), false);
        assert_eq!(empty.title, "File changes");
    }

    #[test]
    fn mcp_calls() {
        let item = json!({"type": "mcpToolCall", "server": "docs", "tool": "search",
            "status": "completed", "arguments": {"q": 1},
            "result": {"content": [{"type": "text", "text": "found"},
                {"type": "image", "data": "AAAA"}, {"type": "resource"}]}});
        let row = tool(&item, true);
        assert_eq!(
            (row.name.as_str(), row.kind),
            ("mcp__docs__search", ToolKind::Mcp)
        );
        assert_eq!(
            (row.title.as_str(), row.output.as_str()),
            ("docs: search", "found\n[image]")
        );
        assert_eq!(row.input, json!({"q": 1}));
        let failed = json!({"type": "mcpToolCall", "server": "docs", "tool": "search",
            "status": "failed", "error": {"message": "no route"}, "result": null});
        let row = tool(&failed, true);
        assert_eq!(
            (row.status, row.output.as_str()),
            (ToolStatus::Failed, "no route")
        );
    }

    #[test]
    fn other_tools() {
        let dynamic = json!({"type": "dynamicToolCall", "tool": "lookup", "status": "completed",
            "success": false, "contentItems": [{"type": "inputText", "text": "nope"}]});
        let row = tool(&dynamic, true);
        assert_eq!(
            (row.status, row.kind, row.output.as_str()),
            (ToolStatus::Failed, ToolKind::Other, "nope")
        );
        let agent = json!({"type": "collabAgentToolCall", "tool": "spawnAgent",
            "status": "inProgress", "prompt": "Review\nthe diff"});
        let row = tool(&agent, false);
        assert_eq!(
            (row.kind, row.title.as_str()),
            (ToolKind::Subagent, "Review the diff")
        );
        let quiet = json!({"type": "collabAgentToolCall", "tool": "wait", "status": "failed"});
        let row = tool(&quiet, true);
        assert_eq!(
            (row.title.as_str(), row.kind, row.agent),
            ("Wait for the agents", ToolKind::Other, None)
        );
        let view = json!({"type": "imageView", "path": "/work/shot.png"});
        let row = tool(&view, true);
        assert_eq!((row.title.as_str(), row.kind), ("shot.png", ToolKind::Read));
    }

    #[test]
    fn abandoned_calls_end_cancelled() {
        let item = json!({"type": "commandExecution", "status": "inProgress", "command": "x"});
        let row = abandoned(tool(&item, false), 12);
        assert_eq!(
            (row.status, row.ended_at),
            (ToolStatus::Cancelled, Some(12))
        );
    }
}

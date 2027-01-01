//! What plan mode lets through without a question.
//!
//! Claude Code has a plan mode of its own, but a rule of the user ("always allow `npm`") goes
//! before it. So RustyCrew is asked before every call, and sends whatever may change something to
//! the user. The list is of what is known to only read: everything else asks.

use rustycrew_platform::path::with_slashes;
use serde_json::Value;

mod git;
mod shell;

/// What only looks, or only changes the conversation itself. Claude Code still decides on
/// these by its own rules.
const HARMLESS: [&str; 27] = [
    "Read",
    "Glob",
    "Grep",
    "LS",
    "LSP",
    "NotebookRead",
    "ToolSearch",
    "WebSearch",
    "WebFetch",
    "ListMcpResourcesTool",
    "ReadMcpResourceTool",
    "ReadMcpResourceDirTool",
    "ListAgents",
    "BashOutput",
    "KillShell",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskOutput",
    "TaskStop",
    "TaskUpdate",
    "TodoWrite",
    "AskUserQuestion",
    "EnterPlanMode",
    "ExitPlanMode",
    "ReportFindings",
    "StructuredOutput",
];
/// The tools of this server, which looks at plan mode itself.
const OWN_TOOLS: &str = "mcp__rustycrew__";

const COMMAND: &str =
    "Plan mode: RustyCrew does not know this command as one that only reads, so it asks.";
const EDIT: &str = "Plan mode: this changes a file.";
const OTHER: &str = "Plan mode: this may change something, so RustyCrew asks.";

/// Why the user has to be asked about a call, if they have to. `planning` is what the thread is
/// set to; Claude Code can also have gone into plan mode by itself, which the call tells.
/// `at_root` tells that the shell stands in the folder of the thread.
pub(super) fn objection(call: &Value, planning: bool, at_root: bool) -> Option<&'static str> {
    let native = call["permission_mode"] == "plan";
    if !planning && !native {
        return None;
    }
    let input = &call["tool_input"];
    match call["tool_name"].as_str().unwrap_or_default() {
        name if HARMLESS.contains(&name) => None,
        // What a subagent does is asked about one call at a time, like the rest. One that gets a
        // copy of the files or a mode of its own is more than that.
        "Agent" | "Task" if input["isolation"].is_null() && input["mode"].is_null() => None,
        "Bash" => {
            let command = input["command"].as_str().unwrap_or_default();
            let boxed = matches!(
                input["dangerouslyDisableSandbox"],
                Value::Null | Value::Bool(false)
            );
            (!boxed || !shell::only_reads(command, at_root)).then_some(COMMAND)
        }
        "PowerShell" | "Monitor" => Some(COMMAND),
        // In its own plan mode, Claude Code asks about every file but the plan.
        "Write" | "Edit" | "MultiEdit" if native && is_plan(input) => None,
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => Some(EDIT),
        name if planning && name.starts_with(OWN_TOOLS) => None,
        _ => Some(OTHER),
    }
}

fn is_plan(input: &Value) -> bool {
    let path = with_slashes(input["file_path"].as_str().unwrap_or_default());
    let mut parts = path.rsplit('/');
    let is_text = parts.next().is_some_and(|name| name.ends_with(".md"));
    is_text && parts.next() == Some("plans") && !path.split('/').any(|part| part == "..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn asks(mode: &str, planning: bool, tool: &str, input: Value) -> bool {
        let call = json!({ "permission_mode": mode, "tool_name": tool, "tool_input": input });
        objection(&call, planning, true).is_some()
    }

    #[test]
    fn nothing_is_asked_outside_plan_mode() {
        for mode in ["default", "acceptEdits", "bypassPermissions", ""] {
            assert!(!asks(mode, false, "Bash", json!({ "command": "rm -rf x" })));
            assert!(!asks(mode, false, "Write", json!({ "file_path": "/a" })));
        }
    }

    #[test]
    fn either_side_can_be_in_plan_mode() {
        // The thread plans although Claude Code did not follow, and the other way round.
        for (mode, planning) in [("bypassPermissions", true), ("plan", false), ("plan", true)] {
            assert!(asks(
                mode,
                planning,
                "Bash",
                json!({ "command": "touch a" })
            ));
            assert!(!asks(mode, planning, "Bash", json!({ "command": "ls" })));
            assert!(asks(
                mode,
                planning,
                "Edit",
                json!({ "file_path": "/w/a.rs" })
            ));
            assert!(!asks(
                mode,
                planning,
                "Read",
                json!({ "file_path": "/w/a.rs" })
            ));
        }
    }

    #[test]
    fn what_is_not_known_asks() {
        for tool in [
            "",
            "bash",
            "PowerShell",
            "Monitor",
            "Workflow",
            "REPL",
            "Skill",
            "NotebookEdit",
            "EnterWorktree",
            "CronCreate",
            "SendMessage",
            "mcp__github__create_issue",
            "mcp__rustycrew_other__x",
            "SomethingNew",
        ] {
            assert!(
                asks("plan", true, tool, json!({ "command": "ls" })),
                "{tool}"
            );
        }
        assert!(
            objection(&json!({}), true, true).is_some(),
            "a call without a name"
        );
        assert!(asks("plan", true, "Bash", json!({})), "no command");
        assert!(asks("plan", true, "Bash", json!({ "command": ["ls"] })));
        let free = json!({ "command": "ls", "dangerouslyDisableSandbox": true });
        assert!(asks("plan", true, "Bash", free));
    }

    #[test]
    fn a_subagent_may_look_around_too() {
        assert!(!asks("plan", true, "Agent", json!({ "prompt": "look" })));
        assert!(asks(
            "plan",
            true,
            "Agent",
            json!({ "isolation": "worktree" })
        ));
        assert!(asks(
            "plan",
            true,
            "Task",
            json!({ "mode": "bypassPermissions" })
        ));
    }

    #[test]
    fn the_tools_of_this_server_only_pass_when_it_knows_about_the_plan() {
        assert!(!asks(
            "plan",
            true,
            "mcp__rustycrew__thread_read",
            json!({})
        ));
        assert!(asks(
            "plan",
            false,
            "mcp__rustycrew__thread_read",
            json!({})
        ));
    }

    #[test]
    fn only_the_plan_file_can_be_written() {
        let write = |mode, path: &str| asks(mode, true, "Write", json!({ "file_path": path }));
        assert!(!write("plan", "/home/u/.claude/plans/x.md"));
        for path in [
            "/w/plans/x.rs",
            "/w/plans/a/x.md",
            "/w/x.md",
            "/w/plans/../plans/x.md",
            "plans",
            "",
        ] {
            assert!(write("plan", path), "{path}");
        }
        // Claude Code would not ask there by itself.
        assert!(write("bypassPermissions", "/home/u/.claude/plans/x.md"));
    }
}

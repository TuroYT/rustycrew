//! The tools: what they are called, what they take and which function runs them.

use super::{Answer, Ctx, ToolError, args::Args, schedules, secrets, threads};
use serde_json::{Value, json};

/// `None` when no tool has this name.
pub async fn run(ctx: &Ctx, name: &str, args: &Args) -> Option<Result<Answer, ToolError>> {
    let result = match name {
        "crew_overview" => threads::overview(ctx).await,
        "thread_list" => threads::list(ctx, args).await,
        "thread_read" => threads::read(ctx, args).await,
        "thread_start" => threads::start(ctx, args).await,
        "delegate_task" => threads::delegate(ctx, args).await,
        "thread_wait" => threads::wait(ctx, args).await,
        "thread_send" => threads::send(ctx, args).await,
        "thread_stop" => threads::stop(ctx, args).await,
        "schedule_create" => schedules::create(ctx, args).await,
        "schedule_list" => schedules::list(ctx).await,
        "schedule_delete" => schedules::delete(ctx, args).await,
        "request_secret" => secrets::request(ctx, args).await,
        _ => return None,
    };
    Some(result.map(Answer::from))
}

pub fn tool(name: &str, title: &str, description: &str, schema: Value, read_only: bool) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": schema,
        "annotations": {
            "title": title,
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "openWorldHint": false,
        },
    })
}

pub fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

/// Properties shared by the tools that start a thread.
fn start_properties(extra: Value) -> Value {
    let mut properties = json!({
        "title": {"type": "string", "description": "Short title for the thread. Chosen from the work when omitted."},
        "project_id": {"type": "string", "description": "Project to work in. Defaults to the project of this thread."},
        "isolation": {"type": "string", "enum": ["shared", "worktree"], "description": "shared works in the project folder (default). worktree works on its own git branch in a separate folder, so it cannot disturb other work."},
        "base_branch": {"type": "string", "description": "Branch a worktree starts from. Defaults to the current branch."},
        "agent": {"type": "string", "description": "Agent id from crew_overview. Defaults to the agent of this thread."},
        "model": {"type": "string", "description": "Model id from crew_overview."},
        "effort": {"type": "string", "description": "Reasoning level the model offers."},
        "mode": {"type": "string", "enum": ["supervised", "accept_edits", "auto", "full_access"], "description": "Permission mode. Defaults to this thread's own and can never be higher."},
        "plan": {"type": "boolean", "description": "Plan first and change nothing until a person approves the plan. Always so while this thread is planning."},
    });
    if let (Some(base), Some(more)) = (properties.as_object_mut(), extra.as_object()) {
        base.extend(more.clone());
    }
    properties
}

pub fn all() -> Vec<Value> {
    let thread_id = json!({"type": "string", "description": "Thread id."});
    let wait_seconds = |default: u64| json!({"type": "integer", "minimum": 1, "maximum": 45, "description": format!("Seconds to wait, at most 45. Default {default}. A timeout does not stop the thread.")});
    let recurrence = json!({
        "type": "object",
        "description": "When it runs. {\"type\":\"every\",\"minutes\":30}, {\"type\":\"daily\",\"hour\":9,\"minute\":0,\"weekdays\":[0,1,2,3,4]} (local server time, 0 is Monday, empty means every day) or {\"type\":\"once\",\"at\":\"2026-12-25 09:00\"} (also \"in_minutes\":10).",
        "properties": {
            "type": {"type": "string", "enum": ["every", "daily", "once"]},
            "minutes": {"type": "integer"},
            "hour": {"type": "integer"},
            "minute": {"type": "integer"},
            "weekdays": {"type": "array", "items": {"type": "integer"}},
            "at": {"type": "string"},
            "in_minutes": {"type": "integer"},
        },
        "required": ["type"],
    });
    vec![
        tool(
            "crew_overview",
            "Overview of the crew",
            "Lists the projects, the agents with their models, the limits of delegation and this thread's own state. Call it before starting or delegating work.",
            object(json!({}), &[]),
            true,
        ),
        tool(
            "thread_list",
            "List threads",
            "Lists threads, most recent first. Filter by project, status, words of the title or branch, or the threads this one started (children_of: \"me\").",
            object(
                json!({
                    "project_id": {"type": "string"},
                    "status": {"type": "string", "enum": ["any", "idle", "starting", "running", "needs_approval", "needs_answer", "failed"]},
                    "query": {"type": "string", "description": "Words of the title or branch."},
                    "children_of": {"type": "string", "description": "A thread id, or \"me\"."},
                    "archived": {"type": "boolean", "description": "List archived threads instead."},
                    "limit": {"type": "integer", "description": "At most 100. Default 30."},
                    "offset": {"type": "integer"},
                }),
                &[],
            ),
            true,
        ),
        tool(
            "thread_read",
            "Read a thread",
            "Reads the newest items of a thread, a page at a time. Long texts are cut: read one item whole with item and offset. Use before to go further back.",
            object(
                json!({
                    "thread_id": thread_id,
                    "view": {"type": "string", "enum": ["messages", "all"], "description": "messages (default) skips tool calls and reasoning."},
                    "limit": {"type": "integer", "description": "Items per page, at most 50. Default 20."},
                    "before": {"type": "integer", "description": "Only items with a lower ordinal: next_before of the previous page."},
                    "max_chars": {"type": "integer", "description": "Longest text of one item, at most 20000. Default 4000."},
                    "item": {"type": "integer", "description": "Ordinal of one item to read in full, page by page."},
                    "offset": {"type": "integer", "description": "With item: the character to start at."},
                }),
                &["thread_id"],
            ),
            true,
        ),
        tool(
            "thread_start",
            "Start a thread",
            "Starts a new thread that works on a prompt by itself, without telling you when it ends. Use delegate_task when you need its answer.",
            object(
                start_properties(
                    json!({"prompt": {"type": "string", "description": "What the thread should do. Without it the thread waits for a person."}}),
                ),
                &[],
            ),
            false,
        ),
        tool(
            "delegate_task",
            "Hand a task to another thread",
            "Starts a child thread on a task. When it ends you receive its last answer as a message, unless you waited for it. With wait set, this call waits up to 45 seconds and returns the answer if it is ready. You cannot answer its questions or approvals: a person does. At most 8 children work at once and tasks go 3 levels deep.",
            object(
                start_properties(json!({
                    "task": {"type": "string", "description": "A complete task: the child knows nothing of this conversation. Give context, files and what the answer should contain."},
                    "wait": {"type": "boolean", "description": "Wait for the answer."},
                    "timeout_seconds": wait_seconds(45),
                })),
                &["task"],
            ),
            false,
        ),
        tool(
            "thread_wait",
            "Wait for a thread",
            "Waits until a thread is done, or needs a person, or the time is up. Returns its last answer when it is done.",
            object(
                json!({"thread_id": thread_id, "timeout_seconds": wait_seconds(30)}),
                &["thread_id"],
            ),
            true,
        ),
        tool(
            "thread_send",
            "Message a thread",
            "Sends a message to another thread. It is queued behind the running turn, or with delivery steer handed to the agent at once. Refused for archived threads, threads with more rights than this one, and threads waiting for a person.",
            object(
                json!({
                    "thread_id": thread_id,
                    "message": {"type": "string"},
                    "delivery": {"type": "string", "enum": ["queue", "steer"]},
                    "client_request_id": {"type": "string", "description": "Send the same value to retry without sending twice."},
                }),
                &["thread_id", "message"],
            ),
            false,
        ),
        tool(
            "thread_stop",
            "Stop a thread",
            "Stops the turn a thread is working on. Queued messages wait until a person resumes them.",
            object(json!({"thread_id": thread_id}), &["thread_id"]),
            false,
        ),
        tool(
            "schedule_create",
            "Create a schedule",
            "Sends a prompt on a schedule: to a new thread each time (default), or to an existing thread with thread_id (this thread's own id works). A thread's schedule never has more rights than this thread.",
            object(
                start_properties(json!({
                    "name": {"type": "string"},
                    "prompt": {"type": "string"},
                    "recurrence": recurrence,
                    "every_minutes": {"type": "integer", "description": "Shortcut for a recurrence that repeats every so many minutes."},
                    "thread_id": {"type": "string", "description": "Send the prompt to this thread instead of starting a new one."},
                    "enabled": {"type": "boolean"},
                })),
                &["name", "prompt"],
            ),
            false,
        ),
        tool(
            "schedule_list",
            "List schedules",
            "Lists every schedule with its next run and the last error.",
            object(json!({}), &[]),
            true,
        ),
        tool(
            "schedule_delete",
            "Delete a schedule",
            "Deletes a schedule made by this thread or by a thread it started. The threads it ran in stay.",
            object(json!({"schedule_id": {"type": "string"}}), &["schedule_id"]),
            false,
        ),
        tool(
            "request_secret",
            "Ask for a secret",
            "Asks the person for a password, an API key or a token on a private card, outside the conversation. You get the path of a file that holds it, readable for 24 hours, and never the secret itself. Never ask for a secret in chat. While the status is waiting, call again with the same name.",
            object(
                json!({
                    "name": {"type": "string", "description": "What it is, in a few words or as a variable, such as STRIPE_API_KEY. The same name finds the same card."},
                    "reason": {"type": "string", "description": "What you need it for and with which rights, in one sentence. The person reads it."},
                    "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 45, "description": "Seconds to wait, at most 45. Default 45. The card stays open after that."},
                }),
                &["name", "reason"],
            ),
            false,
        ),
    ]
}

#[cfg(test)]
#[path = "../../../../docs/generated.rs"]
mod generated;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_lists_every_tool() {
        use super::generated::{cell, check};
        let mut text =
            String::from("| Tool | What the agent is told | Parameters |\n|---|---|---|\n");
        for tool in all() {
            let schema = &tool["inputSchema"];
            let required = schema["required"].as_array().unwrap();
            let names = schema["properties"].as_object().unwrap().keys();
            let names: Vec<String> = names
                .map(|name| match required.iter().any(|needed| needed == name) {
                    true => format!("**`{name}`**"),
                    false => format!("`{name}`"),
                })
                .collect();
            let names = if names.is_empty() {
                "none".to_owned()
            } else {
                names.join(", ")
            };
            text += &format!(
                "| `{}` | {} | {names} |\n",
                tool["name"].as_str().unwrap(),
                cell(tool["description"].as_str().unwrap()),
            );
        }
        check("agent-tools.md", "tools", &text);
    }

    #[test]
    fn every_tool_is_described_and_has_an_object_schema() {
        let tools = all();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            [
                "crew_overview",
                "thread_list",
                "thread_read",
                "thread_start",
                "delegate_task",
                "thread_wait",
                "thread_send",
                "thread_stop",
                "schedule_create",
                "schedule_list",
                "schedule_delete",
                "request_secret"
            ]
        );
        for tool in &tools {
            assert!(tool["description"].as_str().unwrap().len() > 20);
            assert_eq!(tool["inputSchema"]["type"], "object");
            let properties = tool["inputSchema"]["properties"].as_object().unwrap();
            for required in tool["inputSchema"]["required"].as_array().unwrap() {
                assert!(
                    properties.contains_key(required.as_str().unwrap()),
                    "{tool}"
                );
            }
        }
    }
}

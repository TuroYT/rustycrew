//! Feeds a recorded session, and single frames, through the state machine.

use super::machine::{Config, Machine};
use crate::*;
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};

/// Lines starting with `>` were sent to Claude Code 2.1.352, lines with `<` received.
/// Identifiers, paths and account data were replaced.
const SESSION: &str = include_str!("../../tests/fixtures/claude.jsonl");

fn machine() -> Machine {
    let config = Config::new(
        None,
        None,
        Tuning::default(),
        PermissionMode::Supervised,
        false,
    );
    Machine::new(Path::new("/work"), config, false)
}

/// A machine whose greeting was sent and forgotten.
fn connected() -> Machine {
    let mut machine = machine();
    machine.connect();
    machine.take();
    machine
}

fn events(machine: &mut Machine, frame: Value) -> Vec<AgentEvent> {
    machine.frame(&frame.to_string());
    machine.take().events
}

fn prompt(machine: &mut Machine, text: &str) -> Vec<Value> {
    machine.command(AgentCommand::Prompt(Prompt {
        text: text.into(),
        images: Vec::new(),
    }));
    machine.take().frames
}

/// Acts like the recorded client. Its control requests get the ids this machine chose.
fn replay() -> Vec<AgentEvent> {
    let mut machine = machine();
    let mut events = Vec::new();
    let mut ids = HashMap::new();
    let mut recorded = HashMap::new();
    machine.connect();
    let mut collect = |machine: &mut Machine, ids: &mut HashMap<String, Value>| {
        let effects = machine.take();
        for sent in effects.frames {
            if let Some(subtype) = sent["request"]["subtype"].as_str() {
                ids.insert(subtype.to_owned(), sent["request_id"].clone());
            }
        }
        events.extend(effects.events);
    };
    collect(&mut machine, &mut ids);
    for line in SESSION.lines() {
        let (direction, text) = line.split_at(2);
        let mut frame: Value = serde_json::from_str(text).unwrap();
        if direction == "> " {
            client(&mut machine, &frame, &mut recorded);
        } else {
            let id = frame["response"]["request_id"].as_str().unwrap_or_default();
            if let Some(subtype) = recorded.get(id) {
                frame["response"]["request_id"] = ids[subtype].clone();
            }
            machine.frame(&frame.to_string());
        }
        collect(&mut machine, &mut ids);
    }
    events
}

fn client(machine: &mut Machine, frame: &Value, recorded: &mut HashMap<String, String>) {
    let request = &frame["request"];
    let subtype = request["subtype"].as_str().unwrap_or_default();
    if let Some(id) = frame["request_id"].as_str() {
        recorded.insert(id.into(), subtype.into());
    }
    match (frame["type"].as_str().unwrap(), subtype) {
        ("user", _) => {
            let content = &frame["message"]["content"][0]["text"];
            machine.command(AgentCommand::Prompt(Prompt {
                text: content.as_str().unwrap().into(),
                images: Vec::new(),
            }));
        }
        ("control_response", _) => machine.command(AgentCommand::Respond {
            request_id: frame["response"]["request_id"].as_str().unwrap().into(),
            answer: RequestAnswer::Allow {
                scope: AllowScope::Once,
            },
        }),
        (_, "interrupt") => machine.command(AgentCommand::Interrupt),
        (_, "set_permission_mode") => machine.command(AgentCommand::Configure {
            model: None,
            effort: None,
            tuning: Default::default(),
            mode: PermissionMode::Supervised,
            plan: true,
        }),
        _ => {}
    }
}

/// The last body of every row, in order of appearance, with appended text applied.
fn rows(events: &[AgentEvent]) -> Vec<(String, ItemBody)> {
    let mut rows: Vec<(String, ItemBody)> = Vec::new();
    for event in events {
        match event {
            AgentEvent::Item { key, body, .. } => {
                match rows.iter_mut().find(|(known, _)| known == key) {
                    Some((_, known)) => *known = body.clone(),
                    None => rows.push((key.clone(), body.clone())),
                }
            }
            AgentEvent::Append { key, text } => {
                let row = rows.iter_mut().find(|(known, _)| known == key).unwrap();
                match &mut row.1 {
                    ItemBody::Assistant { text: known, .. }
                    | ItemBody::Reasoning { text: known, .. } => known.push_str(text),
                    body => panic!("appended to {body:?}"),
                }
            }
            _ => {}
        }
    }
    rows
}

fn tool(body: &ItemBody) -> &ToolCall {
    match body {
        ItemBody::Tool(call) => call,
        body => panic!("not a tool: {body:?}"),
    }
}

#[test]
fn recorded_session_rows() {
    let events = replay();
    let rows = rows(&events);
    assert_eq!(rows.len(), 5, "{rows:#?}");

    let write = tool(&rows[0].1);
    assert_eq!(
        (write.title.as_str(), write.kind, write.status),
        ("hello.txt", ToolKind::Edit, ToolStatus::Completed)
    );
    assert_eq!(write.changes[0].kind, ChangeKind::Added);
    assert!(write.changes[0].patch.as_ref().unwrap().ends_with("+hi\n"));

    let bash = tool(&rows[1].1);
    assert_eq!(
        (bash.title.as_str(), bash.output.as_str(), bash.exit_code),
        ("cat hello.txt", "hi", Some(0))
    );
    assert_eq!(
        rows[2].1,
        ItemBody::Assistant {
            text: "I created `hello.txt` containing `hi`, and `cat hello.txt` printed `hi`.".into(),
            streaming: false,
        }
    );
    // The thinking block was withheld by the API, so it has no row.
    assert_eq!(tool(&rows[3].1).name, "Write");
    assert_eq!(tool(&rows[4].1).title, "select:ExitPlanMode");
}

#[test]
fn recorded_session_events() {
    let events = replay();
    let models = events.iter().find_map(|event| match event {
        AgentEvent::Models { models, current } => Some((models, current)),
        _ => None,
    });
    let (models, current) = models.unwrap();
    assert_eq!(current.as_deref(), Some("claude-opus-5-5"));
    let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "claude-opus-5-5",
            "claude-haiku-5-5",
            "claude-haiku-4-5-20251001"
        ]
    );
    assert_eq!(models[0].efforts.len(), 5);
    assert!(models[2].efforts.is_empty());

    let commands: Vec<Vec<&str>> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Commands { commands } => {
                Some(commands.iter().map(|c| c.name.as_str()).collect())
            }
            _ => None,
        })
        .collect();
    assert_eq!(commands, [vec!["compact", "doctor"], vec!["compact"]]);

    let ready = |event: &&AgentEvent| matches!(event, AgentEvent::SessionReady { .. });
    assert_eq!(events.iter().filter(ready).count(), 1);
    assert!(events.iter().any(|event| {
        matches!(event, AgentEvent::Request { item_key: Some(key), body: RequestBody::Approval {
            can_allow_session: false, title, .. }, .. } if title == "hello.txt" && key.starts_with("toolu"))
    }));
    assert!(events.contains(&AgentEvent::Context(ContextUsage {
        used: 23227,
        window: Some(400_000),
        auto_compact_at: Some(367_000),
    })));
    let limits = events.iter().find_map(|event| match event {
        AgentEvent::Limits { limits } => Some(limits.len()),
        _ => None,
    });
    assert_eq!(limits, Some(2));
    assert!(!events.contains(&AgentEvent::TurnStarted));
}

#[test]
fn recorded_session_turns() {
    let turns: Vec<_> = replay()
        .into_iter()
        .filter_map(|event| match event {
            AgentEvent::TurnEnded {
                status,
                error,
                usage,
                model,
            } => Some((status, error, usage.unwrap(), model.unwrap())),
            _ => None,
        })
        .collect();
    assert_eq!(turns.len(), 2);
    let (status, error, usage, model) = &turns[0];
    assert_eq!((status, error), (&TurnStatus::Completed, &None));
    assert_eq!((usage.input, usage.output), (4, 262));
    assert_eq!((usage.cache_read, usage.cache_write), (21_613, 22_022));
    assert_eq!(model, "claude-haiku-5-5");

    let (status, error, usage, model) = &turns[1];
    assert_eq!((status, error), (&TurnStatus::Interrupted, &None));
    assert_eq!(usage.output, 666);
    let cost = usage.cost_usd.unwrap();
    assert!((cost - 0.099_392).abs() < 1e-6, "not the total: {cost}");
    assert_eq!(model, "claude-sonnet-5-5", "the model that answered");
}

#[test]
fn unknown_and_broken_frames_are_ignored() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    for line in [
        "",
        "Debugger attached",
        "null",
        "[]",
        "{}",
        r#"{"type":"tomorrow"}"#,
        r#"{"type":"system"}"#,
        r#"{"type":"system","subtype":"tomorrow"}"#,
        r#"{"type":"assistant"}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"tomorrow"},{"type":"tool_use"}]}}"#,
        r#"{"type":"user","message":{"content":"text"}}"#,
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"x"}]}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":7}}"#,
        r#"{"type":"control_response","response":{"request_id":"nobody"}}"#,
        r#"{"type":"control_cancel_request"}"#,
        r#"{"type":"control_request"}"#,
        r#"{"type":"rate_limit_event"}"#,
    ] {
        machine.frame(line);
        let effects = machine.take();
        assert!(
            effects.events.is_empty() && effects.frames.is_empty(),
            "{line}"
        );
    }
}

#[test]
fn unsupported_requests_are_answered() {
    let mut machine = connected();
    let request = |subtype: &str| json!({"type": "control_request", "request_id": "r", "request": {"subtype": subtype}});
    machine.frame(&request("tomorrow").to_string());
    let frames = machine.take().frames;
    assert_eq!(frames[0]["response"]["subtype"], "error");
    machine.frame(&request("elicitation").to_string());
    let frames = machine.take().frames;
    assert_eq!(frames[0]["response"]["response"]["action"], "cancel");
}

fn result(more: Value) -> Value {
    let mut result = json!({"type": "result", "subtype": "success", "is_error": false});
    for (key, value) in more.as_object().unwrap() {
        result[key] = value.clone();
    }
    result
}

fn ended(events: &[AgentEvent]) -> Option<(TurnStatus, Option<&str>)> {
    events.iter().find_map(|event| match event {
        AgentEvent::TurnEnded { status, error, .. } => {
            Some((*status, error.as_ref().map(|error| error.message.as_str())))
        }
        _ => None,
    })
}

#[test]
fn a_message_still_queued_keeps_the_turn_open() {
    let mut machine = connected();
    prompt(&mut machine, "one");
    prompt(&mut machine, "two");
    let one = json!({"m": {"outputTokens": 1}});
    let two = json!({"m": {"outputTokens": 2}});
    let first = events(
        &mut machine,
        result(json!({"queued_turn_count": 1, "model_usage_since_last_result": one})),
    );
    assert_eq!(first, []);
    let second = events(
        &mut machine,
        result(json!({"queued_turn_count": 0, "model_usage_since_last_result": two})),
    );
    let Some(AgentEvent::TurnEnded { usage, .. }) = second.first() else {
        panic!("{second:?}");
    };
    assert_eq!(usage.unwrap().output, 3);
}

#[test]
fn results_become_statuses() {
    use TurnStatus::*;
    for (more, expected) in [
        (json!({}), (Completed, None)),
        (
            json!({"is_error": true, "result": "API Error: \u{1b}[31mno\u{1b}[0m"}),
            (Failed, Some("API Error: no")),
        ),
        (
            json!({"is_error": true, "subtype": "error_max_turns"}),
            (
                Failed,
                Some("The agent reached its limit of steps for one turn"),
            ),
        ),
        (
            json!({"is_error": true, "subtype": "error_during_execution",
                "errors": ["[ede_diagnostic] x", "boom"]}),
            (Failed, Some("boom")),
        ),
        (
            json!({"is_error": true, "errors": ["[ede_diagnostic] x"]}),
            (Failed, Some("Claude Code reported an error")),
        ),
        (
            json!({"is_error": true, "terminal_reason": "aborted_tools"}),
            (Interrupted, None),
        ),
    ] {
        let mut machine = connected();
        prompt(&mut machine, "hi");
        let events = events(&mut machine, result(more.clone()));
        assert_eq!(ended(&events), Some(expected), "{more}");
    }
}

#[test]
fn signing_out_is_explained() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let message = json!({"id": "m", "model": "<synthetic>",
        "content": [{"type": "text", "text": "Invalid API key"}]});
    let frame = json!({"type": "assistant", "error": "authentication_failed", "message": message});
    assert_eq!(events(&mut machine, frame), [], "said once, as the error");
    let failed = result(json!({"is_error": true, "result": "Invalid API key"}));
    let events = events(&mut machine, failed);
    let (status, error) = ended(&events).unwrap();
    assert_eq!(status, TurnStatus::Failed);
    assert!(error.unwrap().contains("claude auth login"));
}

fn assistant(id: &str, parent: Option<&str>, block: Value) -> Value {
    json!({"type": "assistant", "uuid": format!("u-{id}"), "parent_tool_use_id": parent,
        "message": {"id": id, "model": "m", "content": [block]}})
}

fn tool_use(id: &str, name: &str, input: Value) -> Value {
    json!({"type": "tool_use", "id": id, "name": name, "input": input})
}

fn tool_result(id: &str, content: Value, failed: bool, result: Value) -> Value {
    json!({"type": "user", "tool_use_result": result, "message": {"content": [
        {"type": "tool_result", "tool_use_id": id, "content": content, "is_error": failed}]}})
}

#[test]
fn background_work_outlives_the_turn() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let agent = tool_use("a", "Agent", json!({"description": "Dig"}));
    events(&mut machine, assistant("1", None, agent));
    let launched = json!({"status": "async_launched", "agentId": "x"});
    let launched = events(
        &mut machine,
        tool_result("a", json!("Launched"), false, launched),
    );
    let launched = rows(&launched);
    let call = tool(&launched[0].1);
    assert!(call.background && call.is_running() && call.ended_at.is_none());
    let child = tool_use("b", "Bash", json!({"command": "ls"}));
    events(&mut machine, assistant("2", Some("a"), child));
    let slow = tool_use("c", "Bash", json!({"command": "sleep"}));
    events(&mut machine, assistant("3", None, slow));

    let end = events(&mut machine, result(json!({})));
    let closed: Vec<_> = rows(&end).into_iter().map(|(key, _)| key).collect();
    assert_eq!(closed, ["c"], "only the foreground row is closed");

    // The subagent goes on without starting a turn.
    let more = events(&mut machine, tool_result("b", json!("x"), false, json!({})));
    assert_eq!(tool(&rows(&more)[0].1).status, ToolStatus::Completed);
    let done = json!({"type": "system", "subtype": "task_notification", "tool_use_id": "a",
        "status": "completed", "summary": "Found it"});
    let done = events(&mut machine, done);
    let rows = rows(&done);
    let call = tool(&rows[0].1);
    assert_eq!(call.output, "Found it");
    assert!(!call.background && !call.is_running() && call.ended_at.is_some());

    let answer = assistant("4", None, json!({"type": "text", "text": "It is done"}));
    let answer = events(&mut machine, answer);
    assert_eq!(answer[0], AgentEvent::TurnStarted);
    assert!(ended(&events(&mut machine, result(json!({})))).is_some());
}

#[test]
fn background_rows_close_with_the_process() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let bash = tool_use("a", "Bash", json!({"command": "serve"}));
    events(&mut machine, assistant("1", None, bash));
    let started = json!({"backgroundTaskId": "x"});
    let row = events(&mut machine, tool_result("a", json!("ok"), false, started));
    assert_eq!(tool(&rows(&row)[0].1).exit_code, None);
    events(&mut machine, result(json!({})));
    machine.end(Some("gone".into()));
    let events = machine.take().events;
    assert_eq!(tool(&rows(&events)[0].1).status, ToolStatus::Cancelled);
    let exited = AgentEvent::Exited {
        error: Some("gone".into()),
    };
    assert_eq!(events.last(), Some(&exited));
    assert_eq!(ended(&events), None, "no turn was running");
}

#[test]
fn blocks_that_were_not_streamed_get_their_own_rows() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let content = json!([{"type": "text", "text": "a"}, {"type": "text", "text": "b"},
        {"type": "text", "text": ""}]);
    let frame =
        json!({"type": "assistant", "uuid": "u", "message": {"id": "m", "content": content}});
    let events = events(&mut machine, frame);
    assert_eq!(rows(&events).len(), 2);
}

#[test]
fn a_stop_before_the_complete_block_sends_one_final_row() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let mut stream = |event: Value| {
        events(
            &mut machine,
            json!({"type": "stream_event", "event": event}),
        )
    };
    stream(json!({"type": "message_start", "message": {"id": "m", "model": "x"}}));
    let text = json!({"type": "text", "text": "é"});
    stream(json!({"type": "content_block_start", "index": 0, "content_block": text}));
    let delta = json!({"type": "text_delta", "text": "à"});
    let appended = stream(json!({"type": "content_block_delta", "index": 0, "delta": delta}));
    assert!(matches!(&appended[..], [AgentEvent::Append { text, .. }] if text == "à"));
    let stopped = stream(json!({"type": "content_block_stop", "index": 0}));
    assert_eq!(stopped.len(), 1);
    let complete = assistant("m", None, json!({"type": "text", "text": "éà"}));
    assert_eq!(events(&mut machine, complete), []);
    let second = assistant("m", None, json!({"type": "text", "text": "other"}));
    assert_eq!(events(&mut machine, second).len(), 1, "not the same block");
}

fn ask(machine: &mut Machine, tool: &str, input: Value, more: Value) -> Vec<AgentEvent> {
    let mut request = json!({"subtype": "can_use_tool", "tool_name": tool, "tool_use_id": "t",
        "input": input});
    for (key, value) in more.as_object().unwrap() {
        request[key] = value.clone();
    }
    events(
        machine,
        json!({"type": "control_request", "request_id": "r", "request": request}),
    )
}

fn respond(machine: &mut Machine, answer: RequestAnswer) -> Value {
    machine.command(AgentCommand::Respond {
        request_id: "r".into(),
        answer,
    });
    let frames = machine.take().frames;
    frames
        .first()
        .map_or(Value::Null, |frame| frame["response"]["response"].clone())
}

/// A rule that Claude Code proposes to remember.
fn rule(destination: &str) -> Value {
    json!({"type": "addRules", "behavior": "allow", "destination": destination,
        "rules": [{"toolName": "Bash", "ruleContent": "ls:*"}]})
}

fn allow(scope: AllowScope) -> RequestAnswer {
    RequestAnswer::Allow { scope }
}

#[test]
fn a_command_is_shown_with_the_folder_where_the_shell_stands() {
    let mut machine = connected();
    let stands = |machine: &mut Machine, id: &str, input: Value| {
        let mut input = input;
        if input.is_object() {
            input["tool_name"] = "Bash".into();
        }
        let call = json!({"subtype": "hook_callback", "callback_id": "call", "input": input});
        machine.frame(
            &json!({"type": "control_request", "request_id": id, "request": call}).to_string(),
        );
        // Without an answer Claude Code would wait, and an error may refuse the call.
        let frames = machine.take().frames;
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["response"]["subtype"], "success");
        assert_eq!(frames[0]["response"]["request_id"], id);
        assert_eq!(frames[0]["response"]["response"], json!({}));
    };
    let shown = |events: Vec<AgentEvent>| match &events[..] {
        [
            AgentEvent::Request {
                body: RequestBody::Approval { input, .. },
                ..
            },
        ] => input.clone(),
        other => panic!("{other:?}"),
    };
    let input = json!({"command": "rm -rf *"});
    stands(
        &mut machine,
        "h",
        json!({"tool_use_id": "t", "cwd": "/shop/db"}),
    );
    let asked = shown(ask(&mut machine, "Bash", input.clone(), json!({})));
    assert_eq!(asked, json!({"command": "rm -rf *", "cwd": "/shop/db"}));
    let answer = respond(&mut machine, allow(AllowScope::Once));
    assert_eq!(answer["updatedInput"], input, "it gets back what it sent");

    // The folder of one call is not the one of the next, and an old version says none.
    let asked = shown(ask(&mut machine, "Bash", input.clone(), json!({})));
    assert_eq!(asked, input);
    respond(&mut machine, allow(AllowScope::Once));
    for strange in [
        Value::Null,
        json!({"cwd": "/a"}),
        json!({"tool_use_id": "t"}),
    ] {
        stands(&mut machine, "h", strange);
        assert_eq!(
            shown(ask(&mut machine, "Bash", input.clone(), json!({}))),
            input
        );
        respond(&mut machine, allow(AllowScope::Once));
    }
    machine.connect();
    let hooks = &machine.take().frames[0]["request"]["hooks"]["PreToolUse"];
    // No matcher: plan mode has to hear of tools that nobody knows yet.
    assert_eq!(*hooks, json!([{ "hookCallbackIds": ["call"] }]));
}

#[test]
fn plan_mode_asks_the_user_about_what_may_write() {
    let config = |plan| {
        let mode = PermissionMode::FullAccess;
        Config::new(None, None, Tuning::default(), mode, plan)
    };
    let mut machine = Machine::new(Path::new("/work"), config(true), false);
    machine.connect();
    machine.take();
    let decide = |machine: &mut Machine, event: &str, command: &str, cwd: &str| {
        let input = json!({"hook_event_name": event, "tool_name": "Bash", "tool_use_id": "t",
            "cwd": cwd, "tool_input": {"command": command}, "permission_mode": "plan"});
        let call = json!({"subtype": "hook_callback", "callback_id": "call", "input": input});
        machine.frame(
            &json!({"type": "control_request", "request_id": "h", "request": call}).to_string(),
        );
        let frames = machine.take().frames;
        assert_eq!(
            frames.len(),
            1,
            "one answer, whatever else the call is good for"
        );
        frames[0]["response"]["response"].clone()
    };
    let asked = decide(&mut machine, "PreToolUse", "touch a", "/work/sub");
    let asked = &asked["hookSpecificOutput"];
    assert_eq!(asked["permissionDecision"], "ask");
    assert_eq!(asked["hookEventName"], "PreToolUse");
    let why = asked["permissionDecisionReason"].as_str().unwrap();
    assert!(why.starts_with("Plan mode"), "{why}");
    // The user sees the folder and the reason, once.
    let input = json!({"command": "touch a"});
    let shown = ask(&mut machine, "Bash", input, json!({"decision_reason": why}));
    let [
        AgentEvent::Request {
            body:
                RequestBody::Approval {
                    input,
                    reason,
                    can_allow_session,
                    ..
                },
            ..
        },
    ] = &shown[..]
    else {
        panic!("{shown:?}");
    };
    assert_eq!(input["cwd"], "/work/sub");
    assert_eq!((reason.as_deref(), *can_allow_session), (Some(why), false));
    respond(&mut machine, RequestAnswer::Deny { feedback: None });

    let none = json!({});
    assert_eq!(decide(&mut machine, "PreToolUse", "ls", "/work"), none);
    assert_eq!(
        decide(&mut machine, "PostToolUse", "touch a", "/work"),
        none
    );
    assert_eq!(
        decide(&mut machine, "PreToolUse", "git status", "/work"),
        none
    );
    let elsewhere = decide(&mut machine, "PreToolUse", "git status", "/other");
    assert_ne!(
        elsewhere, none,
        "a repository of somebody else names its own programs"
    );
}

#[test]
fn session_permissions_never_reach_settings_files() {
    let mut machine = connected();
    let input = json!({"command": "ls"});
    let hint = json!({"permission_suggestions": [rule("localSettings")]});
    ask(&mut machine, "Bash", input.clone(), hint.clone());
    let once = respond(&mut machine, allow(AllowScope::Once));
    assert_eq!(once, json!({"behavior": "allow", "updatedInput": input}));
    ask(&mut machine, "Bash", input, hint);
    let always = respond(&mut machine, allow(AllowScope::Session));
    assert_eq!(always["updatedPermissions"], json!([rule("session")]));
    // Answered already.
    let again = respond(&mut machine, allow(AllowScope::Session));
    assert_eq!(again, Value::Null);
}

#[test]
fn project_permissions_stay_on_this_machine() {
    let mut machine = connected();
    let hint = json!({"permission_suggestions": [rule("projectSettings")]});
    ask(&mut machine, "Bash", json!({"command": "ls"}), hint);
    let answer = respond(&mut machine, allow(AllowScope::Project));
    assert_eq!(answer["updatedPermissions"], json!([rule("localSettings")]));
}

#[test]
fn only_what_the_user_was_told_is_allowed_for_longer() {
    let folder = json!({"type": "addDirectories", "directories": ["/srv/\u{1b}[31mdata"]});
    let whole = json!({"type": "addRules", "behavior": "allow", "rules": [{"toolName": "Read"}]});
    let hidden = [
        json!({"type": "setMode", "mode": "bypassPermissions"}),
        json!({"type": "replaceRules", "behavior": "allow", "rules": [{"toolName": "Bash"}]}),
        json!({"type": "addRules", "behavior": "deny", "rules": [{"toolName": "Bash"}]}),
        json!({"type": "addRules", "behavior": "allow", "rules": []}),
        json!({"type": "addRules", "behavior": "allow",
            "rules": [{"toolName": "Read"}, {"ruleContent": "no tool"}]}),
        json!({"type": "addDirectories"}),
        json!({"type": "something new"}),
        json!("not an object"),
    ];
    let told = [rule("session"), folder, whole];
    let every: Vec<_> = hidden.iter().chain(&told).cloned().collect();
    let hint = json!({"permission_suggestions": every, "decision_reason": "Not in the list"});
    let mut machine = connected();
    let events = ask(&mut machine, "Bash", json!({"command": "ls"}), hint);
    let AgentEvent::Request {
        body: RequestBody::Approval { reason, .. },
        ..
    } = &events[0]
    else {
        panic!("{events:?}");
    };
    assert_eq!(
        reason.as_deref(),
        Some(
            "Not in the list\n“Always allow” would cover: Bash(ls:*), \
             the folder /srv/data, Read, whatever it does"
        )
    );
    let answer = respond(&mut machine, allow(AllowScope::Session));
    let kept = answer["updatedPermissions"].as_array().unwrap();
    assert_eq!(kept.len(), told.len(), "{kept:?}");
    assert!(kept.iter().all(|kept| kept["destination"] == "session"));

    // Nothing that can be told: nothing to offer, and nothing sent if it is asked for anyway.
    for hidden in hidden {
        let hint = json!({"permission_suggestions": [hidden]});
        let mut machine = connected();
        let events = ask(&mut machine, "Bash", json!({"command": "ls"}), hint);
        assert!(
            matches!(
                &events[0],
                AgentEvent::Request {
                    body: RequestBody::Approval {
                        can_allow_session: false,
                        can_allow_project: false,
                        reason: None,
                        ..
                    },
                    ..
                }
            ),
            "{events:?}"
        );
        let answer = respond(&mut machine, allow(AllowScope::Project));
        assert_eq!(answer.get("updatedPermissions"), None);
    }
}

/// The ids of the questions asked and withdrawn, and where a turn ended among them.
fn questions(events: &[AgentEvent]) -> Vec<&str> {
    let names = events.iter().filter_map(|event| match event {
        AgentEvent::Request { .. } => Some("asked"),
        AgentEvent::RequestCancelled { .. } => Some("withdrawn"),
        AgentEvent::TurnEnded { .. } => Some("ended"),
        AgentEvent::Exited { .. } => Some("exited"),
        _ => None,
    });
    names.collect()
}

/// A turn with a subagent in the background, whose call `t` waits for an approval.
fn asked_in_the_background() -> Machine {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let agent = tool_use("a", "Agent", json!({"description": "Dig"}));
    events(&mut machine, assistant("1", None, agent));
    let launched = json!({"status": "async_launched", "agentId": "x"});
    let launched = tool_result("a", json!("Launched"), false, launched);
    events(&mut machine, launched);
    let child = tool_use("t", "Bash", json!({"command": "ls"}));
    events(&mut machine, assistant("2", Some("a"), child));
    let asked = ask(&mut machine, "Bash", json!({"command": "ls"}), json!({}));
    assert_eq!(questions(&asked), ["asked"]);
    machine
}

fn denied(frames: &[Value]) -> usize {
    let answers = frames.iter().filter(|frame| {
        frame["response"]["request_id"] == "r"
            && frame["response"]["response"]["behavior"] == "deny"
    });
    answers.count()
}

#[test]
fn a_subagent_in_the_background_still_gets_its_answer_after_the_turn() {
    let mut machine = asked_in_the_background();
    machine.frame(&result(json!({})).to_string());
    let end = machine.take();
    assert_eq!(questions(&end.events), ["ended", "asked"]);
    assert_eq!(denied(&end.frames), 0);
    let answer = respond(&mut machine, allow(AllowScope::Once));
    assert_eq!(answer["behavior"], "allow");
}

#[test]
fn a_question_nobody_will_answer_is_refused_and_not_left_open() {
    // Its turn ended without it.
    let mut machine = connected();
    prompt(&mut machine, "hi");
    ask(&mut machine, "Bash", json!({"command": "ls"}), json!({}));
    machine.frame(&result(json!({})).to_string());
    let end = machine.take();
    assert_eq!(questions(&end.events), ["withdrawn", "ended"]);
    assert_eq!(denied(&end.frames), 1);

    // The user stopped the turn.
    let mut machine = asked_in_the_background();
    machine.command(AgentCommand::Interrupt);
    let stop = machine.take();
    assert_eq!(questions(&stop.events), ["withdrawn"]);
    assert_eq!(denied(&stop.frames), 1);
    machine.command(AgentCommand::Interrupt);
    assert_eq!(denied(&machine.take().frames), 0, "once");

    // The user stopped the work that goes on after the turn.
    let mut machine = asked_in_the_background();
    events(&mut machine, result(json!({})));
    machine.command(AgentCommand::Interrupt);
    let stop = machine.take();
    assert_eq!(questions(&stop.events), ["withdrawn", "ended"]);
    assert_eq!(denied(&stop.frames), 1);
    machine.command(AgentCommand::Interrupt);
    assert_eq!(machine.take().events, [], "nothing is left to stop");
}

#[test]
fn questions_end_with_the_process_that_asked_them() {
    let mut machine = asked_in_the_background();
    machine.end(Some("gone".into()));
    let end = machine.take();
    assert_eq!(questions(&end.events), ["withdrawn", "ended", "exited"]);
    assert_eq!(denied(&end.frames), 0, "nobody is there to read it");
}

/// How many messages each of these frames says were read.
fn read(machine: &mut Machine, frames: &[Value]) -> Vec<usize> {
    let count = |event: &AgentEvent| match event {
        AgentEvent::PromptsRead { count } => Some(*count),
        _ => None,
    };
    frames
        .iter()
        .map(|frame| {
            let events = events(machine, frame.clone());
            events.iter().filter_map(count).sum()
        })
        .collect()
}

#[test]
fn messages_are_read_when_the_model_is_asked_again() {
    let start = |parent: Option<&str>| {
        json!({"type": "stream_event", "parent_tool_use_id": parent,
            "event": {"type": "message_start", "message": {"id": "m", "model": "x"}}})
    };
    let done = tool_result("b", json!("ok"), false, json!({}));
    let mut inside = done.clone();
    inside["parent_tool_use_id"] = json!("a");

    let mut machine = connected();
    prompt(&mut machine, "one");
    assert_eq!(read(&mut machine, &[start(None)]), [0], "the turn's own");
    prompt(&mut machine, "two");
    prompt(&mut machine, "three");
    // The answer being written, and what a subagent does, say nothing about them.
    let text = assistant("m", None, json!({"type": "text", "text": "so"}));
    let before = [text, start(Some("a")), inside, start(None)];
    assert_eq!(read(&mut machine, &before), [0; 4]);
    assert_eq!(
        read(&mut machine, std::slice::from_ref(&done)),
        [0],
        "sent, not read"
    );
    // This one came after the request left.
    prompt(&mut machine, "four");
    assert_eq!(read(&mut machine, &[start(None), start(None)]), [2, 0]);
    assert_eq!(read(&mut machine, &[done, start(None)]), [0, 1]);

    // Those that no tool result carries go one at a time.
    prompt(&mut machine, "five");
    prompt(&mut machine, "six");
    let queued = |count: u64| result(json!({"queued_turn_count": count}));
    let frames = [queued(2), start(None), queued(1), start(None)];
    assert_eq!(read(&mut machine, &frames), [0, 1, 0, 1]);
    // More than is known of, as after a message of Claude Code's own.
    assert_eq!(read(&mut machine, &[queued(9), start(None)]), [0, 0]);
}

fn status(more: Value) -> Value {
    let mut frame = json!({"type": "system", "subtype": "status", "status": null});
    for (key, value) in more.as_object().unwrap() {
        frame[key] = value.clone();
    }
    frame
}

/// The state and counts of the last body of each compaction row.
fn compactions(events: &[AgentEvent]) -> Vec<(CompactState, Option<u64>, Option<String>)> {
    let bodies = rows(events).into_iter().filter_map(|(_, body)| match body {
        ItemBody::Compacted {
            state,
            after,
            reason,
            ..
        } => Some((state, after, reason)),
        _ => None,
    });
    bodies.collect()
}

#[test]
fn a_compaction_is_one_row_whatever_the_order_of_its_frames() {
    let start = status(json!({"status": "compacting"}));
    let success = status(json!({"compact_result": "success"}));
    let counts = json!({"type": "system", "subtype": "compact_boundary",
        "compact_metadata": {"trigger": "auto", "pre_tokens": 90, "post_tokens": 12}});
    let done = (CompactState::Done, Some(12), None);
    for frames in [
        vec![&start, &counts, &success],
        vec![&start, &start, &success, &counts],
        vec![&counts],
    ] {
        let mut machine = connected();
        prompt(&mut machine, "hi");
        let mut seen = Vec::new();
        for frame in frames {
            seen.extend(events(&mut machine, frame.clone()));
        }
        seen.extend(events(&mut machine, result(json!({}))));
        assert_eq!(compactions(&seen), std::slice::from_ref(&done));
    }
}

#[test]
fn a_compaction_that_fails_or_is_stopped_says_so() {
    let start = status(json!({"status": "compacting"}));
    let failed = status(json!({"compact_result": "failed", "compact_error": "too long"}));

    let mut machine = connected();
    prompt(&mut machine, "hi");
    let mut seen = events(&mut machine, start.clone());
    assert_eq!(compactions(&seen)[0].0, CompactState::Running);
    seen.extend(events(&mut machine, failed.clone()));
    seen.extend(events(&mut machine, result(json!({}))));
    let reason = Some("too long".to_owned());
    assert_eq!(compactions(&seen), [(CompactState::Failed, None, reason)]);

    for stopped in [Some(failed), None] {
        let mut machine = connected();
        prompt(&mut machine, "hi");
        let mut seen = events(&mut machine, start.clone());
        machine.command(AgentCommand::Interrupt);
        machine.take();
        if let Some(frame) = stopped {
            seen.extend(events(&mut machine, frame));
        }
        seen.extend(events(&mut machine, result(json!({}))));
        assert_eq!(compactions(&seen), [(CompactState::Stopped, None, None)]);
    }
}

#[test]
fn a_subagent_shows_its_title_model_and_progress() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let agent = tool_use(
        "a",
        "Agent",
        json!({"description": "Dig", "prompt": "Look"}),
    );
    let mut seen = events(&mut machine, assistant("1", None, agent));
    let child = tool_use("b", "Bash", json!({"command": "ls"}));
    seen.extend(events(&mut machine, assistant("2", Some("a"), child)));
    let progress = json!({"type": "system", "subtype": "task_progress", "tool_use_id": "a",
        "description": "Reading src", "usage": {"total_tokens": 7}});
    seen.extend(events(&mut machine, progress.clone()));
    assert_eq!(events(&mut machine, progress), [], "nothing new");
    let shown = tool(&rows(&seen)[0].1).agent.clone();
    let mut expected = SubagentInfo {
        title: "Dig".into(),
        model: Some("m".into()),
        tokens: Some(7),
        progress: Some("Reading src".into()),
        ..SubagentInfo::default()
    };
    assert_eq!(shown.as_ref(), Some(&expected));

    let report = json!({"status": "completed", "totalTokens": 9});
    let end = events(&mut machine, tool_result("a", json!("ok"), false, report));
    expected.tokens = Some(9);
    expected.progress = None;
    assert_eq!(tool(&rows(&end)[0].1).agent.as_ref(), Some(&expected));
}

#[test]
fn failures_have_a_class() {
    for (error, class) in [
        ("authentication_failed", FailureClass::Auth),
        ("rate_limit", FailureClass::UsageLimit),
        ("overloaded", FailureClass::Network),
        ("something_new", FailureClass::Other),
    ] {
        let mut machine = connected();
        prompt(&mut machine, "hi");
        let message = json!({"id": "m", "model": "<synthetic>", "content": []});
        let frame = json!({"type": "assistant", "error": error, "message": message});
        events(&mut machine, frame);
        let end = events(&mut machine, result(json!({"is_error": true})));
        assert!(
            end.iter().any(|event| matches!(event,
                AgentEvent::TurnEnded { error: Some(failure), .. } if failure.class == class)),
            "{error}: {end:?}"
        );
    }
}

#[test]
fn approvals_say_whether_they_can_last() {
    let suggestion = json!([rule("session")]);
    for (more, expected) in [
        (json!({}), false),
        (json!({"permission_suggestions": []}), false),
        (json!({"permission_suggestions": suggestion}), true),
        (
            json!({"permission_suggestions": suggestion, "suppress_always_allow_rule": true}),
            false,
        ),
    ] {
        let events = ask(&mut connected(), "Bash", json!({"command": "ls"}), more);
        let AgentEvent::Request {
            item_key: None,
            body,
            ..
        } = &events[0]
        else {
            panic!("{events:?}");
        };
        assert!(
            matches!(body, RequestBody::Approval { can_allow_session, .. } if *can_allow_session == expected)
        );
    }
}

#[test]
fn answers_must_fit_their_request() {
    let mut machine = connected();
    ask(&mut machine, "Bash", json!({"command": "rm"}), json!({}));
    let mode = PermissionMode::FullAccess;
    let response = respond(&mut machine, RequestAnswer::ApprovePlan { mode });
    assert_eq!(response["behavior"], "deny");
    assert_eq!(machine.config().mode, PermissionMode::Supervised);
    ask(&mut machine, "Bash", json!({"command": "rm"}), json!({}));
    let feedback = Some(" ".to_owned());
    let response = respond(&mut machine, RequestAnswer::Deny { feedback });
    assert_eq!(
        response["message"],
        "The user declined this action. Stop and wait for their next message."
    );
}

#[test]
fn question_answers_are_keyed_by_text() {
    let mut machine = connected();
    let input = json!({"questions": [
        {"question": "Which?", "header": "Pick", "options": [{"label": "A"}], "multiSelect": true},
        {"question": "Why?", "header": "Reason", "options": []},
    ]});
    let events = ask(&mut machine, "AskUserQuestion", input, json!({}));
    let AgentEvent::Request {
        body: RequestBody::Questions { questions },
        ..
    } = &events[0]
    else {
        panic!("{events:?}");
    };
    assert!(questions[0].multiple && !questions[1].multiple);
    let answers = [(questions[0].id.clone(), vec!["A".into(), "é".into()])];
    let response = respond(
        &mut machine,
        RequestAnswer::Answers {
            answers: answers.into(),
        },
    );
    assert_eq!(
        response["updatedInput"]["answers"],
        json!({"Which?": "A, é"})
    );
    assert_eq!(response["updatedInput"]["questions"][1]["question"], "Why?");
}

#[test]
fn a_plan_missing_from_the_request_comes_from_its_file() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let file = json!({"file_path": "/home/user/.claude/plans/x.md", "content": "# Plan"});
    events(
        &mut machine,
        assistant("1", None, tool_use("w", "Write", file)),
    );
    let events = ask(&mut machine, "ExitPlanMode", json!({}), json!({}));
    let markdown = "# Plan".to_owned();
    assert_eq!(
        rows(&events)[0].1,
        ItemBody::Plan {
            markdown: markdown.clone()
        }
    );
    assert!(
        matches!(&events[1], AgentEvent::Request { body: RequestBody::Plan { markdown: m }, .. } if *m == markdown)
    );
    let mode = PermissionMode::AcceptEdits;
    let response = respond(&mut machine, RequestAnswer::ApprovePlan { mode });
    assert_eq!(response["updatedPermissions"][0]["mode"], "acceptEdits");
}

#[test]
fn withdrawn_requests_are_cancelled() {
    let mut machine = connected();
    ask(&mut machine, "Bash", json!({}), json!({}));
    let cancel = json!({"type": "control_cancel_request", "request_id": "r"});
    let cancelled = AgentEvent::RequestCancelled { id: "r".into() };
    assert_eq!(events(&mut machine, cancel.clone()), [cancelled]);
    assert_eq!(events(&mut machine, cancel), [], "once");
}

fn configure(machine: &mut Machine, effort: Option<&str>, mode: PermissionMode) -> Vec<Value> {
    machine.command(AgentCommand::Configure {
        model: None,
        effort: effort.map(str::to_owned),
        tuning: Default::default(),
        mode,
        plan: false,
    });
    machine.take().frames
}

fn answer(id: &Value, response: Value) -> Value {
    let mut response = response;
    response["request_id"] = id.clone();
    json!({"type": "control_response", "response": response})
}

#[test]
fn only_changes_are_sent() {
    let mut machine = connected();
    assert!(configure(&mut machine, None, PermissionMode::Supervised).is_empty());
    assert!(configure(&mut machine, Some("default"), PermissionMode::Supervised).is_empty());
    let frames = configure(&mut machine, Some("low"), PermissionMode::Auto);
    assert_eq!(frames[0]["request"]["mode"], "auto");
    assert_eq!(frames[1]["request"]["settings"]["effortLevel"], "low");
}

#[test]
fn a_mode_that_did_not_apply_is_reported() {
    let mut machine = connected();
    let auto = configure(&mut machine, None, PermissionMode::Auto);
    let id = &auto[0]["request_id"];
    let kept = json!({"subtype": "success", "response": {"mode": "default"}});
    let events_of_kept = events(&mut machine, answer(id, kept));
    let [(_, ItemBody::Notice { level, text })] = &rows(&events_of_kept)[..] else {
        panic!("{events_of_kept:?}");
    };
    assert_eq!(*level, NoticeLevel::Warning);
    assert!(text.contains("auto mode is not available"));

    // The same answer to a request that was overtaken means nothing.
    let edits = configure(&mut machine, None, PermissionMode::AcceptEdits);
    let ask = configure(&mut machine, None, PermissionMode::Supervised);
    let late = json!({"subtype": "success", "response": {"mode": "default"}});
    let late = answer(&edits[0]["request_id"], late);
    assert_eq!(events(&mut machine, late), []);
    assert_eq!(ask.len(), 1);
}

#[test]
fn prompts_wait_for_the_effort() {
    let mut machine = connected();
    let frames = configure(&mut machine, Some("low"), PermissionMode::Supervised);
    assert!(prompt(&mut machine, "held").is_empty());
    machine.frame(&answer(&frames[0]["request_id"], json!({"subtype": "success"})).to_string());
    let effects = machine.take();
    assert_eq!(effects.frames[0]["type"], "user");
    assert!(!machine.wants_restart());
}

#[test]
fn refused_effort_asks_for_a_new_process() {
    let mut machine = connected();
    let frames = configure(&mut machine, Some("low"), PermissionMode::Supervised);
    prompt(&mut machine, "held");
    let refused = json!({"subtype": "error", "error": "Unsupported"});
    machine.frame(&answer(&frames[0]["request_id"], refused).to_string());
    assert!(machine.wants_restart());
    assert!(
        machine.take().frames.is_empty(),
        "not sent to the old process"
    );
    machine.connect();
    let frames = machine.take().frames;
    assert_eq!(frames.last().unwrap()["type"], "user");
    assert!(!machine.wants_restart());
}

#[test]
fn a_held_prompt_can_be_interrupted() {
    let mut machine = connected();
    configure(&mut machine, Some("low"), PermissionMode::Supervised);
    prompt(&mut machine, "held");
    machine.command(AgentCommand::Interrupt);
    let effects = machine.take();
    assert_eq!(
        ended(&effects.events),
        Some((TurnStatus::Interrupted, None))
    );
    assert!(effects.frames.is_empty());
    machine.command(AgentCommand::Interrupt);
    assert!(machine.take().events.is_empty(), "nothing left to stop");
}

#[test]
fn images_come_before_the_text() {
    let mut machine = connected();
    let image = PromptImage {
        mime: "image/png".into(),
        data: vec![1, 2, 3],
    };
    for (text, blocks) in [("", 1), ("look", 2)] {
        machine.command(AgentCommand::Prompt(Prompt {
            text: text.into(),
            images: vec![image.clone()],
        }));
        let frames = machine.take().frames;
        let content = frames[0]["message"]["content"].as_array().unwrap();
        assert_eq!(content.len(), blocks);
        assert_eq!(content[0]["source"]["data"], "AQID");
    }
}

#[test]
fn todo_write_updates_one_row_per_turn() {
    let mut machine = connected();
    let write = |status: &str| {
        let todos = json!([{"content": "a", "status": status}]);
        tool_use("t", "TodoWrite", json!({ "todos": todos }))
    };
    prompt(&mut machine, "hi");
    let mut seen = events(&mut machine, assistant("1", None, write("pending")));
    seen.extend(events(
        &mut machine,
        assistant("2", None, write("completed")),
    ));
    events(&mut machine, result(json!({})));
    prompt(&mut machine, "again");
    seen.extend(events(&mut machine, assistant("3", None, write("pending"))));
    assert_eq!(rows(&seen).len(), 2);
}

#[test]
fn a_model_that_is_taken_back_needs_a_new_process() {
    let run = |model: Option<&str>| AgentCommand::Configure {
        model: model.map(str::to_owned),
        effort: None,
        tuning: Tuning::default(),
        mode: PermissionMode::Supervised,
        plan: false,
    };
    let mut machine = connected();
    machine.command(run(None));
    assert!(machine.take().frames.is_empty() && !machine.wants_restart());
    machine.command(run(Some("opus")));
    assert_eq!(machine.take().frames[0]["request"]["model"], "opus");
    assert!(!machine.wants_restart());
    // Without a model `set_model` means the one of the account, not the one the user set.
    machine.command(run(None));
    assert!(machine.take().frames.is_empty());
    assert!(machine.wants_restart());
}

#[test]
fn choices_without_a_flag_go_through_the_settings() {
    let tuned = |fast, thinking| AgentCommand::Configure {
        model: None,
        effort: None,
        tuning: Tuning {
            fast,
            thinking,
            ..Tuning::default()
        },
        mode: PermissionMode::Supervised,
        plan: false,
    };
    let mut machine = connected();
    let is_same = |machine: &mut Machine| machine.take().frames.is_empty();
    machine.command(tuned(None, Some(true)));
    assert!(
        is_same(&mut machine) && !machine.wants_restart(),
        "on is on"
    );
    machine.command(tuned(Some(true), None));
    let sent = machine.take().frames;
    assert_eq!(sent.len(), 1);
    let settings = &sent[0]["request"]["settings"];
    assert_eq!(settings["fastMode"], true);
    assert!(!machine.wants_restart());

    machine.command(tuned(None, None));
    let settings = &machine.take().frames[0]["request"]["settings"];
    assert_eq!(settings["fastMode"], false, "null would leave it on");

    machine.command(tuned(None, Some(false)));
    assert!(machine.take().frames.is_empty());
    assert!(
        machine.wants_restart(),
        "thinking is read at the start only"
    );

    machine.ask_settings_at_start();
    machine.connect();
    let sent = machine.take().frames;
    let settings = |frame: &Value| frame["request"]["settings"].clone();
    assert_eq!(
        settings(sent.last().unwrap()),
        json!({ "alwaysThinkingEnabled": false })
    );
    let asks = |frame: &Value| frame["request"]["subtype"] == "set_max_thinking_tokens";
    assert!(!sent.iter().any(asks), "it would turn thinking on again");
}

fn started(task: &str, call: Option<&str>) -> Value {
    json!({ "type": "system", "subtype": "task_started", "task_id": task, "tool_use_id": call,
        "task_type": "local_workflow", "workflow_name": "review", "description": "All of it" })
}

fn working(task: &str, index: u32, agent: &str) -> Value {
    json!({ "type": "system", "subtype": "task_progress", "task_id": task, "workflow_progress": [
        { "type": "workflow_agent", "index": index, "label": "one", "state": "progress",
          "startedAt": 5, "agentId": agent }] })
}

fn crew(events: &[AgentEvent]) -> Crew {
    let mut crew = Crew::default();
    for event in events {
        if let AgentEvent::Crew(changes) = event {
            crew.apply(changes.crew.clone());
        }
    }
    crew
}

/// A workflow that was started by a call, whose turn is over.
fn workflow() -> (Machine, Vec<AgentEvent>) {
    let mut machine = connected();
    prompt(&mut machine, "go");
    let input = json!({ "script": "export const meta = { name: 'draft' }" });
    let mut said = events(&mut machine, tool_use("t1", "Workflow", input));
    said.extend(events(&mut machine, started("w1", Some("t1"))));
    let ack = json!({ "status": "async_launched", "taskId": "w1", "taskType": "local_workflow",
        "workflowName": "review", "runId": "wf_1", "transcriptDir": "/c/wf_1" });
    said.extend(events(
        &mut machine,
        tool_result("t1", "Launched".into(), false, ack),
    ));
    said.extend(events(&mut machine, working("w1", 1, "a1")));
    said.extend(events(&mut machine, result(json!({}))));
    (machine, said)
}

#[test]
fn a_workflow_outlives_its_turn_and_can_be_stopped() {
    let (mut machine, mut said) = workflow();
    let known = crew(&said);
    assert_eq!(known.runs[0].row.as_str(), "t1");
    assert_eq!(known.members[0].state, CrewState::Running);
    assert!(known.members[0].can_open && known.runs[0].can_stop);
    let shown = rows(&said);
    let row = tool(&shown.iter().find(|(key, _)| key == "t1").unwrap().1);
    assert_eq!((row.title.as_str(), row.background), ("review", true));
    assert!(row.agent.as_ref().unwrap().run);

    machine.command(AgentCommand::StopTask { key: "none".into() });
    assert!(machine.take().frames.is_empty());
    machine.command(AgentCommand::StopTask { key: "t1".into() });
    let frames = machine.take().frames;
    let request = &frames[0]["request"];
    assert_eq!(
        (&request["subtype"], &request["task_id"]),
        (&"stop_task".into(), &"w1".into())
    );
    said.extend(events(
        &mut machine,
        answer(&frames[0]["request_id"], json!({})),
    ));
    let end = json!({ "type": "system", "subtype": "task_notification", "task_id": "w1",
        "tool_use_id": "t1", "status": "failed", "summary": "Aborted" });
    said.extend(events(&mut machine, end));
    let known = crew(&said);
    assert_eq!(known.runs[0].state, CrewState::Stopped);
    assert_eq!(known.members[0].state, CrewState::Stopped);
    let shown = rows(&said);
    let row = tool(&shown.iter().find(|(key, _)| key == "t1").unwrap().1);
    assert_eq!(
        (row.status, row.output.as_str()),
        (ToolStatus::Cancelled, "Aborted")
    );
}

#[test]
fn a_member_of_a_workflow_is_asked_for_after_the_turn() {
    let (mut machine, _) = workflow();
    let request = json!({ "type": "control_request", "request_id": "q1", "request": {
        "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "inner",
        "agent_id": "a1", "input": { "command": "ls" } } });
    let said = events(&mut machine, request);
    assert!(matches!(&said[0], AgentEvent::Request { item_key: Some(key), .. } if key == "t1"));
    let member = &crew(&said).members[0];
    assert_eq!(
        (member.state, &member.request),
        (CrewState::Waiting, &Some("q1".into()))
    );
    // A turn that begins and ends meanwhile does not answer for the user.
    prompt(&mut machine, "and?");
    let said = events(&mut machine, result(json!({})));
    assert_eq!(questions(&said), ["ended", "asked"]);
    machine.command(AgentCommand::Respond {
        request_id: "q1".into(),
        answer: allow(AllowScope::Once),
    });
    assert_eq!(
        crew(&machine.take().events).members[0].state,
        CrewState::Running
    );
}

#[test]
fn a_workflow_ends_with_its_process_and_one_without_a_call_has_a_row() {
    let mut machine = connected();
    let mut said = events(&mut machine, working("w2", 1, "a1"));
    said.extend(events(&mut machine, started("w2", None)));
    assert_eq!(rows(&said).len(), 1);
    machine.end(None);
    said.extend(machine.take().events);
    assert!(matches!(said.last(), Some(AgentEvent::Exited { .. })));
    let known = crew(&said);
    assert_eq!((known.runs.len(), known.members.len()), (1, 1));
    assert_eq!(known.runs[0].state, CrewState::Stopped);
    assert_eq!(known.members[0].state, CrewState::Stopped);
    assert_eq!(tool(&rows(&said)[0].1).status, ToolStatus::Cancelled);
}

/// One turn of Claude Code 2.1.358 in Code Mode: a script that fails, then one that works.
/// Reduced to the frames that matter here, with identifiers and paths replaced.
const SCRIPTS: &str = include_str!("../../tests/fixtures/claude_scripts.jsonl");

#[test]
fn the_scripts_of_code_mode_get_a_row_around_their_calls() {
    let mut machine = connected();
    prompt(&mut machine, "Run two scripts");
    let mut seen = Vec::new();
    for line in SCRIPTS.lines() {
        machine.frame(line);
        let effects = machine.take();
        let hooked = line.contains("hook_callback");
        let answered = effects
            .frames
            .iter()
            .any(|f| f["type"] == "control_response");
        assert_eq!(
            hooked, answered,
            "a hook that is not answered holds the script"
        );
        seen.extend(effects.events);
    }
    let rows = rows(&seen);
    let told: Vec<_> = rows
        .iter()
        .filter_map(|(_, body)| match body {
            ItemBody::Tool(call) => Some((&*call.name, &*call.title, call.status, &*call.output)),
            ItemBody::Notice { .. } => panic!("told twice: {body:?}"),
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 4, "{told:?}");
    let (name, title, status, output) = told[0];
    assert_eq!((name, title), ("REPL", "Run echo one, then throw boom"));
    assert_eq!(status, ToolStatus::Failed);
    assert!(output.starts_with("one\nError: boom\n"), "{output}");
    assert_eq!(told[1], ("Bash", "echo one", ToolStatus::Completed, "one"));
    assert_eq!(
        told[2],
        (
            "REPL",
            "Log hi, echo two, return object",
            ToolStatus::Completed,
            "two\n{ a: 1 }"
        )
    );
    assert_eq!(told[3], ("Bash", "echo two", ToolStatus::Completed, "two"));
    let code = tool(&rows[0].1).input["code"].as_str().unwrap();
    assert!(code.contains("throw new Error('boom');"), "{code}");
}

fn script_hook(event: &str, more: Value) -> Value {
    let mut call = json!({"hook_event_name": event, "tool_name": "REPL", "tool_use_id": "s",
        "cwd": "/work", "tool_input": {"code": "1", "description": "Count"}});
    for (key, value) in more.as_object().into_iter().flatten() {
        call[key] = value.clone();
    }
    json!({"type": "control_request", "request_id": "h",
        "request": {"subtype": "hook_callback", "callback_id": "script", "input": call}})
}

#[test]
fn a_script_that_is_stopped_or_ends_late_has_its_end_told() {
    // Stopped by the user.
    let mut machine = connected();
    prompt(&mut machine, "x");
    events(&mut machine, script_hook("PreToolUse", json!({})));
    machine.command(AgentCommand::Interrupt);
    let stopped = json!({"tool_response": {"code": "1", "stdout": "", "error": "Stopped"}});
    let told = rows(&events(&mut machine, script_hook("PostToolUse", stopped)));
    assert_eq!(tool(&told[0].1).status, ToolStatus::Cancelled);

    // In the background, past the end of its turn.
    let mut machine = connected();
    prompt(&mut machine, "x");
    events(&mut machine, script_hook("PreToolUse", json!({})));
    let ended = events(
        &mut machine,
        json!({"type": "result", "subtype": "success"}),
    );
    assert_eq!(tool(&rows(&ended)[0].1).status, ToolStatus::Cancelled);
    let done = json!({"tool_response": {"code": "1", "stdout": "é", "result": null}});
    let told = rows(&events(&mut machine, script_hook("PostToolUse", done)));
    assert_eq!(told[0].0, "s");
    let call = tool(&told[0].1);
    assert_eq!((call.status, &*call.output), (ToolStatus::Completed, "é"));
    assert!(call.ended_at.is_some());

    // One of an agent that has no row, and one without an id.
    let hidden = script_hook("PreToolUse", json!({"agent_id": "nobody"}));
    assert!(events(&mut machine, hidden).is_empty());
    let nameless = script_hook("PreToolUse", json!({"tool_use_id": null}));
    assert!(events(&mut machine, nameless).is_empty());
}

fn warnings(events: &[AgentEvent]) -> Vec<String> {
    let bodies = events.iter().filter_map(|event| match event {
        AgentEvent::Item {
            body: ItemBody::Notice { text, .. },
            ..
        } => Some(text.clone()),
        _ => None,
    });
    bodies.collect()
}

#[test]
fn the_user_learns_once_why_code_mode_is_off() {
    let mut machine = connected();
    let refused = json!({"type": "system", "subtype": "notification", "key": "code-mode-opt-in",
        "text": "Code Mode (experimental) isn't available: it is off.",
        "code_mode_refusal": "turned_off"});
    let told = warnings(&events(&mut machine, refused.clone()));
    assert_eq!(
        told,
        ["Code Mode (experimental) isn't available: it is off."]
    );
    machine.connect();
    machine.take();
    assert!(events(&mut machine, refused).is_empty());
    // A conversation from before the switch goes on as it was: nothing to warn about.
    let mut machine = connected();
    let earlier = json!({"type": "system", "subtype": "notification", "key": "code-mode-opt-in",
        "text": "Code Mode is on, but this session isn't using it"});
    assert!(events(&mut machine, earlier).is_empty());
}

#[test]
fn a_browser_that_is_not_there_is_told_once_and_only_when_expected() {
    let init = json!({"type": "system", "subtype": "init", "session_id": "a", "mcp_servers": []});
    let mut machine = connected();
    assert!(warnings(&events(&mut machine, init.clone())).is_empty());
    let extras = ClaudeExtras {
        chrome: true,
        code_mode: false,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build();
    let browser = runtime
        .unwrap()
        .block_on(super::extras::Browser::expected(extras, &[]));
    machine.expect_browser(browser);
    let told = warnings(&events(&mut machine, init.clone()));
    assert!(
        told.len() == 1 && told[0].contains("Claude in Chrome"),
        "{told:?}"
    );
    assert!(warnings(&events(&mut machine, init)).is_empty());
}

/// What Claude Code 2.1.358 sends with Ultracode on: a workflow it wrote by itself, the answer
/// that does not wait for it, and the turn it takes by itself once the workflow is done.
const ULTRACODE: &str = include_str!("../../tests/fixtures/claude_ultracode.jsonl");

/// Two subagents started one by one, in the same version.
const AGENTS: &str = include_str!("../../tests/fixtures/claude_agents.jsonl");

/// Every event of a recording, after one message.
fn play(recording: &str) -> Vec<AgentEvent> {
    let mut machine = connected();
    prompt(&mut machine, "Go");
    let mut seen = Vec::new();
    for line in recording.lines() {
        machine.frame(line);
        seen.extend(machine.take().events);
    }
    seen
}

#[test]
fn the_workflow_of_ultracode_shows_in_the_crew_until_it_is_done() {
    let seen = play(ULTRACODE);
    let mut turns = Vec::new();
    for event in &seen {
        match event {
            AgentEvent::TurnStarted => turns.push("started"),
            AgentEvent::TurnEnded { status, .. } => {
                assert_eq!(*status, TurnStatus::Completed);
                turns.push("ended");
            }
            _ => {}
        }
    }
    // Still at work when the first answer is over.
    let first = seen
        .iter()
        .position(|event| matches!(event, AgentEvent::TurnEnded { .. }))
        .unwrap();
    assert_eq!(crew(&seen[..first]).runs[0].state, CrewState::Running);
    let after = crew(&seen);
    assert_eq!(after.runs.len(), 1);
    assert_eq!(after.runs[0].state, CrewState::Done);
    // Two reviewers and one who confirms, all of them done.
    let states: Vec<_> = after.members.iter().map(|member| member.state).collect();
    assert_eq!(states, [CrewState::Done; 3]);
    // The second turn is one nobody asked for.
    assert_eq!(turns, ["ended", "started", "ended"]);
    let said = rows(&seen);
    let last = said.iter().rev().find_map(|(_, body)| match body {
        ItemBody::Assistant { text, .. } => Some(text.as_str()),
        _ => None,
    });
    assert!(last.unwrap().starts_with("Two bugs are confirmed"));
}

#[test]
fn agents_started_by_other_agents_show_under_them() {
    let seen = play(AGENTS);
    let agents: Vec<_> = rows(&seen)
        .into_iter()
        .filter_map(|(_, body)| match body {
            ItemBody::Tool(call) => call.agent.map(|agent| (agent.title, call.status)),
            _ => None,
        })
        .collect();
    assert_eq!(
        agents,
        [
            ("Answer with a fruit".to_owned(), ToolStatus::Completed),
            ("Answer with a river".to_owned(), ToolStatus::Completed),
        ]
    );
}

#[test]
fn ultracode_is_said_to_be_off_only_when_it_was_asked_for_and_not_taken() {
    let notices = |wanted: bool, applied: Value| {
        let tuning = Tuning {
            ultracode: Some(wanted),
            ..Tuning::default()
        };
        let config = Config::new(None, None, tuning, PermissionMode::Supervised, false);
        let mut machine = Machine::new(Path::new("/work"), config, false);
        machine.connect();
        let sent = machine.take().frames;
        let asked = sent
            .iter()
            .find(|frame| frame["request"]["subtype"] == "get_settings");
        assert_eq!(asked.is_some(), wanted, "{sent:?}");
        let Some(asked) = asked else {
            return Vec::new();
        };
        // The settings are answered first.
        for frame in &sent {
            if frame["request"]["subtype"] == "apply_flag_settings" {
                let done = json!({ "subtype": "success", "response": {} });
                events(&mut machine, answer(&frame["request_id"], done));
            }
        }
        let response = json!({ "applied": applied });
        let response = json!({ "subtype": "success", "response": response });
        let seen = events(&mut machine, answer(&asked["request_id"], response));
        rows(&seen)
            .into_iter()
            .filter_map(|(_, body)| match body {
                ItemBody::Notice { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    };
    let off = json!({ "ultracode": false, "ultracodeAvailable": false });
    let told = notices(true, off.clone());
    assert_eq!(told.len(), 1);
    assert!(told[0].contains("this model does not have it"), "{told:?}");
    let told = notices(
        true,
        json!({ "ultracode": false, "ultracodeAvailable": true }),
    );
    assert!(told[0].contains("did not take it"), "{told:?}");
    assert!(notices(true, json!({ "ultracode": true })).is_empty());
    // A version that says nothing about it.
    assert!(notices(true, json!({ "model": "m" })).is_empty());
    assert!(notices(false, off).is_empty());
}

fn system(subtype: &str, fields: Value) -> Value {
    let mut frame = json!({ "type": "system", "subtype": subtype });
    frame
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    frame
}

fn started_in_background(task: &str, kind: &str, call: &str) -> Value {
    let fields = json!({ "task_id": task, "task_type": kind, "tool_use_id": call,
        "is_backgrounded": true });
    system("task_started", fields)
}

#[test]
fn a_resumed_subagent_and_a_watched_command_run_in_the_background() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let agent = tool_use("a", "Agent", json!({"description": "Dig"}));
    events(&mut machine, assistant("1", None, agent));
    events(&mut machine, started_in_background("x", "local_agent", "a"));
    let launched = json!({"status": "async_launched", "agentId": "x"});
    events(
        &mut machine,
        tool_result("a", json!("Launched"), false, launched),
    );
    let done = json!({ "task_id": "x", "tool_use_id": "a", "status": "completed" });
    events(&mut machine, system("task_notification", done));

    // Neither result says that the work goes on.
    for (call, name, task, kind, result) in [
        (
            "m",
            "SendMessage",
            "x",
            "local_agent",
            json!({"success": true, "resumedAgentId": "x"}),
        ),
        (
            "w",
            "Monitor",
            "y",
            "local_bash",
            json!({"taskId": "y", "persistent": false}),
        ),
    ] {
        let used = tool_use(call, name, json!({}));
        events(&mut machine, assistant(call, None, used));
        events(&mut machine, started_in_background(task, kind, call));
        let row = events(&mut machine, tool_result(call, json!("ok"), false, result));
        let row = rows(&row);
        let row = tool(&row[0].1);
        assert!(row.background && row.is_running(), "{name}");
    }
    let end = events(&mut machine, result(json!({})));
    assert!(rows(&end).is_empty(), "both go on");

    // What the resumed subagent does is still filed under its first call, and goes on too.
    let child = tool_use("b", "Bash", json!({"command": "ls"}));
    events(&mut machine, assistant("2", Some("a"), child));
    prompt(&mut machine, "more");
    let end = events(&mut machine, result(json!({})));
    assert!(rows(&end).is_empty(), "{:?}", rows(&end));

    let done = json!({ "task_id": "x", "tool_use_id": "m", "status": "completed" });
    let done = events(&mut machine, system("task_notification", done));
    assert!(!tool(&rows(&done)[0].1).is_running());
}

#[test]
fn a_task_that_leaves_the_list_without_a_word_is_over() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let bash = tool_use("a", "Bash", json!({"command": "serve"}));
    events(&mut machine, assistant("1", None, bash));
    let list = |ids: &[&str]| {
        let tasks: Vec<Value> = ids.iter().map(|id| json!({ "task_id": id })).collect();
        system("background_tasks_changed", json!({ "tasks": tasks }))
    };
    // The list may name a task before its own frame does.
    assert!(rows(&events(&mut machine, list(&["x"]))).is_empty());
    events(&mut machine, started_in_background("x", "local_bash", "a"));
    let started = json!({"backgroundTaskId": "x"});
    events(&mut machine, tool_result("a", json!("ok"), false, started));
    events(&mut machine, result(json!({})));
    assert!(rows(&events(&mut machine, list(&["x", "other"]))).is_empty());
    let gone = events(&mut machine, list(&[]));
    assert_eq!(tool(&rows(&gone)[0].1).status, ToolStatus::Completed);
    assert!(rows(&events(&mut machine, list(&[]))).is_empty());
    // A frame without the list says nothing.
    events(&mut machine, system("background_tasks_changed", json!({})));
}

#[test]
fn a_task_that_ended_before_its_call_returned_does_not_stay() {
    let mut machine = connected();
    prompt(&mut machine, "hi");
    let watch = tool_use("w", "Monitor", json!({}));
    events(&mut machine, assistant("1", None, watch));
    events(&mut machine, started_in_background("y", "local_bash", "w"));
    let done = json!({ "task_id": "y", "tool_use_id": "w", "status": "completed" });
    events(&mut machine, system("task_notification", done));
    let row = events(
        &mut machine,
        tool_result("w", json!("ok"), false, json!({"taskId": "y"})),
    );
    assert!(!tool(&rows(&row)[0].1).is_running());
}

#[test]
fn only_a_missing_conversation_counts_as_lost() {
    let missing = "No conversation found with session ID: x";
    let cases = [
        // Claude Code 2.1.358, and versions that do not give the reason.
        (json!("resume_target_not_found"), missing, true),
        (Value::Null, missing, true),
        (
            json!("config_file_invalid"),
            "The settings are broken",
            false,
        ),
        (Value::Null, "Overloaded", false),
    ];
    for (reason, error, lost) in cases {
        let mut machine = connected();
        prompt(&mut machine, "hi");
        let told = events(
            &mut machine,
            result(
                json!({"is_error": true, "subtype": "error_during_execution",
                "startup_failure_reason": reason, "errors": [error]}),
            ),
        );
        assert_eq!(
            told.contains(&AgentEvent::ConversationLost),
            lost,
            "{error}"
        );
    }
}

//! The machine without a process, for the orders of messages that the fake agent never has.

use super::{asks::asked_command, *};

/// A request that was sent: what an answer needs, and what it asked for.
type Call = (Tag, &'static str, Value);

fn calls(machine: &mut Machine) -> Vec<Call> {
    let sent = machine.take().out.into_iter().filter_map(|out| match out {
        Out::Call {
            tag,
            method,
            params,
        } => Some((tag, method, params)),
        _ => None,
    });
    sent.collect()
}

fn call(machine: &mut Machine, method: &str) -> Call {
    let mut calls = calls(machine);
    let at = calls.iter().position(|(_, sent, _)| *sent == method);
    match at {
        Some(at) => calls.swap_remove(at),
        None => panic!("{method} was not sent: {calls:?}"),
    }
}

fn prompt(machine: &mut Machine, text: &str) {
    machine.command(AgentCommand::Prompt(Prompt {
        text: text.to_owned(),
        images: Vec::new(),
    }));
}

/// A machine that asked for its conversation, and that request.
fn opening(mode: PermissionMode) -> (Machine, Call) {
    let config = Config::new(None, None, None, mode);
    let mut machine = Machine::new(Path::new("/work"), config, Start::default());
    machine.connect();
    let (tag, ..) = call(&mut machine, "initialize");
    machine.answered(tag, Ok(json!({})));
    let (tag, ..) = call(&mut machine, "account/read");
    machine.answered(tag, Ok(json!({})));
    let thread = call(&mut machine, "thread/start");
    (machine, thread)
}

/// A machine whose turn runs.
fn running() -> Machine {
    let (mut machine, (tag, ..)) = opening(PermissionMode::Supervised);
    machine.answered(tag, Ok(json!({ "thread": { "id": "t" } })));
    prompt(&mut machine, "one");
    let (tag, ..) = call(&mut machine, "turn/start");
    machine.answered(tag, Ok(json!({ "turn": { "id": "1" } })));
    machine.take();
    machine
}

fn notify(machine: &mut Machine, method: &str, params: Value) -> Vec<AgentEvent> {
    machine.incoming(Incoming::Notification {
        method: method.to_owned(),
        params,
    });
    std::mem::take(&mut machine.effects.events)
}

fn completed(machine: &mut Machine, status: &str) -> Vec<AgentEvent> {
    let turn = json!({ "id": "1", "status": status });
    notify(
        machine,
        "turn/completed",
        json!({ "threadId": "t", "turn": turn }),
    )
}

fn said(machine: &mut Machine, id: &str, content: Value) -> Vec<AgentEvent> {
    let item = json!({ "type": "userMessage", "id": id, "content": content });
    let params = json!({ "threadId": "t", "turnId": "1", "item": item });
    notify(machine, "item/started", params)
}

fn read(count: usize) -> AgentEvent {
    AgentEvent::PromptsRead { count }
}

fn refused() -> Result<Value, CallError> {
    Err(CallError::Rpc(RpcError::new(-32600, "no turn to steer")))
}

#[test]
fn a_mode_chosen_while_the_conversation_opens_applies_to_its_first_turn() {
    for (first, then) in [
        (PermissionMode::FullAccess, PermissionMode::Supervised),
        (PermissionMode::Supervised, PermissionMode::FullAccess),
        (PermissionMode::AcceptEdits, PermissionMode::AcceptEdits),
    ] {
        let (mut machine, (tag, _, asked)) = opening(first);
        assert_eq!(asked["approvalPolicy"], policy(first).approval);
        machine.command(AgentCommand::Configure {
            model: None,
            effort: None,
            tuning: Default::default(),
            mode: then,
            plan: false,
        });
        prompt(&mut machine, "go");
        machine.answered(tag, Ok(json!({ "thread": { "id": "t" } })));
        let (_, _, turn) = call(&mut machine, "turn/start");
        if first == then {
            assert_eq!(turn.get("approvalPolicy"), None, "it is set already");
            continue;
        }
        assert_eq!(turn["approvalPolicy"], policy(then).approval);
        assert_eq!(turn["sandboxPolicy"]["type"], policy(then).sandbox_type);
    }
}

#[test]
fn what_codex_applies_is_compared_with_what_it_was_asked() {
    let (mut machine, (tag, ..)) = opening(PermissionMode::FullAccess);
    machine.command(AgentCommand::Configure {
        model: None,
        effort: None,
        tuning: Default::default(),
        mode: PermissionMode::Supervised,
        plan: false,
    });
    let applied = policy(PermissionMode::FullAccess).approval;
    let answer = json!({ "thread": { "id": "t" }, "approvalPolicy": applied });
    machine.answered(tag, Ok(answer));
    let events = machine.take().events;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::Item { .. })),
        "{events:?}"
    );
}

#[test]
fn a_message_refused_after_a_stop_or_a_failure_is_not_sent_again() {
    // The refusal comes before the end of the turn, or after it.
    for (stopped, late) in [(true, true), (true, false), (false, true)] {
        let mut machine = running();
        prompt(&mut machine, "two");
        let (tag, ..) = call(&mut machine, "turn/steer");
        let status = if stopped {
            machine.command(AgentCommand::Interrupt);
            "interrupted"
        } else {
            "failed"
        };
        if late {
            completed(&mut machine, status);
            machine.answered(tag, refused());
        } else {
            machine.answered(tag, refused());
            completed(&mut machine, status);
        }
        let effects = machine.take();
        assert!(!effects.events.contains(&AgentEvent::TurnStarted));
        // Whoever has it back sends it once.
        prompt(&mut machine, "two");
        let sent = calls(&mut machine);
        assert_eq!(sent.len(), 1, "stopped {stopped}, late {late}: {sent:?}");
        assert_eq!(sent[0].2["input"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn a_message_refused_because_the_turn_was_over_starts_the_next_one() {
    let mut machine = running();
    prompt(&mut machine, "two");
    let (tag, ..) = call(&mut machine, "turn/steer");
    completed(&mut machine, "completed");
    machine.answered(tag, refused());
    let effects = machine.take();
    assert!(effects.events.contains(&AgentEvent::TurnStarted));
    assert!(
        matches!(&effects.out[..], [Out::Call { method: "turn/start", params, .. }]
        if params["input"][0]["text"] == "two")
    );
}

#[test]
fn messages_are_read_when_codex_repeats_them() {
    let text = |text: &str| json!([{ "type": "text", "text": text }]);
    let mut machine = running();
    assert_eq!(said(&mut machine, "a", text("one")), [], "the turn's own");
    for text in ["two", "three", "three", ""] {
        prompt(&mut machine, text);
        let (tag, ..) = call(&mut machine, "turn/steer");
        machine.answered(tag, Ok(json!({ "turnId": "1" })));
        assert_eq!(machine.take().events, [], "taken in, not read");
    }
    assert_eq!(said(&mut machine, "b", text("something else")), []);
    // The ones before it went to the model with it, or earlier.
    assert_eq!(said(&mut machine, "c", text("three")), [read(2)]);
    assert_eq!(said(&mut machine, "d", text("three")), [read(1)]);
    let image = json!([{ "type": "image", "url": "data:" }]);
    assert_eq!(said(&mut machine, "e", image.clone()), [read(1)]);
    assert_eq!(said(&mut machine, "f", image), []);
}

#[test]
fn a_message_sent_again_is_read_once() {
    let mut machine = running();
    prompt(&mut machine, "two");
    let (tag, ..) = call(&mut machine, "turn/steer");
    machine.answered(tag, refused());
    prompt(&mut machine, "three");
    let again: Vec<_> = calls(&mut machine);
    let texts: Vec<_> = again.iter().map(|(.., p)| &p["input"][0]["text"]).collect();
    assert_eq!(texts, ["two", "three"]);
    let text = |text: &str| json!([{ "type": "text", "text": text }]);
    assert_eq!(said(&mut machine, "a", text("two")), [read(1)]);
    assert_eq!(said(&mut machine, "b", text("three")), [read(1)]);
}

#[test]
fn messages_that_wait_for_the_conversation_are_read_together() {
    let (mut machine, (tag, ..)) = opening(PermissionMode::Supervised);
    for text in ["one", "two", "three"] {
        prompt(&mut machine, text);
    }
    machine.answered(tag, Ok(json!({ "thread": { "id": "t" } })));
    let (tag, _, params) = call(&mut machine, "turn/start");
    assert_eq!(params["input"].as_array().unwrap().len(), 3);
    machine.answered(tag, Ok(json!({ "turn": { "id": "1" } })));
    assert_eq!(machine.take().events, [read(2)]);
}

#[test]
fn why_something_was_refused_is_told_before_the_refusal() {
    let mut machine = running();
    machine.incoming(Incoming::Request {
        id: json!(7),
        method: "item/commandExecution/requestApproval".to_owned(),
        params: json!({ "threadId": "t", "turnId": "1", "itemId": "i", "command": "ls" }),
    });
    let events = machine.take().events;
    let asked = events.iter().find_map(|event| match event {
        AgentEvent::Request { id, .. } => Some(id.clone()),
        _ => None,
    });
    machine.command(AgentCommand::Respond {
        request_id: asked.expect("a question"),
        answer: RequestAnswer::Deny {
            feedback: Some("use tabs".to_owned()),
        },
    });
    let out = machine.take().out;
    assert!(
        matches!(
            &out[..],
            [
                Out::Call {
                    method: "turn/steer",
                    ..
                },
                Out::Reply { .. }
            ]
        ),
        "{out:?}"
    );
}

#[test]
fn a_command_is_shown_with_everything_that_changes_it() {
    // As Codex 0.120 sends it, from the source of its protocol.
    let usual = json!({
        "kind": "command", "threadId": "t", "turnId": "1", "itemId": "i", "startedAtMs": 5,
        "approvalId": null, "environmentId": "local", "reason": "Why", "command": "ls",
        "cwd": "/shop", "commandActions": [{ "type": "unknown", "command": "ls" }],
        "additionalPermissions": null, "proposedExecpolicyAmendment": ["ls"],
        "proposedNetworkPolicyAmendments": null, "availableDecisions": ["accept", "cancel"],
    });
    let shown = json!({ "command": "ls", "cwd": "/shop" });
    assert_eq!(asked_command(&usual), shown);
    let more = [
        (
            "additionalPermissions",
            json!({ "network": { "enabled": true } }),
        ),
        ("environmentId", json!("devbox")),
        ("kind", json!("writeStdin")),
        ("somethingNew", json!(false)),
    ];
    for (key, value) in more {
        let mut params = usual.clone();
        params[key] = value.clone();
        let mut shown = shown.clone();
        shown[key] = value;
        assert_eq!(asked_command(&params), shown, "{key}");
    }
    assert_eq!(asked_command(&Value::Null), json!({ "command": "" }));
}

/// A machine in a real folder whose turn runs in this mode.
fn running_in(folder: &Path, mode: PermissionMode, plan: bool) -> Machine {
    let config = Config::new(Some("m".into()), None, None, mode).planning(plan);
    let mut machine = Machine::new(folder, config, Start::default());
    machine.thread = Some("t".to_owned());
    machine.applied.plans = Some(false);
    prompt(&mut machine, "one");
    let (tag, ..) = call(&mut machine, "turn/start");
    machine.answered(tag, Ok(json!({ "turn": { "id": "1" } })));
    machine.take();
    machine
}

/// What is answered at once when Codex asks about a patch with these changes.
fn patched(machine: &mut Machine, thread: &str, changes: Value, grant: Value) -> Option<Value> {
    let item =
        json!({ "type": "fileChange", "id": "i", "changes": changes, "status": "inProgress" });
    let params = json!({ "threadId": thread, "turnId": "1", "item": item });
    notify(machine, "item/started", params);
    asked_about_patch(machine, thread, grant)
}

fn asked_about_patch(machine: &mut Machine, thread: &str, grant: Value) -> Option<Value> {
    machine.incoming(Incoming::Request {
        id: json!(7),
        method: "item/fileChange/requestApproval".to_owned(),
        params: json!({ "threadId": thread, "turnId": "1", "itemId": "i", "reason": null,
            "grantRoot": grant }),
    });
    let effects = machine.take();
    let asked = effects
        .events
        .iter()
        .any(|event| matches!(event, AgentEvent::Request { .. }));
    let answer = effects.out.into_iter().find_map(|out| match out {
        Out::Reply { answer, .. } => Some(answer.unwrap()["decision"].clone()),
        _ => None,
    });
    assert_eq!(asked, answer.is_none(), "asked or answered, never both");
    machine.asks.clear();
    answer
}

fn update(path: &str, moved: Value) -> Value {
    json!({ "path": path, "kind": { "type": "update", "movePath": moved }, "diff": "" })
}

#[test]
fn accepted_edits_stay_in_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = running_in(dir.path(), PermissionMode::AcceptEdits, false);
    let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let none = Value::Null;
    let yes = Some(json!("accept"));
    let inside = update(&at("src/a.rs"), Value::Null);
    for fine in [
        json!([inside]),
        json!([update("a.rs", Value::Null)]),
        json!([update(&at("a"), json!(at("b")))]),
        json!([{ "path": at("new"), "kind": { "type": "add" }, "diff": "" }]),
        json!([{ "path": at("old"), "kind": { "type": "delete" }, "diff": "" }]),
    ] {
        assert_eq!(
            patched(&mut machine, "t", fine.clone(), none.clone()),
            yes,
            "{fine}"
        );
    }
    for odd in [
        json!([]),
        Value::Null,
        json!([update("/etc/hosts", Value::Null)]),
        json!([update("../x", Value::Null)]),
        json!([inside, update("/etc/hosts", Value::Null)]),
        // Only the old name, or only the new one, is outside.
        json!([update("/etc/hosts", json!(at("a")))]),
        json!([update(&at("a"), json!("/etc/hosts"))]),
        json!([update(&at(".git/hooks/pre-commit"), Value::Null)]),
        json!([update(&at("sub/.GIT/config"), Value::Null)]),
        json!([update(&at(".codex/config.toml"), Value::Null)]),
        json!([update(&at("a"), json!(at(".agents/x")))]),
        json!([{ "path": at("a"), "kind": { "type": "link" } }]),
    ] {
        assert_eq!(
            patched(&mut machine, "t", odd.clone(), none.clone()),
            None,
            "{odd}"
        );
    }
    let wider = json!(dir.path());
    assert_eq!(patched(&mut machine, "t", json!([inside]), wider), None);
    // A patch that nobody announced.
    machine.patches.clear();
    assert_eq!(asked_about_patch(&mut machine, "t", none.clone()), None);
    // The list can change before the question.
    patched(&mut machine, "t", json!([inside]), none.clone());
    let changed = json!({ "threadId": "t", "turnId": "1", "itemId": "i",
        "changes": [update("/etc/hosts", Value::Null)] });
    notify(&mut machine, "item/fileChange/patchUpdated", changed);
    assert_eq!(asked_about_patch(&mut machine, "t", none), None);
}

#[test]
fn only_this_mode_accepts_edits_and_never_in_a_plan() {
    let dir = tempfile::tempdir().unwrap();
    let change = json!([update("a", Value::Null)]);
    for (mode, plan, accepted) in [
        (PermissionMode::AcceptEdits, false, true),
        (PermissionMode::AcceptEdits, true, false),
        (PermissionMode::Supervised, false, false),
        (PermissionMode::Auto, false, false),
        (PermissionMode::FullAccess, true, false),
    ] {
        let mut machine = running_in(dir.path(), mode, plan);
        let answer = patched(&mut machine, "t", change.clone(), Value::Null);
        assert_eq!(answer.is_some(), accepted, "{mode:?} {plan}");
    }
    // The thread goes into plan mode, or leaves it, while the turn runs.
    let configure = |plan| AgentCommand::Configure {
        model: None,
        effort: None,
        tuning: Default::default(),
        mode: PermissionMode::AcceptEdits,
        plan,
    };
    for begun in [false, true] {
        let mut machine = running_in(dir.path(), PermissionMode::AcceptEdits, begun);
        machine.command(configure(!begun));
        assert_eq!(
            patched(&mut machine, "t", change.clone(), Value::Null),
            None
        );
    }
}

#[test]
fn what_was_allowed_for_the_conversation_stops_at_a_plan() {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = running_in(dir.path(), PermissionMode::Supervised, false);
    let change = |path: &str| json!([update(path, Value::Null)]);
    let item = json!({ "type": "fileChange", "id": "i", "changes": change("a") });
    notify(
        &mut machine,
        "item/started",
        json!({ "threadId": "t", "turnId": "1", "item": item }),
    );
    machine.incoming(Incoming::Request {
        id: json!(7),
        method: "item/fileChange/requestApproval".to_owned(),
        params: json!({ "threadId": "t", "turnId": "1", "itemId": "i" }),
    });
    machine.take();
    machine.command(AgentCommand::Respond {
        request_id: "7".to_owned(),
        answer: RequestAnswer::Allow {
            scope: AllowScope::Session,
        },
    });
    let out = machine.take().out;
    assert!(
        matches!(&out[..], [Out::Reply { answer: Ok(answer), .. }] if answer["decision"] == "accept"),
        "Codex must not remember it: {out:?}"
    );
    assert!(patched(&mut machine, "t", change("a"), Value::Null).is_some());
    assert!(patched(&mut machine, "t", change("b"), Value::Null).is_none());
    machine.config.plan = true;
    assert!(patched(&mut machine, "t", change("a"), Value::Null).is_none());
}

#[test]
fn the_patch_of_another_agent_can_change_before_the_question() {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = running_in(dir.path(), PermissionMode::AcceptEdits, false);
    let started = json!({ "type": "subAgentActivity", "id": "s", "kind": "started",
        "agentThreadId": "c", "agentPath": "helper" });
    notify(
        &mut machine,
        "item/started",
        json!({ "threadId": "t", "turnId": "1", "item": started }),
    );
    let inside = json!([update("a.rs", Value::Null)]);
    let yes = Some(json!("accept"));
    assert_eq!(patched(&mut machine, "c", inside.clone(), Value::Null), yes);
    let change = |machine: &mut Machine, changes: &Value| {
        let params = json!({ "threadId": "c", "turnId": "1", "itemId": "i", "changes": changes });
        notify(machine, "item/fileChange/patchUpdated", params)
    };
    let events = change(&mut machine, &json!([update("/etc/hosts", Value::Null)]));
    let is_shown = |event: &AgentEvent| {
        matches!(event, AgentEvent::Item { parent: Some(_), body: ItemBody::Tool(call), .. }
            if call.changes[0].path == "/etc/hosts")
    };
    assert!(events.iter().any(is_shown), "{events:?}");
    machine.incoming(Incoming::Request {
        id: json!(7),
        method: "item/fileChange/requestApproval".to_owned(),
        params: json!({ "threadId": "c", "turnId": "1", "itemId": "i" }),
    });
    let asked = machine.take().events;
    let is_told = |event: &AgentEvent| {
        matches!(event, AgentEvent::Request { body: RequestBody::Approval { changes, .. }, .. }
            if changes[0].path == "/etc/hosts")
    };
    assert!(asked.iter().any(is_told), "{asked:?}");
    machine.asks.clear();
    change(&mut machine, &json!([]));
    assert_eq!(asked_about_patch(&mut machine, "c", Value::Null), None);
    change(&mut machine, &inside);
    assert_eq!(asked_about_patch(&mut machine, "c", Value::Null), yes);
}

/// Asks, allows it for the conversation, asks again. Whether the first question offered that, and
/// whether the second one was needed.
fn allowed_then_asked(method: &str, params: &Value) -> (bool, bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = running_in(dir.path(), PermissionMode::Supervised, false);
    let ask = |machine: &mut Machine| {
        machine.incoming(Incoming::Request {
            id: json!(7),
            method: method.to_owned(),
            params: params.clone(),
        });
        let events = machine.take().events;
        events.into_iter().find_map(|event| match event {
            AgentEvent::Request {
                body:
                    RequestBody::Approval {
                        can_allow_session, ..
                    },
                ..
            } => Some(can_allow_session),
            _ => None,
        })
    };
    let offered = ask(&mut machine).expect("a first question");
    machine.command(AgentCommand::Respond {
        request_id: "7".to_owned(),
        answer: RequestAnswer::Allow {
            scope: AllowScope::Session,
        },
    });
    let out = machine.take().out;
    let is_once = |answer: &Value| match method {
        "item/permissions/requestApproval" => answer["scope"] == "turn",
        "mcpServer/elicitation/request" => {
            answer["action"] == "accept" && answer["_meta"].is_null()
        }
        _ => answer["decision"] == "accept",
    };
    assert!(
        matches!(&out[..], [Out::Reply { answer: Ok(answer), .. }] if is_once(answer)),
        "Codex must not remember it: {out:?}"
    );
    (offered, ask(&mut machine).is_some())
}

#[test]
fn a_tool_without_its_names_is_never_allowed_for_the_conversation() {
    let ask = |server: Value, tool: Value| {
        let params = json!({ "threadId": "t", "turnId": "1", "mode": "form", "serverName": server,
            "message": "May it?", "requestedSchema": { "type": "object", "properties": {} },
            "_meta": { "codex_approval_kind": "mcp_tool_call", "tool_name": tool,
                "persist": ["session"] } });
        allowed_then_asked("mcpServer/elicitation/request", &params)
    };
    assert_eq!(ask(json!("s"), json!("t")), (true, false));
    for odd in [Value::Null, json!(""), json!(" "), json!(1)] {
        assert_eq!(ask(odd.clone(), json!("t")), (false, true), "{odd}");
        assert_eq!(ask(json!("s"), odd.clone()), (false, true), "{odd}");
        assert_eq!(ask(odd.clone(), odd.clone()), (false, true), "{odd}");
    }
}

#[test]
fn a_patch_whose_files_are_unknown_is_never_allowed_for_the_conversation() {
    let params = json!({ "threadId": "t", "turnId": "1", "itemId": "unknown" });
    let asked = allowed_then_asked("item/fileChange/requestApproval", &params);
    assert_eq!(asked, (false, true));
}

#[test]
fn rights_that_are_not_told_are_never_allowed_for_the_conversation() {
    let ask = |cwd: Value, wanted: Value| {
        let params = json!({ "threadId": "t", "turnId": "1", "itemId": "i", "cwd": cwd,
            "permissions": wanted });
        allowed_then_asked("item/permissions/requestApproval", &params)
    };
    let wanted = json!({ "network": { "enabled": true } });
    assert_eq!(ask(json!("/w"), wanted.clone()), (true, false));
    assert_eq!(ask(Value::Null, wanted), (false, true));
    assert_eq!(ask(json!("/w"), Value::Null), (false, true));
    assert_eq!(ask(json!("/w"), json!({})), (false, true));
}

#[test]
fn codex_is_told_to_leave_its_plan_mode() {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = running_in(dir.path(), PermissionMode::FullAccess, true);
    let mut next = |plan: bool| {
        completed(&mut machine, "completed");
        machine.config.plan = plan;
        prompt(&mut machine, "next");
        let (tag, _, turn) = call(&mut machine, "turn/start");
        machine.answered(tag, Ok(json!({ "turn": { "id": "1" } })));
        turn
    };
    let left = next(false);
    assert_eq!(left["collaborationMode"]["mode"], "default");
    assert_eq!(left["collaborationMode"]["settings"]["model"], "m");
    assert_eq!(left["sandboxPolicy"]["type"], "dangerFullAccess");
    assert!(
        next(false).get("collaborationMode").is_none(),
        "once is enough"
    );
    let back = next(true);
    assert_eq!(back["collaborationMode"]["mode"], "plan");
    assert_eq!(back["sandboxPolicy"]["type"], "readOnly");
    assert_eq!(back["approvalPolicy"], "on-request");
    assert_eq!(back["approvalsReviewer"], "user");
}

#[test]
fn a_conversation_left_in_plan_mode_is_taken_out_of_it() {
    let (mut machine, (tag, ..)) = opening(PermissionMode::Supervised);
    prompt(&mut machine, "go");
    let answer =
        json!({ "thread": { "id": "t" }, "model": "m", "collaborationMode": { "mode": "plan" } });
    machine.answered(tag, Ok(answer));
    let (_, _, turn) = call(&mut machine, "turn/start");
    assert_eq!(turn["collaborationMode"]["mode"], "default");
}

#[test]
fn a_plan_without_a_model_fails_instead_of_working() {
    let (mut machine, (tag, ..)) = opening(PermissionMode::FullAccess);
    machine.config.plan = true;
    prompt(&mut machine, "go");
    machine.answered(tag, Ok(json!({ "thread": { "id": "t" } })));
    let effects = machine.take();
    assert!(!effects.out.iter().any(|out| matches!(
        out,
        Out::Call {
            method: "turn/start",
            ..
        }
    )));
    assert!(effects.events.iter().any(|event| matches!(
        event,
        AgentEvent::TurnEnded {
            status: TurnStatus::Failed,
            ..
        }
    )));
}

#[test]
fn a_goal_from_before_does_not_start_by_itself() {
    let mut machine = running();
    let goal = |created: i64, status: &str| json!({ "threadId": "t", "goal": { "status": status, "createdAt": created } });
    notify(&mut machine, "thread/goal/updated", goal(1, "active"));
    let (_, _, params) = call(&mut machine, "thread/goal/set");
    assert_eq!(params, json!({ "threadId": "t", "status": "paused" }));
    // Codex made this one in the turn that the user asked for.
    let mut machine = running();
    notify(
        &mut machine,
        "thread/goal/updated",
        goal(i64::MAX, "active"),
    );
    assert!(calls(&mut machine).is_empty());
    // Its state is told when it changes, not with every token.
    let told = |events: Vec<AgentEvent>| events.len();
    assert_eq!(
        told(notify(
            &mut machine,
            "thread/goal/updated",
            goal(1, "active")
        )),
        0
    );
    assert_eq!(
        told(notify(
            &mut machine,
            "thread/goal/updated",
            goal(1, "blocked")
        )),
        1
    );
    assert_eq!(
        told(notify(
            &mut machine,
            "thread/goal/updated",
            goal(1, "blocked")
        )),
        0
    );
}

#[test]
fn a_turn_that_the_goal_began_before_it_was_paused_is_stopped() {
    let mut machine = running();
    let goal = json!({ "status": "active", "createdAt": i64::MAX });
    notify(
        &mut machine,
        "thread/goal/updated",
        json!({ "threadId": "t", "goal": goal }),
    );
    machine.command(AgentCommand::Interrupt);
    let (pause, ..) = call(&mut machine, "thread/goal/set");
    // The turn was over when Codex read about the stop, and the next one runs.
    completed(&mut machine, "completed");
    let begun = |id: &str| json!({ "threadId": "t", "turn": { "id": id } });
    notify(&mut machine, "turn/started", begun("2"));
    let (_, _, stop) = call(&mut machine, "turn/interrupt");
    assert_eq!(stop["turnId"], "2");
    machine.answered(pause, Ok(json!({ "goal": { "status": "paused" } })));
    machine.take();
    let ended = json!({ "threadId": "t", "turn": { "id": "2", "status": "interrupted" } });
    notify(&mut machine, "turn/completed", ended);
    // Once it is paused, a turn that Codex begins has another reason.
    machine.incoming(Incoming::Notification {
        method: "turn/started".to_owned(),
        params: begun("3"),
    });
    assert!(machine.take().out.is_empty());
}

#[test]
fn a_goal_that_is_stopped_while_it_is_set_never_becomes_active() {
    let mut machine = running();
    completed(&mut machine, "completed");
    machine.take();
    prompt(&mut machine, "/goal Ship");
    let (tag, ..) = call(&mut machine, "thread/goal/get");
    machine.command(AgentCommand::Interrupt);
    machine.take();
    machine.answered(tag, Ok(json!({ "goal": null })));
    let effects = machine.take();
    assert!(effects.out.is_empty(), "{:?}", effects.out);
    assert!(matches!(
        &effects.events[..],
        [AgentEvent::TurnEnded {
            status: TurnStatus::Interrupted,
            ..
        }]
    ));
}

/// The model that the first turn asks for, and the one after the choice is taken back.
fn asked_models(chosen: Option<&str>, resume: Option<&str>, usual: Value) -> [Value; 2] {
    let config = |model: Option<&str>| {
        let model = model.map(str::to_owned);
        Config::new(model, None, None, PermissionMode::Supervised)
    };
    let start = Start {
        resume: resume.map(str::to_owned),
        ..Start::default()
    };
    let mut machine = Machine::new(Path::new("/work"), config(chosen), start);
    machine.connect();
    let (tag, ..) = call(&mut machine, "initialize");
    machine.answered(tag, Ok(json!({})));
    let (tag, ..) = call(&mut machine, "account/read");
    machine.answered(tag, Ok(json!({})));
    let models = json!({ "data": [{ "model": "best", "isDefault": true }, { "model": "old" }] });
    let opened = json!({ "thread": { "id": "t" }, "model": "old" });
    for (tag, method, _) in calls(&mut machine) {
        let answer = match method {
            "model/list" => Ok(models.clone()),
            "config/read" if usual.is_null() => {
                Err(CallError::Rpc(RpcError::method_not_found(method)))
            }
            "config/read" => Ok(json!({ "config": usual })),
            "thread/start" | "thread/resume" => Ok(opened.clone()),
            _ => continue,
        };
        machine.answered(tag, answer);
    }
    [0, 1].map(|turn| {
        machine.config = config(chosen.filter(|_| turn == 0));
        prompt(&mut machine, "hi");
        let (.., params) = call(&mut machine, "turn/start");
        machine.turn = None;
        params["model"].clone()
    })
}

#[test]
fn without_a_choice_codex_runs_the_model_of_its_configuration() {
    let none = Value::Null;
    // What it opened a new conversation with is that one already.
    assert_eq!(
        asked_models(None, None, json!({})),
        [none.clone(), none.clone()]
    );
    // An older conversation goes on with its own model unless told otherwise.
    let house = json!({ "model": "house" });
    assert_eq!(asked_models(None, Some("t"), house.clone())[0], "house");
    assert_eq!(asked_models(None, Some("t"), json!({}))[0], "best");
    assert_eq!(asked_models(Some("old"), None, house)[1], "house");
    // Not known: left as it is.
    assert_eq!(asked_models(None, Some("t"), none.clone())[0], none);
}

#[test]
fn only_a_missing_conversation_counts_as_lost() {
    let id = "11111111-2222-4333-8444-555555555555";
    let cases = [
        (format!("no rollout found for thread id {id}"), true),
        (format!("thread {id} not found"), true),
        (format!("thread not found: {id}"), true),
        (format!("thread {id} is archived"), false),
        ("failed to read thread: permission denied".into(), false),
        ("thread config: model `x` not found".into(), false),
        (String::new(), false),
    ];
    for (message, lost) in cases {
        for resume in [Some(id.to_owned()), None] {
            let resumes = resume.is_some();
            let start = Start {
                resume,
                ..Start::default()
            };
            let config = Config::new(None, None, None, PermissionMode::Supervised);
            let mut machine = Machine::new(Path::new("/work"), config, start);
            let error = RpcError::new(-32600, message.clone());
            machine.answered(Tag::Thread, Err(CallError::Rpc(error)));
            let told = machine
                .take()
                .events
                .contains(&AgentEvent::ConversationLost);
            assert_eq!(told, lost && resumes, "{message}");
            assert!(machine.fatal().is_some());
        }
    }
}

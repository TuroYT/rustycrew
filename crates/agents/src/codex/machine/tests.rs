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

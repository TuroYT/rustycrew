//! The machine without a process: lines go in, frames and events come out. What an agent
//! says that the fake agent never does is tested here.

use super::*;

const LONG: usize = 400;

struct Rig {
    machine: Machine,
    wire: mpsc::UnboundedReceiver<String>,
    /// Frames sent and not looked at yet.
    backlog: VecDeque<Value>,
    folder: tempfile::TempDir,
}

fn setup(folder: &std::path::Path, mode: PermissionMode) -> Setup {
    Setup {
        name: "agent".to_owned(),
        root: Root::new(folder),
        resume: None,
        fork: false,
        mcp: None,
        tools: Tooling::default(),
        wanted: Wanted::default(),
        mode,
    }
}

impl Rig {
    fn new(change: impl FnOnce(&mut Setup)) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mut setup = setup(folder.path(), PermissionMode::Supervised);
        change(&mut setup);
        let (tx, wire) = mpsc::unbounded_channel();
        let machine = Machine::new(setup, Peer::new(tx, true));
        Self {
            machine,
            wire,
            backlog: VecDeque::new(),
            folder,
        }
    }

    /// A session that is open, with the agent saying what `capabilities` says.
    fn ready(capabilities: Value, change: impl FnOnce(&mut Setup)) -> Self {
        let mut rig = Self::new(change);
        rig.machine.connect();
        let id = rig.request("initialize")["id"].clone();
        rig.reply(
            &id,
            json!({ "protocolVersion": 1, "agentCapabilities": capabilities }),
        );
        let id = rig.request("session/new")["id"].clone();
        rig.reply(&id, json!({ "sessionId": "s1" }));
        rig.events();
        rig
    }

    fn default() -> Self {
        Self::ready(json!({ "promptCapabilities": { "image": true } }), |_| {})
    }

    fn collect(&mut self) {
        while let Ok(line) = self.wire.try_recv() {
            self.backlog.push_back(serde_json::from_str(&line).unwrap());
        }
    }

    /// Everything the machine sent so far.
    fn sent(&mut self) -> Vec<Value> {
        self.collect();
        self.backlog.drain(..).collect()
    }

    /// The next frame to send for that method. Others stay for later.
    fn request(&mut self, method: &str) -> Value {
        self.collect();
        let at = self
            .backlog
            .iter()
            .position(|frame| frame["method"] == method);
        match at.and_then(|at| self.backlog.remove(at)) {
            Some(frame) => frame,
            None => panic!("{method} was not sent: {:?}", self.backlog),
        }
    }

    fn reply(&mut self, id: &Value, result: Value) {
        self.feed(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    fn fail(&mut self, id: &Value, code: i64, message: &str) {
        self.feed(
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        );
    }

    fn feed(&mut self, frame: Value) {
        self.machine.frame(&frame.to_string());
    }

    fn update(&mut self, update: Value) {
        self.feed(json!({ "method": "session/update", "params": { "sessionId": "s1", "update": update } }));
    }

    fn events(&mut self) -> Vec<AgentEvent> {
        self.machine.take()
    }

    /// Starts a turn and returns the id of its `session/prompt`.
    fn prompt(&mut self, text: &str) -> Value {
        let prompt = Prompt {
            text: text.to_owned(),
            images: Vec::new(),
        };
        self.machine.command(AgentCommand::Prompt(prompt));
        self.request("session/prompt")["id"].clone()
    }

    fn ask(&mut self, id: i64, call: Value, options: Value) {
        self.feed(json!({
            "id": id, "method": "session/request_permission",
            "params": { "sessionId": "s1", "toolCall": call, "options": options },
        }));
    }

    /// The reply to a request of the agent's, found among what was sent.
    fn answer_to(&mut self, id: i64) -> Option<Value> {
        let sent = self.sent();
        sent.into_iter()
            .find(|frame| frame["id"] == id && frame.get("method").is_none())
    }
}

fn turn_end(events: &[AgentEvent]) -> (TurnStatus, Option<String>) {
    events
        .iter()
        .find_map(|event| match event {
            AgentEvent::TurnEnded { status, error, .. } => {
                Some((*status, error.as_ref().map(|error| error.message.clone())))
            }
            _ => None,
        })
        .expect("a turn ended")
}

/// Leaves the task nothing of what Tokio lets it do before it has to give way, as after many
/// lines in a row.
async fn use_up_budget() {
    use tokio::task::coop::{consume_budget, has_budget_remaining};
    while has_budget_remaining() {
        consume_budget().await;
    }
}

#[tokio::test]
async fn an_answer_is_seen_by_a_task_that_has_to_give_way() {
    let mut rig = Rig::new(|setup| setup.wanted = Wanted::new(Some("b".into()), None, false));
    use_up_budget().await;
    rig.machine.connect();
    let id = rig.request("initialize")["id"].clone();
    rig.reply(&id, json!({ "protocolVersion": 1 }));
    let id = rig.request("session/new")["id"].clone();
    let models = json!({ "currentModelId": "a", "availableModels": [
        { "modelId": "a", "name": "A" }, { "modelId": "b", "name": "B" },
    ] });
    rig.reply(&id, json!({ "sessionId": "s1", "models": models }));
    let id = rig.request("session/set_model")["id"].clone();
    rig.reply(&id, json!({}));
    let id = rig.prompt("go");
    rig.update(json!({
        "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Row 60" },
    }));
    // Nothing follows this line: what is not seen now is never seen.
    rig.reply(&id, json!({ "stopReason": "end_turn" }));
    assert_eq!(turn_end(&rig.events()), (TurnStatus::Completed, None));
    assert!(!tokio::task::coop::has_budget_remaining());
}

fn options() -> Value {
    json!([
        { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
        { "optionId": "always", "name": "Always", "kind": "allow_always" },
        { "optionId": "no", "name": "Reject", "kind": "reject_once" },
    ])
}

fn execute(id: &str) -> Value {
    json!({
        "sessionUpdate": "tool_call", "toolCallId": id, "title": "ls -la", "kind": "execute",
        "status": "pending", "rawInput": { "command": "ls -la" },
    })
}

fn notices(events: &[AgentEvent]) -> Vec<String> {
    let said = events.iter().filter_map(|event| match event {
        AgentEvent::Item {
            body: ItemBody::Notice { text, .. },
            ..
        } => Some(text.clone()),
        _ => None,
    });
    said.collect()
}

#[test]
fn the_conversation_opens_in_the_agents_own_order() {
    let mut rig = Rig::new(|_| {});
    rig.machine.connect();
    let hello = rig.request("initialize");
    assert_eq!(hello["params"]["protocolVersion"], 1);
    assert_eq!(hello["params"]["clientCapabilities"]["terminal"], false);
    assert_eq!(hello["jsonrpc"], "2.0");
    assert!(!rig.machine.is_ready());
    rig.reply(&hello["id"], json!({ "protocolVersion": 1 }));
    let new = rig.request("session/new");
    assert!(
        new["params"]["cwd"]
            .as_str()
            .is_some_and(|cwd| std::path::Path::new(cwd).is_absolute())
    );
    assert_eq!(new["params"]["mcpServers"], json!([]));
    rig.reply(&new["id"], json!({ "sessionId": "s1" }));
    assert!(rig.machine.is_ready());
    assert_eq!(
        rig.events(),
        [AgentEvent::SessionReady {
            native_id: "s1".to_owned()
        }]
    );
    assert_eq!(rig.machine.deadline(), None, "nothing is awaited any more");
}

#[test]
fn a_session_the_agent_does_not_name_is_a_failure() {
    let mut rig = Rig::new(|_| {});
    rig.machine.connect();
    let id = rig.request("initialize")["id"].clone();
    rig.reply(&id, json!({ "protocolVersion": 1 }));
    let id = rig.request("session/new")["id"].clone();
    rig.reply(&id, json!({}));
    assert_eq!(
        rig.machine.failure(),
        Some(&Failure::from("agent did not say which session it opened"))
    );
}

#[test]
fn a_start_that_takes_too_long_fails_in_words() {
    let mut rig = Rig::new(|_| {});
    rig.machine.connect();
    assert!(rig.machine.deadline().is_some());
    rig.machine.expire();
    assert!(rig.machine.failure().is_none(), "not yet");
    rig.machine.start_by = Some(Instant::now() - Duration::from_secs(1));
    rig.machine.expire();
    let Some(Failure { message: text, .. }) = rig.machine.failure() else {
        panic!("{:?}", rig.machine.failure());
    };
    assert!(text.contains("did not start within 60 seconds"), "{text}");
}

#[test]
fn the_prompt_is_text_then_images_in_base64() {
    let mut rig = Rig::default();
    let prompt = Prompt {
        text: "look 🦀".to_owned(),
        images: vec![PromptImage {
            mime: "image/png".to_owned(),
            data: vec![0, 255, 7],
        }],
    };
    rig.machine.command(AgentCommand::Prompt(prompt));
    let sent = rig.request("session/prompt");
    assert_eq!(sent["params"]["sessionId"], "s1");
    assert_eq!(
        sent["params"]["prompt"],
        json!([
            { "type": "text", "text": "look 🦀" },
            { "type": "image", "mimeType": "image/png", "data": "AP8H" },
        ])
    );
}

#[test]
fn stop_reasons_decide_how_a_turn_ends() {
    let cases = [
        (
            json!({ "stopReason": "end_turn" }),
            TurnStatus::Completed,
            false,
            false,
        ),
        (
            json!({ "stopReason": "cancelled" }),
            TurnStatus::Interrupted,
            false,
            false,
        ),
        (
            json!({ "stopReason": "refusal" }),
            TurnStatus::Failed,
            true,
            false,
        ),
        (
            json!({ "stopReason": "max_tokens" }),
            TurnStatus::Completed,
            false,
            true,
        ),
        (
            json!({ "stopReason": "max_turn_requests" }),
            TurnStatus::Completed,
            false,
            true,
        ),
        (
            json!({ "stopReason": "something_new" }),
            TurnStatus::Completed,
            false,
            false,
        ),
        (json!({}), TurnStatus::Completed, false, false),
        (Value::Null, TurnStatus::Completed, false, false),
    ];
    for (reply, status, has_error, has_notice) in cases {
        let mut rig = Rig::default();
        let id = rig.prompt("go");
        rig.reply(&id, reply.clone());
        let events = rig.events();
        let (ended, error) = turn_end(&events);
        assert_eq!(
            (ended, error.is_some(), !notices(&events).is_empty()),
            (status, has_error, has_notice),
            "{reply}"
        );
        // The agent is free for the next prompt.
        let again = rig.prompt("again");
        assert_ne!(again, id);
    }
}

#[test]
fn errors_answering_a_prompt() {
    let long = "é".repeat(LONG);
    let cases: [(i64, &str, TurnStatus, &str); 4] = [
        (-32800, "Request cancelled", TurnStatus::Interrupted, ""),
        (
            -32000,
            "Please log in.",
            TurnStatus::Failed,
            "Please log in. Sign in to agent in a terminal",
        ),
        (
            -32603,
            "Boom",
            TurnStatus::Failed,
            "agent stopped with an error: Boom",
        ),
        (-32603, &long, TurnStatus::Failed, &"é".repeat(300)),
    ];
    for (code, message, status, expected) in cases {
        let mut rig = Rig::ready(json!({ "promptCapabilities": {} }), |_| {});
        let id = rig.prompt("go");
        rig.fail(&id, code, message);
        let (ended, error) = turn_end(&rig.events());
        assert_eq!(ended, status, "{code}");
        match (&error, expected) {
            (None, "") => {}
            (Some(error), expected) => {
                assert!(error.contains(expected), "{error}");
                assert!(error.chars().count() < 400, "cut");
            }
            (None, _) => panic!("no error for {code}"),
        }
    }
}

#[test]
fn an_error_after_a_stop_was_asked_for_is_a_stop() {
    let mut rig = Rig::default();
    let id = rig.prompt("go");
    rig.machine.command(AgentCommand::Interrupt);
    let cancel = rig.request("session/cancel");
    assert!(cancel.get("id").is_none(), "a notification");
    assert_eq!(cancel["params"]["sessionId"], "s1");
    rig.fail(&id, -32603, "Aborted");
    assert_eq!(turn_end(&rig.events()), (TurnStatus::Interrupted, None));
    assert!(rig.machine.deadline().is_none());
}

#[test]
fn a_second_stop_does_not_ask_the_agent_twice() {
    let mut rig = Rig::default();
    rig.prompt("go");
    for _ in 0..3 {
        rig.machine.command(AgentCommand::Interrupt);
    }
    let cancels = rig
        .sent()
        .iter()
        .filter(|frame| frame["method"] == "session/cancel")
        .count();
    assert_eq!(cancels, 1);
}

#[test]
fn an_agent_that_does_not_stop_in_time_fails_the_session_and_the_turn_ends_interrupted() {
    let mut rig = Rig::default();
    rig.prompt("go");
    rig.machine.command(AgentCommand::Interrupt);
    assert!(rig.machine.deadline().is_some());
    rig.machine.expire();
    assert!(
        rig.machine.failure().is_none(),
        "the grace period is not over"
    );
    rig.machine.turn.as_mut().unwrap().cancel_by = Some(Instant::now() - Duration::from_secs(1));
    rig.machine.expire();
    let Some(Failure { message: text, .. }) = rig.machine.failure().cloned() else {
        panic!("a failure");
    };
    assert!(text.contains("did not stop when asked"), "{text}");
    // The driver ends the process and reports what the machine says.
    rig.machine.end(Some(text.clone()));
    let events = rig.events();
    assert_eq!(turn_end(&events), (TurnStatus::Interrupted, None));
    assert_eq!(
        events.last(),
        Some(&AgentEvent::Exited { error: Some(text) })
    );
}

#[test]
fn stopping_before_anything_started_ends_the_held_prompts() {
    let mut rig = Rig::new(|_| {});
    rig.machine.connect();
    rig.machine.command(AgentCommand::Prompt(Prompt {
        text: "a".into(),
        images: vec![],
    }));
    rig.machine.command(AgentCommand::Prompt(Prompt {
        text: "b".into(),
        images: vec![],
    }));
    rig.machine.command(AgentCommand::Interrupt);
    let ended: Vec<_> = rig
        .events()
        .into_iter()
        .filter(|event| {
            matches!(
                event,
                AgentEvent::TurnEnded {
                    status: TurnStatus::Interrupted,
                    error: None,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(ended.len(), 2);
    assert!(
        rig.sent()
            .iter()
            .all(|frame| frame["method"] != "session/prompt")
    );
}

#[test]
fn the_process_dying_ends_what_is_open() {
    let mut rig = Rig::default();
    rig.prompt("go");
    rig.update(execute("t"));
    rig.ask(7, json!({ "toolCallId": "t" }), options());
    rig.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "par" } }));
    rig.events();
    rig.machine
        .end(Some("agent ended unexpectedly (exit status: 1)".to_owned()));
    let events = rig.events();
    let kinds: Vec<_> = events
        .iter()
        .map(|event| match event {
            AgentEvent::Item {
                body:
                    ItemBody::Assistant {
                        streaming: false, ..
                    },
                ..
            } => "closed text",
            AgentEvent::Item {
                body: ItemBody::Tool(call),
                ..
            } if call.status == ToolStatus::Cancelled => "cancelled tool",
            AgentEvent::RequestCancelled { .. } => "request cancelled",
            AgentEvent::TurnEnded {
                status: TurnStatus::Failed,
                error: Some(_),
                ..
            } => "failed turn",
            AgentEvent::Exited { error: Some(_) } => "exit",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "closed text",
            "cancelled tool",
            "request cancelled",
            "failed turn",
            "exit"
        ]
    );
}

#[test]
fn a_requested_end_is_not_a_failure() {
    let mut rig = Rig::default();
    rig.prompt("go");
    rig.machine.end(None);
    let events = rig.events();
    assert_eq!(turn_end(&events), (TurnStatus::Interrupted, None));
    assert_eq!(events.last(), Some(&AgentEvent::Exited { error: None }));
}

#[test]
fn nothing_is_news_outside_a_turn_or_from_another_session() {
    let mut rig = Rig::default();
    let chunk = json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "late" } });
    rig.update(chunk.clone());
    rig.update(
        json!({ "sessionUpdate": "plan", "entries": [{ "content": "x", "status": "pending" }] }),
    );
    rig.update(json!({ "sessionUpdate": "tool_call", "toolCallId": "t", "title": "x" }));
    assert!(rig.events().is_empty());
    rig.prompt("go");
    rig.feed(
        json!({ "method": "session/update", "params": { "sessionId": "other", "update": chunk } }),
    );
    rig.feed(json!({ "method": "session/update", "params": { "update": { "sessionUpdate": "nonsense" } } }));
    rig.feed(json!({ "method": "something/else", "params": {} }));
    assert!(rig.events().is_empty());
    rig.update(chunk);
    assert_eq!(rig.events().len(), 1);
}

#[test]
fn text_rows_follow_message_ids_and_channels() {
    let mut rig = Rig::default();
    rig.prompt("go");
    let chunk = |kind: &str, id: Option<&str>, text: &str| {
        let mut update =
            json!({ "sessionUpdate": kind, "content": { "type": "text", "text": text } });
        if let Some(id) = id {
            update["messageId"] = id.into();
        }
        update
    };
    rig.update(chunk("agent_message_chunk", Some("m1"), "Hel"));
    rig.update(chunk("agent_message_chunk", None, "lo"));
    rig.update(chunk("agent_message_chunk", Some("m1"), "!"));
    rig.update(chunk("agent_message_chunk", Some("m2"), "Next"));
    rig.update(chunk("agent_thought_chunk", Some("m2"), "Hmm"));
    rig.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "" } }));
    rig.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "image", "data": "x" } }));
    let events = rig.events();
    let appended: String = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Append { key, text } if key == "message:1" => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(appended, "lo!");
    let rows: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Item { key, body, .. } => Some((key.as_str(), body.clone())),
            _ => None,
        })
        .collect();
    let keys: Vec<_> = rows.iter().map(|(key, _)| *key).collect();
    assert_eq!(
        keys,
        [
            "message:1",
            "message:1",
            "message:2",
            "message:2",
            "thought:3",
            "thought:3",
            "message:4"
        ]
    );
    assert!(
        matches!(&rows[1].1, ItemBody::Assistant { text, streaming: false } if text == "Hello!")
    );
    assert!(matches!(&rows[6].1, ItemBody::Assistant { text, .. } if text == "[image]"));
}

#[test]
fn tool_calls_merge_what_each_update_carries() {
    let mut rig = Rig::default();
    rig.prompt("go");
    rig.update(execute("t1"));
    rig.update(
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress",
        "content": [{ "type": "content", "content": { "type": "text", "text": "a\n" } }] }),
    );
    rig.update(
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1",
        "content": [{ "type": "content", "content": { "type": "text", "text": "a\nb\n" } }] }),
    );
    rig.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed", "rawOutput": { "exit_code": 2 } }));
    // Unknown statuses and missing ids change nothing.
    rig.update(
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "exploded" }),
    );
    rig.update(json!({ "sessionUpdate": "tool_call_update", "status": "completed" }));
    let events = rig.events();
    let last = events
        .iter()
        .rev()
        .find_map(|event| match event {
            AgentEvent::Item {
                body: ItemBody::Tool(call),
                ..
            } => Some(call.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        (last.status, last.exit_code, last.output.as_str()),
        (ToolStatus::Failed, Some(2), "a\nb\n")
    );
    assert_eq!(
        (last.kind, last.title.as_str(), last.name.as_str()),
        (ToolKind::Command, "ls -la", "execute")
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Append { text, .. } if text == "b\n")),
        "growing output is a delta"
    );
}

#[test]
fn a_call_that_failed_because_of_the_stop_was_cancelled() {
    let mut rig = Rig::default();
    rig.prompt("go");
    rig.update(execute("t1"));
    rig.machine.command(AgentCommand::Interrupt);
    rig.update(
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed" }),
    );
    let status = rig.events().iter().rev().find_map(|event| match event {
        AgentEvent::Item {
            body: ItemBody::Tool(call),
            ..
        } => Some(call.status),
        _ => None,
    });
    assert_eq!(status, Some(ToolStatus::Cancelled));
}

#[test]
fn late_updates_change_rows_but_never_make_new_ones() {
    let mut rig = Rig::default();
    let id = rig.prompt("go");
    rig.update(execute("t1"));
    rig.reply(&id, json!({ "stopReason": "end_turn" }));
    let events = rig.events();
    let cancelled = events.iter().any(|event| matches!(event, AgentEvent::Item { body: ItemBody::Tool(call), .. } if call.status == ToolStatus::Cancelled));
    assert!(
        cancelled,
        "a call still running when the turn ends never will end"
    );
    rig.update(
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed" }),
    );
    assert_eq!(rig.events().len(), 1, "the row learns how it ended");
    rig.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "never-seen", "status": "completed" }));
    assert!(rig.events().is_empty());
}

#[test]
fn a_call_id_used_again_in_a_later_turn_is_a_new_row() {
    let mut rig = Rig::default();
    for _ in 0..2 {
        let id = rig.prompt("go");
        rig.update(execute("call_1"));
        rig.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "call_1", "status": "completed" }));
        rig.reply(&id, json!({ "stopReason": "end_turn" }));
    }
    let keys: std::collections::BTreeSet<_> = rig
        .events()
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Item {
                key,
                body: ItemBody::Tool(_),
                ..
            } => Some(key.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(keys.len(), 2);
}

#[test]
fn a_long_conversation_does_not_keep_every_call_it_ever_made() {
    let mut rig = Rig::default();
    for turn in 0..50 {
        let id = rig.prompt("go");
        rig.update(execute(&format!("call_{turn}")));
        rig.reply(&id, json!({ "stopReason": "end_turn" }));
    }
    assert!(rig.machine.tools.len() <= 3, "{}", rig.machine.tools.len());
}

#[test]
fn plans_are_one_row_per_turn() {
    let mut rig = Rig::default();
    let entries = |status: &str| json!([{ "content": "Do it\u{1b}[0m", "priority": "high", "status": status }, { "content": "  " }, { "status": "pending" }]);
    let id = rig.prompt("go");
    rig.update(json!({ "sessionUpdate": "plan", "entries": [] }));
    assert!(
        rig.events().is_empty(),
        "nothing to show, nothing shown before"
    );
    rig.update(json!({ "sessionUpdate": "plan", "entries": entries("in_progress") }));
    rig.update(json!({ "sessionUpdate": "plan", "entries": entries("completed") }));
    rig.update(json!({ "sessionUpdate": "plan", "entries": [] }));
    let events = rig.events();
    let todos: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Item {
                key,
                body: ItemBody::Todo { steps },
                ..
            } => Some((key.clone(), steps.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(todos.len(), 3);
    assert!(todos.iter().all(|(key, _)| key == "todo:1"));
    assert_eq!(
        todos[0].1,
        [PlanStep {
            text: "Do it".to_owned(),
            status: StepStatus::Active
        }]
    );
    assert_eq!(todos[1].1[0].status, StepStatus::Done);
    assert!(todos[2].1.is_empty(), "the agent emptied its list");
    rig.reply(&id, json!({}));
    rig.prompt("again");
    rig.update(json!({ "sessionUpdate": "plan", "entries": entries("pending") }));
    assert!(matches!(rig.events().last(), Some(AgentEvent::Item { key, .. }) if key == "todo:2"));
}

#[test]
fn commands_are_cleaned_and_told_once() {
    let mut rig = Rig::default();
    let list = json!({ "sessionUpdate": "available_commands_update", "availableCommands": [
        { "name": "/review", "description": "Review\u{1b}[1m", "input": { "hint": "branch" } },
        { "name": "two words" },
        { "name": "" },
        { "description": "no name" },
        { "name": "plugin:thing" },
    ]});
    rig.update(list.clone());
    rig.update(list);
    let events = rig.events();
    assert_eq!(events.len(), 1);
    let AgentEvent::Commands { commands } = &events[0] else {
        panic!("{events:?}");
    };
    let names: Vec<_> = commands
        .iter()
        .map(|command| command.name.as_str())
        .collect();
    assert_eq!(names, ["review", "plugin:thing"]);
    assert_eq!(
        (
            commands[0].description.as_str(),
            commands[0].argument_hint.as_str()
        ),
        ("Review", "branch")
    );
    assert_eq!(rig.machine.commands().map(<[_]>::len), Some(2));
}

#[test]
fn the_context_gauge_is_told_when_it_changes() {
    let mut rig = Rig::default();
    let usage = |used: u64, size: u64| json!({ "sessionUpdate": "usage_update", "used": used, "size": size });
    rig.update(usage(10, 200));
    rig.update(usage(10, 200));
    rig.update(usage(11, 0));
    rig.update(json!({ "sessionUpdate": "usage_update", "size": 5 }));
    assert_eq!(
        rig.events(),
        [
            AgentEvent::Context(ContextUsage {
                used: 10,
                window: Some(200),
                auto_compact_at: None,
            }),
            AgentEvent::Context(ContextUsage {
                used: 11,
                window: None,
                auto_compact_at: None,
            }),
        ]
    );
}

#[test]
fn a_retry_that_is_cleared_without_ever_being_set_changes_nothing() {
    let mut rig = Rig::default();
    rig.prompt("go");
    rig.update(
        json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/retry": null } }),
    );
    rig.update(json!({ "sessionUpdate": "session_info_update", "title": "A title" }));
    assert!(rig.events().is_empty());
    let long = "é".repeat(LONG);
    rig.update(json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/retry": { "attempt": 4, "error": { "message": long } } } }));
    let said = notices(&rig.events());
    assert!(
        said[0].contains("attempt 4")
            && said[0].contains(&"é".repeat(200))
            && !said[0].contains(&"é".repeat(201)),
        "{}",
        said[0]
    );
    rig.update(json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/retry": { "error": {} } } }));
    let said = notices(&rig.events());
    assert_eq!(said.len(), 1);
    assert!(
        said[0].contains("an unknown error") && said[0].contains("attempt 1"),
        "{}",
        said[0]
    );
}

mod permissions {
    use super::*;

    fn requests(events: &[AgentEvent]) -> Vec<(String, Option<String>, RequestBody)> {
        events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::Request { id, item_key, body } => {
                    Some((id.clone(), item_key.clone(), body.clone()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_request_shows_what_this_version_does_not_know() {
        let mut rig = Rig::default();
        rig.prompt("go");
        rig.events();
        let mut call = execute("t1");
        call["rawInput"]["additionalPermissions"] = json!({ "network": true });
        rig.ask(5, call, options());
        let asked = requests(&rig.events());
        let RequestBody::Approval { input, .. } = &asked[0].2 else {
            panic!("{asked:?}");
        };
        assert_eq!(input["additionalPermissions"], json!({ "network": true }));
    }

    #[test]
    fn a_request_names_its_call_and_waits_for_the_user() {
        let mut rig = Rig::default();
        rig.prompt("go");
        rig.update(execute("t1"));
        rig.events();
        rig.ask(5, json!({ "toolCallId": "t1" }), options());
        let asked = requests(&rig.events());
        assert_eq!(asked.len(), 1);
        let (id, key, body) = &asked[0];
        assert_eq!(key.as_deref(), Some("tool:1"));
        let RequestBody::Approval {
            tool,
            kind,
            title,
            can_allow_session,
            input,
            ..
        } = body
        else {
            panic!("{body:?}");
        };
        assert_eq!(
            (tool.as_str(), *kind, title.as_str(), *can_allow_session),
            ("execute", ToolKind::Command, "ls -la", true)
        );
        assert_eq!(input["command"], "ls -la");
        assert!(
            rig.answer_to(5).is_none(),
            "nothing is said before the user answers"
        );
        rig.machine.command(AgentCommand::Respond {
            request_id: id.clone(),
            answer: RequestAnswer::Allow {
                scope: AllowScope::Session,
            },
        });
        let answer = rig.answer_to(5).expect("an answer");
        assert_eq!(
            answer["result"]["outcome"],
            json!({ "outcome": "selected", "optionId": "always" })
        );
        // A second answer to the same request is not sent again.
        rig.machine.command(AgentCommand::Respond {
            request_id: id.clone(),
            answer: RequestAnswer::Allow {
                scope: AllowScope::Once,
            },
        });
        assert!(rig.sent().is_empty());
    }

    #[test]
    fn requests_are_answered_by_their_own_id_in_any_order() {
        let mut rig = Rig::default();
        rig.prompt("go");
        for (id, call) in [(10, "a"), (11, "b")] {
            rig.ask(id, execute(call), options());
        }
        let asked = requests(&rig.events());
        assert_eq!(asked.len(), 2);
        rig.machine.command(AgentCommand::Respond {
            request_id: asked[1].0.clone(),
            answer: RequestAnswer::Deny { feedback: None },
        });
        rig.machine.command(AgentCommand::Respond {
            request_id: asked[0].0.clone(),
            answer: RequestAnswer::Allow {
                scope: AllowScope::Once,
            },
        });
        let sent = rig.sent();
        let option = |id: i64| {
            sent.iter().find(|frame| frame["id"] == id).unwrap()["result"]["outcome"]["optionId"]
                .clone()
        };
        assert_eq!((option(11), option(10)), (json!("no"), json!("yes")));
        // Numbers and strings are both ids.
        rig.feed(json!({ "id": "perm-1", "method": "session/request_permission", "params": { "sessionId": "s1", "toolCall": execute("c"), "options": options() } }));
        assert_eq!(requests(&rig.events()).len(), 1);
        rig.machine.command(AgentCommand::Respond {
            request_id: "ask:3".to_owned(),
            answer: RequestAnswer::Allow {
                scope: AllowScope::Once,
            },
        });
        assert_eq!(rig.sent()[0]["id"], "perm-1");
    }

    #[test]
    fn full_access_and_accept_edits_pick_the_one_time_option_by_kind() {
        for (mode, kind, path_inside, automatic) in [
            (PermissionMode::FullAccess, "execute", true, true),
            (PermissionMode::AcceptEdits, "edit", true, true),
            (PermissionMode::AcceptEdits, "edit", false, false),
            (PermissionMode::AcceptEdits, "execute", true, false),
            (PermissionMode::Supervised, "read", true, false),
            (PermissionMode::Auto, "edit", true, false),
        ] {
            let mut rig = Rig::ready(json!({}), |setup| setup.mode = mode);
            rig.prompt("go");
            let place = if path_inside {
                rig.folder.path().join("a.txt")
            } else {
                "/etc/hosts".into()
            };
            let call = json!({ "toolCallId": "t", "kind": kind, "title": "x", "locations": [{ "path": place }] });
            rig.ask(9, call, options());
            let asked = requests(&rig.events());
            assert_eq!(asked.is_empty(), automatic, "{mode:?} {kind} {path_inside}");
            if automatic {
                let answer = rig.answer_to(9).expect("answered at once");
                assert_eq!(
                    answer["result"]["outcome"]["optionId"], "yes",
                    "never the lasting one"
                );
            }
        }
    }

    #[test]
    fn a_mode_never_approves_without_a_one_time_option() {
        let mut rig = Rig::ready(json!({}), |setup| setup.mode = PermissionMode::FullAccess);
        rig.prompt("go");
        let only_always = json!([{ "optionId": "x", "name": "Allow", "kind": "allow_always" }]);
        rig.ask(3, execute("t"), only_always);
        let asked = requests(&rig.events());
        assert_eq!(asked.len(), 1, "the user decides");
        assert!(rig.answer_to(3).is_none());

        // Yes, but only once: that is less than the agent has to offer.
        let RequestBody::Approval { reason, .. } = &asked[0].2 else {
            panic!("{:?}", asked[0]);
        };
        let reason = reason.as_deref().unwrap();
        assert!(
            reason.contains("“Allow”") && reason.contains("only once"),
            "{reason}"
        );
        rig.machine.command(AgentCommand::Respond {
            request_id: asked[0].0.clone(),
            answer: RequestAnswer::Allow {
                scope: AllowScope::Once,
            },
        });
        let answer = rig.answer_to(3).unwrap();
        assert_eq!(
            answer["result"]["outcome"],
            json!({ "outcome": "cancelled" })
        );
        assert!(notices(&rig.events())[0].contains("not allowed"));
    }

    #[test]
    fn a_question_between_two_turns_is_declined_at_once() {
        let mut rig = Rig::default();
        rig.ask(5, execute("t"), options());
        assert!(requests(&rig.events()).is_empty());
        let answer = rig.answer_to(5).unwrap();
        assert_eq!(
            answer["result"]["outcome"],
            json!({ "outcome": "cancelled" })
        );

        // What the mode allows needs nobody.
        let mut rig = Rig::ready(json!({}), |setup| setup.mode = PermissionMode::FullAccess);
        rig.ask(6, execute("t"), options());
        let answer = rig.answer_to(6).unwrap();
        assert_eq!(answer["result"]["outcome"]["optionId"], "yes");
    }

    #[test]
    fn plans_are_always_for_a_person() {
        let mut rig = Rig::ready(json!({}), |setup| setup.mode = PermissionMode::FullAccess);
        rig.prompt("go");
        rig.update(json!({ "sessionUpdate": "plan", "entries": [{ "content": "First", "status": "pending" }, { "content": "Second", "status": "pending" }] }));
        rig.events();
        rig.ask(
            4,
            json!({ "toolCallId": "m", "kind": "switch_mode", "title": "Ready to code?" }),
            options(),
        );
        let asked = requests(&rig.events());
        assert_eq!(
            asked[0].2,
            RequestBody::Plan {
                markdown: "1. First\n2. Second".to_owned()
            }
        );
        rig.machine.command(AgentCommand::Respond {
            request_id: asked[0].0.clone(),
            answer: RequestAnswer::ApprovePlan {
                mode: PermissionMode::AcceptEdits,
            },
        });
        assert_eq!(
            rig.answer_to(4).unwrap()["result"]["outcome"]["optionId"],
            "yes"
        );
        assert_eq!(rig.machine.mode, PermissionMode::AcceptEdits);
    }

    #[test]
    fn a_request_for_a_call_nobody_announced_still_says_what_it_is() {
        let mut rig = Rig::default();
        rig.prompt("go");
        rig.ask(
            2,
            json!({ "toolCallId": "new", "title": "Delete everything", "kind": "delete" }),
            options(),
        );
        let asked = requests(&rig.events());
        let RequestBody::Approval { title, kind, .. } = &asked[0].2 else {
            panic!("{:?}", asked[0]);
        };
        assert_eq!(
            (title.as_str(), *kind),
            ("Delete everything", ToolKind::Edit)
        );
        assert!(asked[0].1.is_some(), "it has a row now");
        // And a call without any id is still a question.
        rig.ask(3, json!({}), json!([]));
        assert_eq!(requests(&rig.events()).len(), 1);
    }

    #[test]
    fn a_request_without_options_cannot_be_allowed_by_anyone() {
        let mut rig = Rig::default();
        rig.prompt("go");
        rig.ask(
            2,
            execute("t"),
            json!([{ "optionId": "z", "kind": "future_kind" }]),
        );
        let asked = requests(&rig.events());
        let RequestBody::Approval {
            can_allow_session, ..
        } = &asked[0].2
        else {
            panic!("approval");
        };
        assert!(!can_allow_session);
        rig.machine.command(AgentCommand::Respond {
            request_id: asked[0].0.clone(),
            answer: RequestAnswer::Allow {
                scope: AllowScope::Once,
            },
        });
        assert_eq!(
            rig.answer_to(2).unwrap()["result"]["outcome"],
            json!({ "outcome": "cancelled" })
        );
    }

    #[test]
    fn stopping_cancels_every_open_request_and_refuses_new_ones() {
        let mut rig = Rig::default();
        let id = rig.prompt("go");
        rig.ask(2, execute("a"), options());
        rig.ask(3, execute("b"), options());
        rig.events();
        rig.machine.command(AgentCommand::Interrupt);
        let events = rig.events();
        let cancelled = events
            .iter()
            .filter(|event| matches!(event, AgentEvent::RequestCancelled { .. }))
            .count();
        assert_eq!(cancelled, 2);
        let sent = rig.sent();
        for id in [2, 3] {
            let answer = sent.iter().find(|frame| frame["id"] == id).unwrap();
            assert_eq!(
                answer["result"]["outcome"],
                json!({ "outcome": "cancelled" })
            );
        }
        rig.ask(4, execute("c"), options());
        assert!(requests(&rig.events()).is_empty());
        assert_eq!(
            rig.answer_to(4).unwrap()["result"]["outcome"],
            json!({ "outcome": "cancelled" })
        );
        rig.reply(&id, json!({ "stopReason": "cancelled" }));
        assert_eq!(turn_end(&rig.events()).0, TurnStatus::Interrupted);
    }

    #[test]
    fn a_turn_that_ends_cancels_what_is_still_asked() {
        let mut rig = Rig::default();
        let id = rig.prompt("go");
        rig.ask(2, execute("a"), options());
        rig.events();
        rig.reply(&id, json!({ "stopReason": "end_turn" }));
        let events = rig.events();
        assert!(
            matches!(events[0], AgentEvent::Item { .. }),
            "the tool row first: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, AgentEvent::RequestCancelled { .. }))
        );
        let cancel = events
            .iter()
            .position(|event| matches!(event, AgentEvent::RequestCancelled { .. }))
            .unwrap();
        let ended = events
            .iter()
            .position(|event| matches!(event, AgentEvent::TurnEnded { .. }))
            .unwrap();
        assert!(cancel < ended);
        assert_eq!(
            rig.answer_to(2).unwrap()["result"]["outcome"],
            json!({ "outcome": "cancelled" })
        );
    }
}

mod opening {
    use super::*;

    fn capabilities(load: bool, resume: bool) -> Value {
        let mut value = json!({ "loadSession": load, "mcpCapabilities": { "http": true } });
        if resume {
            value["sessionCapabilities"] = json!({ "resume": {} });
        }
        value
    }

    fn resuming(load: bool, resume: bool) -> Rig {
        let mut rig = Rig::new(|setup| setup.resume = Some("old".to_owned()));
        rig.machine.connect();
        let id = rig.request("initialize")["id"].clone();
        rig.reply(
            &id,
            json!({ "protocolVersion": 1, "agentCapabilities": capabilities(load, resume) }),
        );
        rig
    }

    #[test]
    fn resume_is_preferred_and_load_replays_are_dropped() {
        let mut rig = resuming(true, true);
        let call = rig.request("session/resume");
        assert_eq!(call["params"]["sessionId"], "old");
        rig.reply(&call["id"], json!({}));
        assert_eq!(
            rig.events(),
            [AgentEvent::SessionReady {
                native_id: "old".to_owned()
            }]
        );

        let mut rig = resuming(true, false);
        let call = rig.request("session/load");
        assert!(!rig.machine.is_ready(), "not before the replay is over");
        for update in [
            json!({ "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "old question" } }),
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "old answer" } }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "old", "title": "Earlier", "kind": "execute" }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "old", "status": "completed" }),
            json!({ "sessionUpdate": "plan", "entries": [{ "content": "x", "status": "completed" }] }),
        ] {
            rig.feed(json!({ "method": "session/update", "params": { "sessionId": "old", "update": update } }));
        }
        rig.reply(&call["id"], json!({}));
        assert_eq!(
            rig.events(),
            [AgentEvent::SessionReady {
                native_id: "old".to_owned()
            }]
        );
        // The call id of the replay is free to be used again.
        rig.prompt("go");
        rig.feed(json!({ "method": "session/update", "params": { "sessionId": "old", "update": execute("old") } }));
        assert_eq!(rig.events().len(), 1);
    }

    #[test]
    fn a_prompt_sent_during_the_replay_waits_for_it() {
        let mut rig = resuming(true, false);
        let call = rig.request("session/load");
        rig.machine.command(AgentCommand::Prompt(Prompt {
            text: "hi".into(),
            images: vec![],
        }));
        assert!(
            rig.sent()
                .iter()
                .all(|frame| frame["method"] != "session/prompt")
        );
        rig.reply(&call["id"], json!({}));
        assert_eq!(rig.request("session/prompt")["params"]["sessionId"], "old");
    }

    /// The start failed, and nothing pretends to be the conversation that was asked for.
    fn gave_up(rig: &mut Rig, why: &str) {
        let error = rig.machine.failure().map(|error| error.message.clone());
        let error = error.expect("a reason");
        assert!(error.contains(why), "{error}");
        assert!(!rig.machine.is_ready());
        assert!(
            rig.sent()
                .iter()
                .all(|frame| frame["method"] != "session/new")
        );
        assert!(
            rig.events()
                .iter()
                .all(|event| !matches!(event, AgentEvent::SessionReady { .. }))
        );
    }

    #[test]
    fn a_session_the_agent_forgot_is_not_replaced_in_silence() {
        for (load, resume, method) in [
            (true, true, "session/resume"),
            (true, false, "session/load"),
        ] {
            let mut rig = resuming(load, resume);
            let call = rig.request(method);
            rig.fail(&call["id"], -32002, "Session not found");
            gave_up(
                &mut rig,
                "reopen the earlier conversation: Session not found",
            );
        }
    }

    #[test]
    fn only_a_missing_session_counts_as_lost() {
        let details = |text: &str| json!({ "details": text });
        let cases = [
            (-32002, "Resource not found", Value::Null, true),
            // OpenCode 2.6.7 and Gemini CLI 0.74.1.
            (
                -32602,
                "Invalid params: session not found: ses_1",
                json!({ "sessionId": "ses_1" }),
                true,
            ),
            (
                -32603,
                "Internal error",
                details("Invalid session identifier \"x\".\n  Searched for sessions in /x."),
                true,
            ),
            (
                -32603,
                "Internal error",
                details("No previous sessions found for this project."),
                true,
            ),
            (-32603, "Internal error", Value::Null, false),
            (
                -32603,
                "Internal error",
                details("ENOSPC: no space left"),
                false,
            ),
            (-32000, "Sign in first", Value::Null, false),
            (-32602, "Model not found", Value::Null, false),
        ];
        for (code, message, data, lost) in cases {
            let mut rig = resuming(true, false);
            let call = rig.request("session/load");
            let error = json!({ "code": code, "message": message, "data": data });
            rig.feed(json!({ "jsonrpc": "2.0", "id": call["id"], "error": error }));
            let events = rig.events();
            let told = events.contains(&AgentEvent::ConversationLost);
            assert_eq!(told, lost, "{message} {data}");
            // Whoever has to sign in did not hear about the conversation.
            let refused = events.contains(&AgentEvent::ConversationRefused);
            assert_eq!(refused, !lost && code != -32000, "{message} {data}");
            let failure = rig.machine.failure().expect("a reason").message.clone();
            if let Some(details) = data["details"].as_str() {
                assert!(failure.contains(details), "{failure}");
            }
        }
    }

    #[test]
    fn an_agent_that_cannot_reopen_anything_says_so() {
        let mut rig = resuming(false, false);
        assert_eq!(rig.events(), [AgentEvent::ConversationLost]);
        gave_up(&mut rig, "cannot reopen earlier conversations");
    }

    #[test]
    fn a_forked_thread_never_reopens_the_original() {
        let mut rig = Rig::new(|setup| {
            setup.resume = Some("old".to_owned());
            setup.fork = true;
        });
        rig.machine.connect();
        let id = rig.request("initialize")["id"].clone();
        let capabilities = capabilities(true, true);
        rig.reply(
            &id,
            json!({ "protocolVersion": 1, "agentCapabilities": capabilities }),
        );
        rig.collect();
        assert!(
            rig.backlog
                .iter()
                .all(|frame| frame["method"] != "session/resume")
        );
        gave_up(&mut rig, "cannot branch");
    }

    #[test]
    fn signing_in_is_asked_for_in_words_and_ends_the_start() {
        let mut rig = Rig::new(|_| {});
        rig.machine.connect();
        let id = rig.request("initialize")["id"].clone();
        let auth = json!([{ "id": "key", "name": "API key", "description": "Set GEMINI_API_KEY" }]);
        rig.reply(&id, json!({ "protocolVersion": 1, "authMethods": auth }));
        let id = rig.request("session/new")["id"].clone();
        rig.fail(&id, -32000, "Key is missing.");
        let Some(Failure { message: hint, .. }) = rig.machine.failure() else {
            panic!("{:?}", rig.machine.failure());
        };
        assert!(
            hint.starts_with("Key is missing. To sign in")
                && hint.contains("API key (Set GEMINI_API_KEY)"),
            "{hint}"
        );
    }

    #[test]
    fn an_initialize_that_fails_is_told_with_the_agents_words() {
        let mut rig = Rig::new(|_| {});
        rig.machine.connect();
        let id = rig.request("initialize")["id"].clone();
        rig.fail(&id, -32603, &"é".repeat(LONG));
        let Some(Failure { message: text, .. }) = rig.machine.failure() else {
            panic!("a failure");
        };
        assert!(
            text.starts_with("agent could not start: ééé") && text.chars().count() < 340,
            "{}",
            text.chars().count()
        );
    }

    #[test]
    fn the_agent_asking_for_what_was_never_offered_is_refused() {
        let mut rig = Rig::default();
        rig.feed(
            json!({ "id": 40, "method": "fs/read_text_file", "params": { "path": "/etc/passwd" } }),
        );
        rig.feed(json!({ "id": "x", "method": "terminal/create", "params": {} }));
        let sent = rig.sent();
        assert_eq!(sent.len(), 2);
        assert!(sent.iter().all(|frame| frame["error"]["code"] == -32601));
    }

    #[test]
    fn servers_of_the_settings_come_along_and_those_out_of_reach_are_named() {
        let tools = Tooling {
            servers: vec![
                ServerSpec {
                    name: "docs".into(),
                    how: Reach::Program {
                        command: "/opt/docs".into(),
                        args: vec!["--x".into()],
                        env: [("KEY".to_owned(), "tok".to_owned())].into(),
                    },
                },
                ServerSpec {
                    name: "web".into(),
                    how: Reach::Http {
                        url: "https://example.com".into(),
                        headers: Default::default(),
                    },
                },
            ],
            ..Tooling::default()
        };
        for (http, count) in [(true, 2), (false, 1)] {
            let mut rig = Rig::new(|setup| setup.tools = tools.clone());
            rig.machine.connect();
            let id = rig.request("initialize")["id"].clone();
            let can = json!({ "mcpCapabilities": { "http": http } });
            rig.reply(
                &id,
                json!({ "protocolVersion": 1, "agentCapabilities": can }),
            );
            let servers = rig.request("session/new")["params"]["mcpServers"].clone();
            assert_eq!(servers.as_array().unwrap().len(), count);
            assert_eq!(servers[0]["command"], "/opt/docs");
            let told = format!("{:?}", rig.machine.take());
            assert_eq!(told.contains("It starts without web"), !http, "{told}");
            assert!(!told.contains("tok"));
        }
    }

    #[test]
    fn mcp_servers_carry_the_token_only_to_agents_that_take_http() {
        let endpoint = McpEndpoint {
            url: "http://127.0.0.1:1/mcp".to_owned(),
            bearer: "tok".to_owned(),
        };
        let mut rig = Rig::new(|setup| setup.mcp = Some(endpoint.clone()));
        rig.machine.connect();
        let id = rig.request("initialize")["id"].clone();
        rig.reply(
            &id,
            json!({ "protocolVersion": 1, "agentCapabilities": capabilities(false, false) }),
        );
        let servers = rig.request("session/new")["params"]["mcpServers"].clone();
        assert_eq!(servers[0]["type"], "http");
        assert_eq!(
            servers[0]["headers"][0],
            json!({ "name": "Authorization", "value": "Bearer tok" })
        );
        assert!(
            !format!("{:?}", rig.machine.take()).contains("tok"),
            "the token is in no event"
        );
    }
}

mod settings_flow {
    use super::*;

    fn options(model: &str) -> Value {
        json!([
            { "id": "model", "category": "model", "type": "select", "currentValue": model,
              "options": [{ "value": "a", "name": "A" }, { "value": "b", "name": "B" }] },
        ])
    }

    #[test]
    fn a_wish_is_sent_before_the_first_prompt_and_not_again() {
        let mut rig = Rig::new(|setup| setup.wanted = Wanted::new(Some("b".into()), None, false));
        rig.machine.connect();
        let id = rig.request("initialize")["id"].clone();
        rig.reply(&id, json!({ "protocolVersion": 1 }));
        let id = rig.request("session/new")["id"].clone();
        rig.reply(
            &id,
            json!({ "sessionId": "s1", "configOptions": options("a") }),
        );
        rig.machine.command(AgentCommand::Prompt(Prompt {
            text: "hi".into(),
            images: vec![],
        }));
        let set = rig.request("session/set_config_option");
        assert_eq!(
            set["params"],
            json!({ "sessionId": "s1", "configId": "model", "value": "b" })
        );
        assert!(
            rig.sent()
                .iter()
                .all(|frame| frame["method"] != "session/prompt"),
            "after the change"
        );
        // An agent that ignores the change and keeps its model is not asked again.
        rig.reply(&set["id"], json!({ "configOptions": options("a") }));
        let prompt = rig.request("session/prompt");
        assert_eq!(prompt["params"]["sessionId"], "s1");
        let models = rig
            .events()
            .into_iter()
            .filter(|event| matches!(event, AgentEvent::Models { .. }))
            .count();
        assert_eq!(models, 1, "nothing changed in what is shown");
    }

    #[test]
    fn a_refused_change_is_a_warning_and_prompts_go_on() {
        let mut rig = Rig::new(|setup| setup.wanted = Wanted::new(Some("b".into()), None, false));
        rig.machine.connect();
        let id = rig.request("initialize")["id"].clone();
        rig.reply(&id, json!({ "protocolVersion": 1 }));
        let id = rig.request("session/new")["id"].clone();
        rig.reply(
            &id,
            json!({ "sessionId": "s1", "configOptions": options("a") }),
        );
        let set = rig.request("session/set_config_option");
        rig.fail(&set["id"], -32602, "No such model");
        let said = notices(&rig.events());
        assert_eq!(said, ["agent did not accept the model b: No such model"]);
        rig.machine.command(AgentCommand::Prompt(Prompt {
            text: "hi".into(),
            images: vec![],
        }));
        rig.request("session/prompt");
    }

    #[test]
    fn options_the_agent_pushes_are_shown_and_modes_are_remembered() {
        let mut rig = Rig::default();
        rig.update(
            json!({ "sessionUpdate": "config_option_update", "configOptions": options("b") }),
        );
        let events = rig.events();
        assert!(
            matches!(&events[..], [AgentEvent::Models { current: Some(current), .. }] if current == "b"),
            "{events:?}"
        );
        rig.update(json!({ "sessionUpdate": "config_option_update", "configOptions": "nonsense" }));
        rig.update(json!({ "sessionUpdate": "current_mode_update", "currentModeId": "plan" }));
        assert!(rig.events().is_empty());
        // The turn reports the model in use.
        let id = rig.prompt("go");
        rig.reply(&id, json!({}));
        assert!(
            matches!(rig.events().last(), Some(AgentEvent::TurnEnded { model: Some(model), .. }) if model == "b")
        );
    }

    #[test]
    fn a_change_asked_for_during_a_turn_waits_for_the_next_prompt() {
        let mut rig = Rig::default();
        rig.update(
            json!({ "sessionUpdate": "config_option_update", "configOptions": options("a") }),
        );
        let id = rig.prompt("go");
        rig.machine.command(AgentCommand::Configure {
            model: Some("b".to_owned()),
            effort: None,
            tuning: Default::default(),
            mode: PermissionMode::Supervised,
            plan: false,
        });
        assert!(
            rig.sent()
                .iter()
                .all(|frame| frame["method"] != "session/set_config_option")
        );
        rig.machine.command(AgentCommand::Prompt(Prompt {
            text: "next".into(),
            images: vec![],
        }));
        rig.reply(&id, json!({}));
        let set = rig.request("session/set_config_option");
        assert_eq!(set["params"]["value"], "b");
        assert!(
            rig.sent()
                .iter()
                .all(|frame| frame["method"] != "session/prompt")
        );
        rig.reply(&set["id"], json!({}));
        rig.request("session/prompt");
    }
}

#[test]
fn shutting_down_closes_the_session_when_the_agent_can_and_stops_the_turn_when_not() {
    let mut rig = Rig::ready(json!({ "sessionCapabilities": { "close": {} } }), |_| {});
    rig.machine.command(AgentCommand::Shutdown);
    assert_eq!(rig.request("session/close")["params"]["sessionId"], "s1");

    let mut rig = Rig::default();
    rig.prompt("go");
    rig.machine.command(AgentCommand::Shutdown);
    assert_eq!(rig.request("session/cancel")["params"]["sessionId"], "s1");

    let mut rig = Rig::default();
    rig.machine.command(AgentCommand::Shutdown);
    assert!(rig.sent().is_empty(), "nothing to close or stop");
}

#[test]
fn a_prompt_after_a_failure_is_never_sent() {
    let mut rig = Rig::new(|_| {});
    rig.machine.connect();
    let id = rig.request("initialize")["id"].clone();
    rig.reply(&id, json!({ "protocolVersion": 7 }));
    assert!(rig.machine.failure().is_some());
    rig.machine.command(AgentCommand::Prompt(Prompt {
        text: "hi".into(),
        images: vec![],
    }));
    rig.machine.end(Some("ignored".to_owned()));
    let events = rig.events();
    let (status, error) = turn_end(&events);
    assert_eq!(status, TurnStatus::Failed);
    assert!(
        error.is_some_and(|error| error.contains("version 7")),
        "the failure text wins"
    );
    assert!(
        rig.sent()
            .iter()
            .all(|frame| frame["method"] != "session/prompt")
    );
}

/// What happens to a wish to plan before anything is written.
mod planning {
    use super::*;

    /// A session of an agent with these modes, `build` being the one it starts in.
    fn planning(mode: PermissionMode, modes: &[&str]) -> Rig {
        let mut rig = Rig::new(|setup| {
            setup.mode = mode;
            setup.wanted.plan = true;
        });
        rig.machine.connect();
        let id = rig.request("initialize")["id"].clone();
        rig.reply(&id, json!({ "protocolVersion": 1 }));
        let id = rig.request("session/new")["id"].clone();
        let modes: Vec<Value> = modes.iter().map(|id| json!({ "id": id })).collect();
        rig.reply(
            &id,
            json!({ "sessionId": "s1", "modes": { "currentModeId": "build", "availableModes": modes } }),
        );
        rig.events();
        rig
    }

    fn in_plan(mode: PermissionMode) -> Rig {
        let mut rig = planning(mode, &["build", "plan"]);
        let set = rig.request("session/set_mode");
        assert_eq!(set["params"]["modeId"], "plan");
        rig.reply(&set["id"], json!({}));
        rig
    }

    fn say(rig: &mut Rig, text: &str) {
        rig.machine.command(AgentCommand::Prompt(Prompt {
            text: text.to_owned(),
            images: vec![],
        }));
    }

    fn configure(rig: &mut Rig, plan: bool) {
        rig.machine.command(AgentCommand::Configure {
            model: None,
            effort: None,
            tuning: Default::default(),
            mode: PermissionMode::FullAccess,
            plan,
        });
    }

    fn call(rig: &Rig, kind: &str) -> Value {
        let path = rig.folder.path().join("a.txt");
        json!({ "toolCallId": kind, "kind": kind, "title": "x", "locations": [{ "path": path }] })
    }

    fn options() -> Value {
        json!([{ "optionId": "yes", "kind": "allow_once" }, { "optionId": "no", "kind": "reject_once" }])
    }

    fn asked(rig: &mut Rig) -> Vec<String> {
        let events = rig.events();
        let ids = events.iter().filter_map(|event| match event {
            AgentEvent::Request { id, .. } => Some(id.clone()),
            _ => None,
        });
        ids.collect()
    }

    fn refusal(rig: &mut Rig) -> String {
        let events = rig.events();
        let failure = events.iter().find_map(|event| match event {
            AgentEvent::TurnEnded { status, error, .. } => {
                assert_eq!(*status, TurnStatus::Failed);
                error.clone()
            }
            _ => None,
        });
        let failure = failure.expect("the turn failed");
        assert_eq!(failure.class, FailureClass::NoPlanMode);
        let sent = rig.sent();
        let is_prompt = |frame: &Value| frame["method"] == "session/prompt";
        assert!(!sent.iter().any(is_prompt), "{sent:?}");
        failure.message
    }

    #[test]
    fn full_access_waits_for_the_approval_of_the_plan() {
        for mode in [PermissionMode::FullAccess, PermissionMode::AcceptEdits] {
            let mut rig = in_plan(mode);
            rig.prompt("go");
            rig.ask(1, call(&rig, "read"), options());
            assert!(rig.answer_to(1).is_some(), "looking around is fine");
            rig.ask(2, call(&rig, "edit"), options());
            assert!(rig.answer_to(2).is_none(), "{mode:?}");
            assert_eq!(asked(&mut rig).len(), 1);

            // The agent says it left the planning mode, which nobody approved.
            rig.update(json!({ "sessionUpdate": "current_mode_update", "currentModeId": "build" }));
            rig.ask(3, call(&rig, "delete"), options());
            assert_eq!(asked(&mut rig).len(), 1, "{mode:?}");

            rig.ask(4, call(&rig, "switch_mode"), options());
            let request_id = asked(&mut rig).remove(0);
            let answer = RequestAnswer::ApprovePlan { mode };
            rig.machine
                .command(AgentCommand::Respond { request_id, answer });
            rig.ask(5, call(&rig, "move"), options());
            assert!(
                rig.answer_to(5).is_some(),
                "the plan was approved: {mode:?}"
            );
        }
    }

    #[test]
    fn a_rejected_plan_keeps_the_limit() {
        let mut rig = in_plan(PermissionMode::FullAccess);
        rig.prompt("go");
        rig.ask(1, call(&rig, "switch_mode"), options());
        let request_id = asked(&mut rig).remove(0);
        let feedback = "no".to_owned();
        let answer = RequestAnswer::RejectPlan { feedback };
        rig.machine
            .command(AgentCommand::Respond { request_id, answer });
        rig.ask(2, call(&rig, "edit"), options());
        assert_eq!(asked(&mut rig).len(), 1);
    }

    #[test]
    fn a_second_plan_after_an_approved_one_is_a_plan_again() {
        let mut rig = in_plan(PermissionMode::FullAccess);
        let turn = rig.prompt("go");
        rig.ask(1, call(&rig, "switch_mode"), options());
        let request_id = asked(&mut rig).remove(0);
        let mode = PermissionMode::FullAccess;
        let answer = RequestAnswer::ApprovePlan { mode };
        rig.machine
            .command(AgentCommand::Respond { request_id, answer });
        rig.update(json!({ "sessionUpdate": "current_mode_update", "currentModeId": "build" }));
        rig.reply(&turn, json!({ "stopReason": "end_turn" }));
        rig.sent();

        configure(&mut rig, true);
        let set = rig.request("session/set_mode");
        assert_eq!(set["params"]["modeId"], "plan");
        rig.reply(&set["id"], json!({}));
        rig.prompt("again");
        rig.events();
        rig.ask(2, call(&rig, "edit"), options());
        assert_eq!(asked(&mut rig).len(), 1);
    }

    #[test]
    fn an_agent_without_a_planning_mode_gets_nothing() {
        let mut rig = planning(PermissionMode::FullAccess, &["build"]);
        say(&mut rig, "go");
        let told = refusal(&mut rig);
        assert!(told.contains("has no planning mode"), "{told}");
        // The same without any mode at all, and for a session that had started without a plan.
        let mut rig = Rig::default();
        configure(&mut rig, true);
        say(&mut rig, "go");
        assert!(refusal(&mut rig).contains("has no planning mode"));
        // Without the wish the session goes on.
        configure(&mut rig, false);
        rig.prompt("go");
    }

    #[test]
    fn an_agent_that_does_not_enter_its_planning_mode_gets_nothing_until_it_does() {
        let mut rig = planning(PermissionMode::FullAccess, &["build", "plan"]);
        say(&mut rig, "go");
        let set = rig.request("session/set_mode");
        rig.fail(&set["id"], -32603, "Busy");
        let told = refusal(&mut rig);
        assert!(told.contains("did not enter its planning mode"), "{told}");

        say(&mut rig, "again");
        let set = rig.request("session/set_mode");
        rig.reply(&set["id"], json!({}));
        rig.request("session/prompt");
    }

    #[test]
    fn an_agent_that_left_its_planning_mode_is_put_back_before_the_next_prompt() {
        let mut rig = in_plan(PermissionMode::FullAccess);
        let turn = rig.prompt("go");
        rig.reply(&turn, json!({ "stopReason": "end_turn" }));
        rig.update(json!({ "sessionUpdate": "current_mode_update", "currentModeId": "build" }));
        say(&mut rig, "next");
        let set = rig.request("session/set_mode");
        assert_eq!(set["params"]["modeId"], "plan");
        assert!(rig.sent().is_empty(), "not before it plans");
        rig.reply(&set["id"], json!({}));
        rig.request("session/prompt");
    }
}

//! The endpoint end to end: JSON-RPC in, real threads and a scripted agent behind it.

use super::{
    INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, MODERN, UNSUPPORTED_VERSION, handle,
};
use crate::api::harness::World;
use rustycrew_proto::rpc::ThreadPatch;
use rustycrew_proto::*;
use serde_json::{Value, json};
use std::time::Duration;

#[test]
fn a_text_of_its_own_is_what_the_model_reads() {
    let answer = |text: Option<&str>, picture: Option<&str>| {
        super::Answer {
            value: json!({ "url": "u" }),
            text: text.map(str::to_owned),
            picture: picture.map(str::to_owned),
        }
        .into_result()
    };
    // Claude Code would show the structured content and drop this text.
    let said = answer(Some("the page"), Some("jpeg"));
    assert!(said.get("structuredContent").is_none(), "{said}");
    assert_eq!(said["content"][0]["text"], "the page");
    assert_eq!(said["content"][1]["data"], "jpeg");

    let data = answer(None, None);
    assert_eq!(data["structuredContent"], json!({ "url": "u" }));
    assert_eq!(data["content"][0]["text"], r#"{"url":"u"}"#);
}

fn request(id: u32, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

async fn rpc(world: &World, me: &ThreadId, body: Value) -> Value {
    handle(world.app.clone(), me.clone(), body)
        .await
        .expect("a request is answered")
}

/// The result of a successful `tools/call`, parsed.
async fn tool(world: &World, me: &ThreadId, name: &str, arguments: Value) -> Value {
    let reply = tool_reply(world, me, name, arguments).await;
    assert_eq!(reply["isError"], false, "{name}: {reply}");
    reply["structuredContent"].clone()
}

/// The text of a tool that failed.
async fn tool_error(world: &World, me: &ThreadId, name: &str, arguments: Value) -> String {
    let reply = tool_reply(world, me, name, arguments).await;
    assert_eq!(reply["isError"], true, "{name} should have failed: {reply}");
    reply["content"][0]["text"]
        .as_str()
        .expect("an error says why")
        .to_owned()
}

async fn tool_reply(world: &World, me: &ThreadId, name: &str, arguments: Value) -> Value {
    let body = request(
        1,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    );
    let reply = rpc(world, me, body).await;
    assert!(reply.get("error").is_none(), "{reply}");
    reply["result"].clone()
}

async fn caller(world: &World, mode: PermissionMode) -> ThreadId {
    world.thread(mode, None).await.id
}

/// A thread in the store that never runs, as a child of `parent` when one is given.
async fn seeded(
    world: &World,
    id: &str,
    parent: Option<&str>,
    status: ThreadStatus,
    mode: PermissionMode,
) -> Thread {
    let mut thread = super::fixtures::thread(id, parent, status, mode);
    thread.project_id = world.project.id.clone();
    thread.workspace.path = world.project.path.clone();
    world.app.store.thread_save(&thread).await.unwrap();
    thread
}

#[tokio::test]
async fn initialize_picks_a_revision_both_sides_know() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    for (asked, answered) in [
        ("2024-11-05", "2024-11-05"),
        ("2025-03-26", "2025-03-26"),
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        ("2099-01-01", "2025-11-25"),
        ("nonsense", "2025-11-25"),
    ] {
        let reply = rpc(
            &world,
            &me,
            request(3, "initialize", json!({ "protocolVersion": asked })),
        )
        .await;
        assert_eq!(reply["id"], 3);
        assert_eq!(reply["result"]["protocolVersion"], answered, "{asked}");
        assert_eq!(reply["result"]["serverInfo"]["name"], "rustycrew");
        assert_eq!(
            reply["result"]["capabilities"]["tools"]["listChanged"],
            false
        );
        let instructions = reply["result"]["instructions"].as_str().unwrap();
        assert!(instructions.contains("crew_overview"));
        assert!(instructions.contains("![caption](path/to/file.png)"));
    }
    // No parameters at all is still a handshake.
    let bare = rpc(
        &world,
        &me,
        json!({ "jsonrpc": "2.0", "id": "x", "method": "initialize" }),
    )
    .await;
    assert_eq!(bare["id"], "x");
    assert_eq!(bare["result"]["protocolVersion"], "2025-11-25");
}

#[tokio::test]
async fn a_request_without_a_handshake_is_served_in_the_newest_revision() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let meta = json!({ "io.modelcontextprotocol/protocolVersion": MODERN });
    let reply = rpc(
        &world,
        &me,
        request(1, "tools/list", json!({ "_meta": meta })),
    )
    .await;
    assert_eq!(reply["result"]["resultType"], "complete");
    assert_eq!(
        reply["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "rustycrew"
    );
    assert_eq!(reply["result"]["tools"].as_array().unwrap().len(), 24);
    // Without the version the result stays plain.
    let plain = rpc(&world, &me, request(2, "tools/list", json!({}))).await;
    assert!(plain["result"].get("resultType").is_none());
    let discover = rpc(&world, &me, request(3, "server/discover", json!({}))).await;
    assert_eq!(discover["result"]["supportedVersions"][0], MODERN);
    assert!(discover["result"]["capabilities"]["tools"].is_object());
}

#[tokio::test]
async fn an_unknown_revision_is_refused_and_the_known_ones_listed() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    for asked in [json!("2031-01-01"), json!(20260728), json!(null)] {
        let meta = json!({ "io.modelcontextprotocol/protocolVersion": asked });
        let reply = rpc(
            &world,
            &me,
            request(9, "tools/list", json!({ "_meta": meta })),
        )
        .await;
        assert_eq!(reply["id"], 9);
        assert_eq!(reply["error"]["code"], UNSUPPORTED_VERSION, "{asked}");
        assert_eq!(reply["error"]["data"]["requested"], asked);
        assert_eq!(reply["error"]["data"]["supported"][0], MODERN);
    }
}

#[tokio::test]
async fn notifications_get_no_answer_and_odd_messages_a_clear_error() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let ask = |body: Value| handle(world.app.clone(), me.clone(), body);
    assert!(
        ask(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await
            .is_none()
    );
    assert!(
        ask(json!({ "jsonrpc": "2.0", "method": "no/such/thing" }))
            .await
            .is_none()
    );
    // A reply to a request we never made is not a request.
    assert!(
        ask(json!({ "jsonrpc": "2.0", "id": 1, "result": {} }))
            .await
            .is_none()
    );
    let ping = ask(request(4, "ping", json!({}))).await.unwrap();
    assert_eq!(ping["result"], json!({}));
    let unknown = ask(request(5, "resources/list", json!({}))).await.unwrap();
    assert_eq!(
        (unknown["id"].clone(), unknown["error"]["code"].clone()),
        (json!(5), json!(METHOD_NOT_FOUND))
    );
    let no_method = ask(json!({ "jsonrpc": "2.0", "id": 6 })).await.unwrap();
    assert_eq!(no_method["error"]["code"], INVALID_REQUEST);
    assert_eq!(
        ask(json!(42)).await.unwrap()["error"]["code"],
        INVALID_REQUEST
    );
    assert_eq!(
        ask(json!([])).await.unwrap()["error"]["code"],
        INVALID_REQUEST
    );
    let batch = ask(json!([
        request(1, "ping", json!({})),
        { "jsonrpc": "2.0", "method": "notifications/initialized" },
        request(2, "no/such", json!({})),
    ]))
    .await
    .unwrap();
    let replies = batch.as_array().unwrap();
    assert_eq!(replies.len(), 2);
    assert_eq!(
        (
            replies[0]["id"].clone(),
            replies[1]["error"]["code"].clone()
        ),
        (json!(1), json!(METHOD_NOT_FOUND))
    );
    assert!(
        ask(json!([{ "jsonrpc": "2.0", "method": "notifications/initialized" }]))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn an_unknown_tool_is_a_protocol_error_but_a_failing_tool_is_a_result() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let body = request(1, "tools/call", json!({ "name": "rm_rf", "arguments": {} }));
    assert_eq!(
        rpc(&world, &me, body).await["error"]["code"],
        INVALID_PARAMS
    );
    let nameless = request(1, "tools/call", json!({ "arguments": {} }));
    assert_eq!(
        rpc(&world, &me, nameless).await["error"]["code"],
        INVALID_PARAMS
    );
    // Even a caller whose thread is gone hears that the tool does not exist.
    let ghost = ThreadId::new("ghost");
    let body = request(1, "tools/call", json!({ "name": "rm_rf" }));
    assert_eq!(
        rpc(&world, &ghost, body).await["error"]["code"],
        INVALID_PARAMS
    );
    let text = tool_error(&world, &ghost, "crew_overview", json!({})).await;
    assert!(text.contains("no longer exists"), "{text}");
    let text = tool_error(&world, &me, "thread_read", json!({})).await;
    assert!(text.contains("thread_id"), "{text}");
    let text = tool_error(&world, &me, "thread_read", json!({ "thread_id": "nope" })).await;
    assert!(text.contains("does not exist"), "{text}");
    // Arguments that are not an object are told so, not crashed on.
    let broken = request(
        1,
        "tools/call",
        json!({ "name": "thread_list", "arguments": "{not json" }),
    );
    let result = rpc(&world, &me, broken).await["result"].clone();
    assert_eq!(result["isError"], true);
}

#[tokio::test]
async fn the_overview_describes_the_caller_the_limits_and_the_agents() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::AcceptEdits).await;
    world.app.catalog.refresh(&world.app).await;
    let overview = tool(&world, &me, "crew_overview", json!({})).await;
    assert_eq!(overview["me"]["thread_id"], me.as_str());
    assert_eq!(overview["me"]["mode"], "accept_edits");
    assert_eq!(overview["me"]["delegation_depth"], 0);
    assert_eq!(overview["me"]["live_children"], 0);
    assert_eq!(overview["limits"]["max_live_children"], 8);
    assert_eq!(overview["limits"]["max_delegation_depth"], 3);
    assert_eq!(overview["projects"][0]["id"], "prj");
    assert!(
        overview["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|agent| agent["id"] == "fake")
    );
}

#[tokio::test]
async fn threads_are_listed_filtered_and_paged() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let mut named = seeded(
        &world,
        "t-zebra",
        None,
        ThreadStatus::Idle,
        PermissionMode::Auto,
    )
    .await;
    named.title = "Zebra crossing".into();
    named.last_activity_at = 5;
    world.app.store.thread_save(&named).await.unwrap();
    seeded(
        &world,
        "t-child",
        Some(me.as_str()),
        ThreadStatus::Running,
        PermissionMode::Auto,
    )
    .await;
    seeded(
        &world,
        "t-other",
        Some("t-zebra"),
        ThreadStatus::Failed,
        PermissionMode::Auto,
    )
    .await;
    let mut old = seeded(
        &world,
        "t-old",
        None,
        ThreadStatus::Idle,
        PermissionMode::Auto,
    )
    .await;
    old.archived_at = Some(9);
    world.app.store.thread_save(&old).await.unwrap();

    let ids = |value: &Value| -> Vec<String> {
        value["threads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["thread_id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        tool(&world, &me, "thread_list", json!({ "query": "ZEBRA" })).await["total"],
        1
    );
    let mine = tool(&world, &me, "thread_list", json!({ "children_of": "me" })).await;
    assert_eq!(ids(&mine), ["t-child"]);
    assert_eq!(mine["threads"][0]["started_by_thread"], me.as_str());
    let failed = tool(&world, &me, "thread_list", json!({ "status": "failed" })).await;
    assert_eq!(ids(&failed), ["t-other"]);
    assert_eq!(
        ids(&tool(&world, &me, "thread_list", json!({ "archived": true })).await),
        ["t-old"]
    );
    let page = tool(&world, &me, "thread_list", json!({ "limit": 1 })).await;
    assert_eq!(
        (
            page["threads"].as_array().unwrap().len(),
            page["total"].clone(),
            page["next_offset"].clone()
        ),
        (1, json!(4), json!(1))
    );
    let last = tool(
        &world,
        &me,
        "thread_list",
        json!({ "limit": "1", "offset": "3" }),
    )
    .await;
    assert_eq!(last["next_offset"], Value::Null);
    let past = tool(&world, &me, "thread_list", json!({ "offset": 99 })).await;
    assert_eq!(
        (
            past["threads"].as_array().unwrap().len(),
            past["next_offset"].clone()
        ),
        (0, Value::Null)
    );
    let text = tool_error(&world, &me, "thread_list", json!({ "status": "sleepy" })).await;
    assert!(text.contains("not a status"), "{text}");
}

fn item(ordinal: i64, body: ItemBody) -> Item {
    Item {
        id: format!("i{ordinal}").into(),
        turn_id: None,
        parent_id: None,
        ordinal,
        created_at: 0,
        ended_at: None,
        body,
    }
}

fn user(text: &str) -> ItemBody {
    ItemBody::User {
        text: text.into(),
        attachments: Vec::new(),
        comments: Vec::new(),
        fresh: false,
        state: MessageState::Sent,
    }
}

fn assistant(text: &str) -> ItemBody {
    ItemBody::Assistant {
        text: text.into(),
        streaming: false,
    }
}

#[tokio::test]
async fn a_thread_is_read_a_page_at_a_time_and_long_items_in_pieces() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let target = caller(&world, PermissionMode::Auto).await;
    let mut items = Vec::new();
    for ordinal in 1..=30 {
        items.push(item(
            ordinal,
            match ordinal % 3 {
                0 => ItemBody::Reasoning {
                    text: format!("thinking {ordinal}"),
                    streaming: false,
                },
                1 => user(&format!("question {ordinal}")),
                _ => assistant(&format!("answer {ordinal}")),
            },
        ));
    }
    items.push(item(31, assistant(&"é".repeat(450))));
    world.app.store.items_save(&target, items).await.unwrap();

    let first = tool(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "limit": 5 }),
    )
    .await;
    let ordinals = |page: &Value| -> Vec<i64> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["ordinal"].as_i64().unwrap())
            .collect()
    };
    // Reasoning (every third item) is left out, so five messages reach back to item 25.
    assert_eq!(ordinals(&first), [25, 26, 28, 29, 31]);
    assert_eq!(first["has_older"], true);
    let before = first["next_before"].as_i64().unwrap();
    assert_eq!(before, 25);
    let second = tool(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "limit": 5, "before": before }),
    )
    .await;
    assert_eq!(ordinals(&second), [17, 19, 20, 22, 23]);

    // The last item is 450 characters of two bytes each, cut on a character.
    let cut = tool(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "limit": 1, "max_chars": 200 }),
    )
    .await;
    let row = &cut["items"][0];
    assert_eq!(
        (row["truncated"].clone(), row["total_chars"].clone()),
        (json!(true), json!(450))
    );
    assert_eq!(row["text"].as_str().unwrap().chars().count(), 200);
    let everything = tool(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "view": "all", "limit": 4 }),
    )
    .await;
    assert_eq!(ordinals(&everything), [28, 29, 30, 31]);
    assert_eq!(everything["items"][2]["kind"], "reasoning");

    let piece = tool(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "item": 31, "max_chars": 200 }),
    )
    .await;
    assert_eq!(
        (piece["total_chars"].clone(), piece["next_offset"].clone()),
        (json!(450), json!(200))
    );
    let rest = tool(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "item": 31, "offset": 400, "max_chars": 200 }),
    )
    .await;
    assert_eq!(rest["text"].as_str().unwrap().chars().count(), 50);
    assert_eq!(rest["next_offset"], Value::Null);
    let beyond = tool(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "item": 31, "offset": 9000 }),
    )
    .await;
    assert_eq!(
        (beyond["text"].clone(), beyond["next_offset"].clone()),
        (json!(""), Value::Null)
    );
    let text = tool_error(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "item": 99 }),
    )
    .await;
    assert!(text.contains("no item 99"), "{text}");
    let text = tool_error(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "view": "x" }),
    )
    .await;
    assert!(text.contains("messages"), "{text}");
    // A page asked for far too much is held to the cap.
    let all = tool(
        &world,
        &me,
        "thread_read",
        json!({ "thread_id": target, "limit": 100000, "view": "all" }),
    )
    .await;
    assert_eq!(all["items"].as_array().unwrap().len(), 31);
    // A thread with nothing in it reads as an empty page.
    let empty = tool(&world, &me, "thread_read", json!({ "thread_id": me })).await;
    assert_eq!(
        (
            empty["items"].as_array().unwrap().len(),
            empty["has_older"].clone(),
            empty["next_before"].clone()
        ),
        (0, json!(false), Value::Null)
    );
}

#[tokio::test]
async fn a_new_thread_never_gets_more_rights_than_its_starter() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::AcceptEdits).await;
    let text = tool_error(
        &world,
        &me,
        "thread_start",
        json!({ "mode": "full_access" }),
    )
    .await;
    assert!(text.contains("more rights"), "{text}");
    let text = tool_error(
        &world,
        &me,
        "delegate_task",
        json!({ "task": "x", "mode": "auto" }),
    )
    .await;
    assert!(text.contains("more rights"), "{text}");
    let text = tool_error(&world, &me, "thread_start", json!({ "mode": "root" })).await;
    assert!(text.contains("not a mode"), "{text}");
    let same = tool(
        &world,
        &me,
        "thread_start",
        json!({ "title": "Same", "plan": "false" }),
    )
    .await;
    assert_eq!(same["mode"], "accept_edits");
    let lower = tool(&world, &me, "thread_start", json!({ "mode": "supervised" })).await;
    assert_eq!(lower["mode"], "supervised");
    let child = world
        .stored(&ThreadId::new(lower["thread_id"].as_str().unwrap()))
        .await;
    assert_eq!(child.origin.unwrap().thread_id.as_ref(), Some(&me));
    assert_eq!(child.project_id, world.project.id);
    assert_eq!(child.config.agent.as_str(), "fake");
    // Nothing in the store went above the ceiling.
    let all = world.app.store.threads(false).await.unwrap();
    assert!(
        all.iter().all(|t| super::rules::rank(t.config.mode)
            <= super::rules::rank(PermissionMode::AcceptEdits))
    );
}

#[tokio::test]
async fn threads_can_be_started_in_a_worktree_or_refused_a_wrong_isolation() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let text = tool_error(&world, &me, "thread_start", json!({ "isolation": "moon" })).await;
    assert!(text.contains("shared"), "{text}");
    let started = tool(
        &world,
        &me,
        "thread_start",
        json!({ "isolation": "worktree", "prompt": "hello" }),
    )
    .await;
    let id = ThreadId::new(started["thread_id"].as_str().unwrap());
    let thread = world.settled(&id).await;
    assert_eq!(thread.workspace.kind, WorkspaceKind::Worktree);
    assert_ne!(thread.workspace.path, world.project.path);
    let text = tool_error(
        &world,
        &me,
        "thread_start",
        json!({ "project_id": "nowhere" }),
    )
    .await;
    assert!(!text.is_empty());
}

#[tokio::test]
async fn a_scheduled_run_cannot_be_raised_above_its_maker() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::AcceptEdits).await;
    let mut run = seeded(
        &world,
        "run",
        Some(me.as_str()),
        ThreadStatus::Idle,
        PermissionMode::Supervised,
    )
    .await;
    run.origin.as_mut().unwrap().kind = OriginKind::Schedule;
    world.app.store.thread_save(&run).await.unwrap();
    let raise = |mode| ThreadPatch {
        config: Some(RunConfig {
            mode,
            ..run.config.clone()
        }),
        ..ThreadPatch::default()
    };
    let engine = &world.app.engine;
    let above = engine
        .update(&world.app, &run.id, raise(PermissionMode::FullAccess))
        .await;
    assert!(above.unwrap_err().message.contains("more rights"));
    // Up to the mode of the maker stays allowed.
    let same = engine
        .update(&world.app, &run.id, raise(PermissionMode::AcceptEdits))
        .await
        .unwrap();
    assert_eq!(same.config.mode, PermissionMode::AcceptEdits);
}

#[tokio::test]
async fn delegation_stops_three_levels_down() {
    let world = World::new().await;
    seeded(&world, "l0", None, ThreadStatus::Idle, PermissionMode::Auto).await;
    seeded(
        &world,
        "l1",
        Some("l0"),
        ThreadStatus::Idle,
        PermissionMode::Auto,
    )
    .await;
    seeded(
        &world,
        "l2",
        Some("l1"),
        ThreadStatus::Idle,
        PermissionMode::Auto,
    )
    .await;
    let bottom = seeded(
        &world,
        "l3",
        Some("l2"),
        ThreadStatus::Idle,
        PermissionMode::Auto,
    )
    .await;
    let overview = tool(&world, &bottom.id, "crew_overview", json!({})).await;
    assert_eq!(overview["me"]["delegation_depth"], 3);
    for name in ["delegate_task", "thread_start"] {
        let text = tool_error(
            &world,
            &bottom.id,
            name,
            json!({ "task": "x", "prompt": "x" }),
        )
        .await;
        assert!(text.contains("3 levels"), "{name}: {text}");
    }
    // One level up may still hand work down.
    let started = tool(&world, &ThreadId::new("l2"), "thread_start", json!({})).await;
    assert!(started["thread_id"].is_string());
}

#[tokio::test]
async fn two_calls_at_once_cannot_start_the_ninth_child() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    for n in 0..7 {
        seeded(
            &world,
            &format!("busy{n}"),
            Some(me.as_str()),
            ThreadStatus::Running,
            PermissionMode::Auto,
        )
        .await;
    }
    let one = tool_reply(&world, &me, "delegate_task", json!({ "task": "hello" }));
    let two = tool_reply(&world, &me, "delegate_task", json!({ "task": "hello" }));
    let (one, two) = tokio::join!(one, two);
    let failures: Vec<&Value> = [&one, &two]
        .into_iter()
        .filter(|reply| reply["isError"] == true)
        .collect();
    assert_eq!(failures.len(), 1, "{one}\n{two}");
    assert!(
        failures[0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("8 is the most")
    );
    let all = world.app.store.threads(false).await.unwrap();
    assert_eq!(super::rules::live_children(&all, &me), 8);
}

#[tokio::test]
async fn a_delegated_answer_comes_back_through_the_call_that_waited() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let result = tool(
        &world,
        &me,
        "delegate_task",
        json!({ "task": "hello", "wait": true }),
    )
    .await;
    assert_eq!(result["finished"], true, "{result}");
    assert!(result.get("timed_out").is_none());
    let child = ThreadId::new(result["thread_id"].as_str().unwrap());
    let said = world.said(&child).await;
    assert_eq!(result["answer"], said.last().unwrap().as_str());
    assert_eq!(result["answer_truncated"], false);
    // Having read it, the parent is not told again. Give a wrong delivery time to show up.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(world.written(&me).await.is_empty());
    assert!(
        world
            .app
            .store
            .threads(false)
            .await
            .unwrap()
            .iter()
            .filter(|t| t.id == me)
            .all(|t| !t.status.is_busy())
    );
}

#[tokio::test]
async fn without_waiting_the_parent_is_sent_the_answer_when_the_child_ends() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let started = tool(&world, &me, "delegate_task", json!({ "task": "hello" })).await;
    let child = ThreadId::new(started["thread_id"].as_str().unwrap());
    assert!(started["finished"].is_boolean());
    world
        .eventually("the parent hears back", || async {
            !world.written(&me).await.is_empty()
        })
        .await;
    let message = world.written(&me).await.remove(0);
    assert!(message.starts_with("The task you handed to"), "{message}");
    assert!(message.contains(child.as_str()), "{message}");
    let said = world.said(&child).await;
    assert!(message.contains(said.last().unwrap()), "{message}");
    world.settled(&me).await;
    assert_eq!(world.written(&me).await.len(), 1, "told once");
}

#[tokio::test]
async fn a_wait_that_runs_out_leaves_the_answer_for_the_message() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let started = tool(
        &world,
        &me,
        "delegate_task",
        json!({ "task": "endless", "wait": true, "timeout_seconds": "1" }),
    )
    .await;
    let child = ThreadId::new(started["thread_id"].as_str().unwrap());
    assert_eq!(
        (started["finished"].clone(), started["timed_out"].clone()),
        (json!(false), json!(true)),
        "{started}"
    );
    assert!(started["next"].as_str().unwrap().contains("thread_wait"));
    assert!(world.written(&me).await.is_empty());
    let stopped = tool(&world, &me, "thread_stop", json!({ "thread_id": child })).await;
    assert_eq!(stopped["stopped"], true);
    world
        .eventually("the parent hears that it was stopped", || async {
            !world.written(&me).await.is_empty()
        })
        .await;
    assert!(world.written(&me).await[0].contains("was stopped"));
}

#[tokio::test]
async fn waiting_for_a_thread_that_is_not_ours_gives_the_answer_without_claiming_it() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let other = world.thread(PermissionMode::Auto, Some("hello")).await.id;
    let seen = tool(
        &world,
        &me,
        "thread_wait",
        json!({ "thread_id": other, "timeout_seconds": 30 }),
    )
    .await;
    assert_eq!(seen["finished"], true, "{seen}");
    assert_eq!(
        seen["answer"],
        world.said(&other).await.last().unwrap().as_str()
    );
    let text = tool_error(&world, &me, "thread_wait", json!({ "thread_id": me })).await;
    assert!(text.contains("itself"), "{text}");
    let text = tool_error(&world, &me, "thread_wait", json!({ "thread_id": "nope" })).await;
    assert!(!text.is_empty());
}

#[tokio::test]
async fn messages_reach_threads_only_inside_the_senders_rights() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    let peer = world.thread(PermissionMode::Auto, None).await.id;
    let sent = tool(
        &world,
        &me,
        "thread_send",
        json!({ "thread_id": peer, "message": "hello", "client_request_id": "r1" }),
    )
    .await;
    assert_eq!(sent["sent"], true);
    world.settled(&peer).await;
    // The same request id is the same message.
    tool(
        &world,
        &me,
        "thread_send",
        json!({ "thread_id": peer, "message": "hello", "client_request_id": "r1" }),
    )
    .await;
    world.settled(&peer).await;
    assert_eq!(world.written(&peer).await, ["hello"]);

    let mighty = world.thread(PermissionMode::FullAccess, None).await.id;
    for (name, arguments) in [
        (
            "thread_send",
            json!({ "thread_id": mighty, "message": "x" }),
        ),
        ("thread_stop", json!({ "thread_id": mighty })),
    ] {
        let text = tool_error(&world, &me, name, arguments).await;
        assert!(text.contains("more rights"), "{name}: {text}");
    }
    let text = tool_error(
        &world,
        &me,
        "thread_send",
        json!({ "thread_id": me, "message": "x" }),
    )
    .await;
    assert!(text.contains("itself"), "{text}");
    let text = tool_error(&world, &me, "thread_stop", json!({ "thread_id": me })).await;
    assert!(text.contains("itself"), "{text}");
    let text = tool_error(
        &world,
        &me,
        "thread_send",
        json!({ "thread_id": peer, "message": "  " }),
    )
    .await;
    assert!(text.contains("message"), "{text}");
    let text = tool_error(
        &world,
        &me,
        "thread_send",
        json!({ "thread_id": peer, "message": "x", "delivery": "shout" }),
    )
    .await;
    assert!(text.contains("queue"), "{text}");

    let mut archived = world.stored(&peer).await;
    archived.archived_at = Some(3);
    world.app.store.thread_save(&archived).await.unwrap();
    for name in ["thread_send", "thread_stop"] {
        let text = tool_error(
            &world,
            &me,
            name,
            json!({ "thread_id": peer, "message": "x" }),
        )
        .await;
        assert!(text.contains("archived"), "{name}: {text}");
    }
    let asking = seeded(
        &world,
        "asking",
        None,
        ThreadStatus::NeedsApproval,
        PermissionMode::Supervised,
    )
    .await;
    let text = tool_error(
        &world,
        &me,
        "thread_send",
        json!({ "thread_id": asking.id, "message": "x" }),
    )
    .await;
    assert!(text.contains("person"), "{text}");
    // Stopping works on a thread that works, and says nothing wrong about one that does not.
    let busy = world.thread(PermissionMode::Auto, Some("endless")).await.id;
    world
        .eventually("it runs", || async {
            world.stored(&busy).await.status.is_busy()
        })
        .await;
    tool(&world, &me, "thread_stop", json!({ "thread_id": busy })).await;
    world.settled(&busy).await;
}

#[tokio::test]
async fn schedules_are_made_listed_and_deleted_inside_the_callers_rights() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::AcceptEdits).await;
    let made = tool(
        &world,
        &me,
        "schedule_create",
        json!({ "name": "Nightly", "prompt": "run tests", "every_minutes": "60" }),
    )
    .await;
    assert_eq!(
        made["recurrence"],
        json!({ "type": "every", "minutes": 60 })
    );
    assert_eq!(made["target"]["config"]["mode"], "accept_edits");
    assert!(made["next_run_at"].is_i64());
    let daily = tool(
        &world,
        &me,
        "schedule_create",
        json!({
            "name": "Mornings", "prompt": "p", "thread_id": me,
            "recurrence": { "type": "daily", "hour": 9, "weekdays": [0, 1, 2, 3, 4] }
        }),
    )
    .await;
    assert_eq!(daily["target"]["thread_id"], me.as_str());
    let once = tool(
        &world,
        &me,
        "schedule_create",
        json!({
            "name": "Soon", "prompt": "p", "recurrence": { "type": "once", "in_minutes": 5 }
        }),
    )
    .await;
    assert!(once["next_run_at"].as_i64().unwrap() > crate::util::now());

    let listed = tool(&world, &me, "schedule_list", json!({})).await;
    assert_eq!(listed["schedules"].as_array().unwrap().len(), 3);
    for (arguments, wanted) in [
        (
            json!({ "name": "x", "prompt": "p", "every_minutes": 5, "mode": "full_access" }),
            "more rights",
        ),
        (json!({ "name": "x", "prompt": "p" }), "Say when"),
        (
            json!({ "name": "x", "prompt": "p", "every_minutes": 0 }),
            "",
        ),
        (
            json!({ "name": "x", "prompt": "p", "recurrence": { "type": "weekly" } }),
            "every, daily or once",
        ),
        (
            json!({ "name": "x", "prompt": "p", "recurrence": { "type": "once", "at": "yesterday-ish" } }),
            "not a time",
        ),
        (
            json!({ "name": "x", "prompt": "p", "recurrence": { "type": "daily", "hour": 25 } }),
            "",
        ),
        (
            json!({ "name": "x", "prompt": "p", "every_minutes": 5, "thread_id": "nope" }),
            "does not exist",
        ),
    ] {
        let text = tool_error(&world, &me, "schedule_create", arguments.clone()).await;
        assert!(
            text.contains(wanted) && !text.is_empty(),
            "{arguments}: {text}"
        );
    }
    let mighty = world.thread(PermissionMode::FullAccess, None).await.id;
    let text = tool_error(
        &world,
        &me,
        "schedule_create",
        json!({ "name": "x", "prompt": "p", "every_minutes": 5, "thread_id": mighty }),
    )
    .await;
    assert!(text.contains("more rights"), "{text}");
    assert_eq!(
        tool(&world, &me, "schedule_list", json!({})).await["schedules"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    let id = made["schedule_id"].as_str().unwrap();
    // Neither a stranger nor the agent itself deletes what somebody else made.
    let stranger = caller(&world, PermissionMode::FullAccess).await;
    let text = tool_error(
        &world,
        &stranger,
        "schedule_delete",
        json!({ "schedule_id": id }),
    )
    .await;
    assert!(text.contains("only delete"), "{text}");
    let once_id = ScheduleId::new(once["schedule_id"].as_str().unwrap());
    let all = world.app.store.schedules().await.unwrap();
    let mut adopted = all.into_iter().find(|s| s.id == once_id).unwrap().spec;
    adopted.name = "Mine now".into();
    crate::scheduler::save(&world.app, Some(once_id.clone()), adopted)
        .await
        .unwrap();
    let text = tool_error(
        &world,
        &me,
        "schedule_delete",
        json!({ "schedule_id": once_id }),
    )
    .await;
    assert!(text.contains("only delete"), "{text}");
    assert_eq!(
        tool(&world, &me, "schedule_delete", json!({ "schedule_id": id })).await["deleted"],
        true
    );
    let text = tool_error(&world, &me, "schedule_delete", json!({ "schedule_id": id })).await;
    assert!(!text.is_empty());
    assert_eq!(
        tool(&world, &me, "schedule_list", json!({})).await["schedules"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn no_tool_opens_a_folder_or_vouches_for_one() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::FullAccess).await;
    let listed = rpc(&world, &me, request(1, "tools/list", json!({}))).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert!(!tools.is_empty());
    for tool in tools {
        let takes = tool["inputSchema"]["properties"].as_object();
        for name in takes.into_iter().flat_map(|takes| takes.keys()) {
            let bad = ["trust", "path", "folder", "cwd", "workspace"].contains(&name.as_str());
            assert!(!bad, "{} takes {name}", tool["name"]);
        }
    }
    let other = tempfile::tempdir().unwrap();
    let folder = other.path().to_str().unwrap();
    for name in ["thread_start", "delegate_task"] {
        let call = json!({ "project_id": folder, "prompt": "go", "task": "go", "trust": folder });
        tool_error(&world, &me, name, call).await;
    }
    for name in ["project_add", "project_clone", "session_import"] {
        let call = json!({ "name": name, "arguments": { "path": folder, "trust": folder } });
        let reply = rpc(&world, &me, request(2, "tools/call", call)).await;
        assert!(reply.get("error").is_some(), "{reply}");
    }
    assert_eq!(world.app.store.projects().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_planning_thread_gets_nothing_done_through_others() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::FullAccess).await;
    let mut planning = world.stored(&me).await;
    planning.config.plan = true;
    world.app.store.thread_save(&planning).await.unwrap();
    let plans = async |id: &Value| {
        let id = ThreadId::new(id.as_str().unwrap());
        world.stored(&id).await.config.plan
    };

    // Whatever it asks for, its children plan.
    let child = tool(&world, &me, "thread_start", json!({ "plan": false })).await;
    assert_eq!(child["plan"], true);
    assert!(plans(&child["thread_id"]).await);
    let task = json!({ "task": "hello", "plan": "false" });
    let task = tool(&world, &me, "delegate_task", task).await;
    assert!(plans(&task["thread_id"]).await);
    let job = json!({ "name": "x", "prompt": "p", "every_minutes": 5, "plan": false });
    let job = tool(&world, &me, "schedule_create", job).await;
    assert_eq!(job["target"]["config"]["plan"], true);
    let id = ScheduleId::new(job["schedule_id"].as_str().unwrap());
    let maker = world.app.store.schedule_maker(&id).await.unwrap().unwrap();
    assert!(maker.plan);

    // It leaves a thread alone that acts, even one with fewer rights.
    let acting = caller(&world, PermissionMode::Supervised).await;
    for (name, more) in [
        ("thread_send", json!({ "message": "x" })),
        (
            "thread_send",
            json!({ "message": "x", "delivery": "steer" }),
        ),
        ("thread_stop", json!({})),
        (
            "schedule_create",
            json!({ "name": "x", "prompt": "p", "every_minutes": 5 }),
        ),
    ] {
        let mut arguments = more;
        arguments["thread_id"] = json!(acting);
        let text = tool_error(&world, &me, name, arguments).await;
        assert!(text.contains("planning"), "{name}: {text}");
    }
    let to_child = json!({ "thread_id": child["thread_id"], "message": "hello" });
    assert_eq!(
        tool(&world, &me, "thread_send", to_child).await["sent"],
        true
    );
}

#[tokio::test]
async fn a_planning_thread_hands_nothing_to_an_agent_that_cannot_plan() {
    let world = World::new().await;
    let codex = |settings: &mut Settings| {
        let mut agent = settings.agents[&"fake".into()].clone();
        agent.driver = Some(Driver::Codex);
        settings.agents.insert("noplan".into(), agent);
    };
    world.set(codex).await;
    let me = caller(&world, PermissionMode::FullAccess).await;
    let set = async |plan| {
        let mut thread = world.stored(&me).await;
        thread.config.plan = plan;
        world.app.store.thread_save(&thread).await.unwrap();
    };
    set(true).await;
    let before = world.app.store.threads(false).await.unwrap().len();
    for name in ["thread_start", "delegate_task", "schedule_create"] {
        let arguments = json!({ "agent": "noplan", "task": "x", "prompt": "x", "name": "x", "every_minutes": 5 });
        let text = tool_error(&world, &me, name, arguments).await;
        assert!(text.contains("cannot plan"), "{name}: {text}");
    }
    assert_eq!(world.app.store.threads(false).await.unwrap().len(), before);
    assert!(world.app.store.schedules().await.unwrap().is_empty());
    // Without a plan such an agent may be used.
    set(false).await;
    tool(&world, &me, "thread_start", json!({ "agent": "noplan" })).await;
}

#[tokio::test]
async fn the_lowest_level_cannot_make_threads_through_a_schedule() {
    let world = World::new().await;
    let auto = PermissionMode::Auto;
    for (id, parent) in [
        ("l0", None),
        ("l1", Some("l0")),
        ("l2", Some("l1")),
        ("l3", Some("l2")),
    ] {
        seeded(&world, id, parent, ThreadStatus::Idle, auto).await;
    }
    let job = json!({ "name": "x", "prompt": "p", "every_minutes": 5 });
    let text = tool_error(&world, &"l3".into(), "schedule_create", job.clone()).await;
    assert!(text.contains("3 levels"), "{text}");
    tool(&world, &"l2".into(), "schedule_create", job.clone()).await;
    // Writing to itself again and again makes no thread.
    let mut own = job;
    own["thread_id"] = json!("l3");
    tool(&world, &"l3".into(), "schedule_create", own).await;
}

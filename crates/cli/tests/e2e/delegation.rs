//! Agents that hand work to other threads through the MCP endpoint.

use crate::harness::*;
use rustycrew_proto::{rpc::*, *};
use serde_json::{Value, json};

/// What the agent of `thread` was given to reach the server: it says so when asked.
pub async fn tool_token(client: &Client, thread: &ThreadId) -> String {
    let turn = client.turn_end(thread, 1).await;
    let answer = assistant_text(&client.view(thread), &turn.id);
    let (_, token) = answer.split_once("Bearer ").unwrap();
    token.split(']').next().unwrap().to_owned()
}

pub async fn tool(server: &Server, token: &str, name: &str, arguments: Value) -> Value {
    let result = tool_result(server, token, name, arguments).await;
    assert_ne!(result["isError"], true, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap_or_else(|_| text.into())
}

pub async fn tool_result(server: &Server, token: &str, name: &str, arguments: Value) -> Value {
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": arguments },
    });
    let answer = server
        .post("/mcp", Some(token), call.to_string().as_bytes())
        .await;
    assert_eq!(answer.status, 200, "{answer:?}");
    let answer: Value = answer.json();
    answer["result"].clone()
}

#[tokio::test]
async fn an_agent_delegates_a_task_and_hears_the_answer() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let parent = client
        .call(ThreadCreate {
            message: Some(message("status")),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    let id = &parent.id;
    client.follow(id).await;
    let token = tool_token(&client, id).await;

    let task = json!({ "task": "count the files é", "wait": true });
    let answer = tool(&server, &token, "delegate_task", task).await;
    assert!(
        answer.to_string().contains("You said: count the files é"),
        "{answer}"
    );
    let task = json!({ "task": "tell me later" });
    tool(&server, &token, "delegate_task", task).await;
    // Not waited for: its answer comes as a message, and starts a turn of its own.
    let turn = client.turn_end(id, 2).await;
    let heard = assistant_text(&client.view(id), &turn.id);
    assert!(heard.contains("You said: tell me later"), "{heard}");

    let children = client.read(|state| {
        let threads = state.hello.threads.iter();
        let children = threads.filter(|thread| thread.parent() == Some(id));
        children.map(|child| child.config.mode).collect::<Vec<_>>()
    });
    assert_eq!(children, [PermissionMode::Supervised; 2]);
}

#[tokio::test]
async fn the_tools_are_closed_to_everybody_else() {
    let world = World::new();
    let (server, client) = world.start().await;
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    for token in [None, Some("wrong"), Some(client.token.as_str())] {
        let answer = server.post("/mcp", token, call.as_bytes()).await;
        assert_eq!(answer.status, 401, "{token:?}");
    }
}

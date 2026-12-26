//! Conversations that were held in a terminal, and go on here.

use crate::harness::*;
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::{rpc::*, *};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const DOOR: &str = "11111111-1111-4111-8111-111111111111";

fn record(kind: &str, folder: &Path, minute: u32, content: Value) -> Value {
    json!({"type": kind, "cwd": folder, "gitBranch": "main", "sessionId": DOOR,
        "timestamp": format!("2026-12-01T10:{minute:02}:00.000Z"),
        "message": {"role": kind, "model": "test-model", "content": content}})
}

fn asked(folder: &Path, minute: u32, text: &str) -> Value {
    record("user", folder, minute, json!(text))
}

fn answered(folder: &Path, minute: u32, text: &str) -> Value {
    let content = json!([{"type": "text", "text": text}]);
    record("assistant", folder, minute, content)
}

/// The file in which Claude Code would keep the session.
fn transcript(world: &World, folder: &Path) -> PathBuf {
    let name = folder.to_str().unwrap();
    let name: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let folder = world.path("user").join(".claude/projects").join(name);
    fs::create_dir_all(&folder).unwrap();
    folder.join(format!("{DOOR}.jsonl"))
}

fn add(file: &Path, records: &[Value]) {
    let mut text = fs::read_to_string(file).unwrap_or_default();
    text.extend(records.iter().map(|record| format!("{record}\n")));
    fs::write(file, text).unwrap();
}

fn import(list: &SessionList) -> SessionImport {
    let session = &list.folders[0].sessions[0];
    SessionImport {
        agent: session.agent.clone(),
        id: session.id.clone(),
        project_id: None,
    }
}

fn prompts(view: &ThreadView) -> Vec<String> {
    let text = |item: &Item| match &item.body {
        ItemBody::User { text, .. } => Some(text.clone()),
        _ => None,
    };
    view.items.iter().filter_map(text).collect()
}

#[tokio::test]
async fn a_session_of_a_terminal_is_found_imported_continued_and_brought_up_to_date() {
    let world = World::new();
    let (server, client) = world.start().await;
    // Claude Code itself keeps its sessions in the same place, and is preferred until it is
    // known to be missing.
    client
        .until("every agent to be looked for", |state| {
            let mut agents = state.hello.agents.iter();
            agents
                .all(|agent| agent.status != AgentStatus::Checking)
                .then_some(())
        })
        .await;
    assert_eq!(client.call(SessionsList {}).await.folders, []);

    let folder = canonicalize(world.project()).unwrap();
    let file = transcript(&world, &folder);
    let edit = json!([{"type": "tool_use", "id": "t1", "name": "Edit", "input": {
        "file_path": folder.join("door.txt"), "old_string": "open", "new_string": "shut"}}]);
    let done = json!([{"type": "tool_result", "tool_use_id": "t1", "content": "Done"}]);
    add(
        &file,
        &[
            asked(&folder, 1, "Shut the door"),
            record("assistant", &folder, 2, edit),
            record("user", &folder, 3, done),
            answered(&folder, 4, "It is shut."),
        ],
    );
    // A line that is still being written.
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str(r#"{"type":"assistant","mess"#);
    fs::write(&file, text).unwrap();

    let list = client.call(SessionsList {}).await;
    let found = &list.folders[0];
    assert_eq!(
        (list.folders.len(), found.sessions.len()),
        (1, 1),
        "{list:#?}"
    );
    assert_eq!(found.project_id, None, "not a project yet");
    assert_eq!(found.sessions[0].title, "Shut the door");
    assert_eq!(found.sessions[0].branch.as_deref(), Some("main"));
    assert_eq!(found.sessions[0].thread_id, None);

    // Neither the list nor an import is for a device that may only read.
    let reader = server.pair(&world, true).await;
    for error in [
        reader.refused(SessionsList {}).await,
        reader.refused(import(&list)).await,
    ] {
        assert_eq!(error.code, ErrorCode::Forbidden, "{error:?}");
    }

    let thread = client.call(import(&list)).await;
    let id = &thread.id;
    assert!(thread.settled_at.is_some(), "out of the way");
    let projects = client.call(SessionsList {}).await.folders;
    assert_eq!(projects[0].project_id.as_ref(), Some(&thread.project_id));
    assert_eq!(projects[0].sessions[0].thread_id.as_ref(), Some(id));
    assert!(!projects[0].sessions[0].behind);
    let again = client.call(import(&list)).await;
    assert_eq!(&again.id, id, "never twice");

    let view = client.follow(id).await;
    assert_eq!(prompts(&view), ["Shut the door"]);
    let edits = view.items.iter().filter(|item| {
        matches!(&item.body, ItemBody::Tool(call) if call.kind == ToolKind::Edit && call.changes.len() == 1)
    });
    assert_eq!(edits.count(), 1, "{:#?}", view.items);

    // The terminal goes on with it, on a new line: the half one stays what it is.
    let mut text = fs::read_to_string(&file).unwrap();
    text.push('\n');
    fs::write(&file, text).unwrap();
    add(
        &file,
        &[
            asked(&folder, 30, "And the window"),
            answered(&folder, 31, "Shut too."),
        ],
    );
    let list = client.call(SessionsList {}).await;
    assert!(list.folders[0].sessions[0].behind, "{list:#?}");
    assert_eq!(&client.call(import(&list)).await.id, id);
    client
        .until_in(id, "what was said in the terminal", |view| {
            (prompts(view) == ["Shut the door", "And the window"]).then_some(())
        })
        .await;
    assert!(!client.call(SessionsList {}).await.folders[0].sessions[0].behind);

    client
        .call(MessageSend {
            thread_id: id.clone(),
            client_key: "next".into(),
            message: message("history"),
            delivery: Delivery::Queue,
        })
        .await;
    let turn = client.turn_end(id, 3).await;
    assert_eq!(turn.status, TurnStatus::Completed, "{turn:?}");
    let answer = assistant_text(&client.view(id), &turn.id);
    for said in ["Shut the door", "And the window", "history"] {
        assert!(answer.contains(said), "the agent knows {said}: {answer}");
    }
    client
        .check_copy(&server.pair(&world, false).await, id)
        .await;
}

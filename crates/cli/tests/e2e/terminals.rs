//! A shell in the browser.

use crate::harness::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use rustycrew_platform::testing;
use rustycrew_proto::{rpc::*, *};

async fn type_in(client: &Client, id: &TerminalId, text: &str) {
    let data = STANDARD.encode(text);
    client
        .call(TerminalInput {
            id: id.clone(),
            data,
        })
        .await;
}

async fn until_shown(client: &Client, id: &TerminalId, text: &str) {
    client
        .until(&format!("the terminal to show {text:?}"), |state| {
            state.terminal_text(id).contains(text).then_some(())
        })
        .await;
}

#[tokio::test]
async fn a_terminal_echoes_resizes_replays_and_ends() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let terminal = client
        .call(TerminalOpen {
            project_id: project.id.clone(),
            thread_id: None,
            cols: 80,
            rows: 24,
            command: None,
        })
        .await;
    let id = &terminal.id;
    client.call(TerminalAttach { id: id.clone() }).await;
    // The quotes tell what the shell printed from what was typed.
    type_in(&client, id, "echo 'é漢'\"🦀 done\"; stty size\r").await;
    until_shown(&client, id, "é漢🦀 done").await;
    until_shown(&client, id, "24 80").await;

    client
        .call(TerminalResize {
            id: id.clone(),
            cols: 101,
            rows: 33,
        })
        .await;
    type_in(&client, id, "stty size\r").await;
    until_shown(&client, id, "33 101").await;
    client
        .until("everyone to know the new size", |state| {
            let terminal = state.terminal(id)?;
            ((terminal.cols, terminal.rows) == (101, 33)).then_some(())
        })
        .await;

    let phone = server.pair(&world, false).await;
    phone.call(TerminalAttach { id: id.clone() }).await;
    until_shown(&phone, id, "33 101").await;
    type_in(&phone, id, "echo from 'the phone'\r").await;
    for client in [&client, &phone] {
        until_shown(client, id, "from the phone").await;
    }

    type_in(&client, id, "exit 3\r").await;
    for client in [&client, &phone] {
        client
            .until("the shell to end", |state| {
                (state.terminal(id)?.exit_code == Some(3)).then_some(())
            })
            .await;
    }
    client.call(TerminalClose { id: id.clone() }).await;
    phone
        .until("the terminal to go", |state| {
            state.terminal(id).is_none().then_some(())
        })
        .await;
    let error = phone.refused(TerminalAttach { id: id.clone() }).await;
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn closing_a_terminal_ends_its_program() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let terminal = client
        .call(TerminalOpen {
            project_id: project.id,
            thread_id: None,
            cols: 80,
            rows: 24,
            command: Some(testing::sleeper("../shell-pid")),
        })
        .await;
    let shell = world.process_in(&world.path("shell-pid")).await;
    client.call(TerminalClose { id: terminal.id }).await;
    wait_until_gone(&[shell]).await;
}

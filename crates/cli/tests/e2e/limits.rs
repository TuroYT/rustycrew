//! Messages at and beyond what the server takes.

use crate::harness::*;
use rustycrew_proto::{rpc::*, *};

#[tokio::test]
async fn a_message_too_long_is_refused_in_words_and_the_longest_arrives_whole() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(thread_in(&project, CLAUDE, PermissionMode::Supervised))
        .await;
    let id = &thread.id;
    client.follow(id).await;
    let send = |text: String| MessageSend {
        thread_id: id.clone(),
        client_key: format!("key {}", text.len()),
        message: message(&text),
        delivery: Delivery::Queue,
    };
    let megabyte = client.refused(send("a".repeat(1024 * 1024))).await;
    assert_eq!(megabyte.code, ErrorCode::Invalid);
    assert!(megabyte.message.contains("1048576 characters"));
    assert!(
        megabyte.message.contains("Attach the text as a file"),
        "{megabyte:?}"
    );
    let over = client
        .refused(send("🦀".repeat(MAX_MESSAGE_CHARS + 1)))
        .await;
    assert_eq!(over.code, ErrorCode::Invalid);
    let empty = client.refused(send(" \n".into())).await;
    assert!(empty.message.contains("Write a message"), "{empty:?}");
    assert!(client.view(id).turns.is_empty());

    // Characters of two, three and four bytes, never cut by the pieces the agent sends.
    let longest: String = "é漢🦀x".chars().cycle().take(MAX_MESSAGE_CHARS).collect();
    client.call(send(longest.clone())).await;
    let turn = client.turn_end(id, 1).await;
    assert_eq!(turn.status, TurnStatus::Completed, "{:?}", turn.error);
    let fresh = server.pair(&world, false).await;
    let view = fresh.follow(id).await;
    let answer = assistant_text(&view, &turn.id);
    assert!(
        answer == format!("You said: {longest}"),
        "{} bytes came back instead of {}",
        answer.len(),
        longest.len() + 10
    );
}

#[tokio::test]
async fn noise_closes_the_connection_and_unknown_calls_do_not() {
    let world = World::new();
    let (server, client) = world.start().await;
    let noisy = server.pair(&world, false).await;
    noisy.send_text("not a call".into()).await;
    let (code, reason) = noisy.until_closed().await;
    assert_eq!((code, reason.contains("JSON")), (1002, true), "{reason}");

    let huge = server.pair(&world, false).await;
    huge.send_text("a".repeat(9 * 1024 * 1024)).await;
    let (code, _) = huge.until_closed().await;
    // The close may be lost when the server stops reading before everything was sent.
    assert!([0, 1009].contains(&code), "{code}");

    client.call(Ping {}).await;
}

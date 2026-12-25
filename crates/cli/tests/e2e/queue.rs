//! Messages sent while the agent works, and Stop.

use crate::harness::*;
use rustycrew_proto::{rpc::*, *};

fn send(thread: &ThreadId, key: &str, text: &str, delivery: Delivery) -> MessageSend {
    MessageSend {
        thread_id: thread.clone(),
        client_key: key.into(),
        message: message(text),
        delivery,
    }
}

/// A thread whose agent answers until [`World::enough`].
async fn busy(client: &Client, project: &Project, agent: &str) -> ThreadId {
    let thread = client
        .call(ThreadCreate {
            message: Some(message("endless")),
            ..thread_in(project, agent, PermissionMode::Supervised)
        })
        .await;
    client.follow(&thread.id).await;
    until_streaming(client, &thread.id).await;
    thread.id
}

async fn until_streaming(client: &Client, thread: &ThreadId) {
    client
        .until_in(thread, "the agent to speak", |view| {
            let turn = view.turns.last()?;
            assistant_text(view, &turn.id)
                .contains("Line 3 ")
                .then_some(())
        })
        .await;
}

#[tokio::test]
async fn queued_messages_follow_in_order_and_never_twice() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let id = &busy(&client, &project, ACP).await;
    // The ACP agent cannot take a message in the middle: it waits like the others.
    client.call(send(id, "a", "one é", Delivery::Steer)).await;
    client.call(send(id, "b", "two", Delivery::Queue)).await;
    client.call(send(id, "b", "two", Delivery::Queue)).await;
    client.call(send(id, "c", "three", Delivery::Queue)).await;
    let queue = client
        .until_in(id, "three waiting messages", |view| {
            (view.queue.len() == 3).then(|| view.queue.clone())
        })
        .await;
    client
        .call(QueueMove {
            thread_id: id.clone(),
            id: queue[2].id.clone(),
            before: Some(queue[1].id.clone()),
        })
        .await;
    world.enough();
    for (ordinal, text) in [(2, "one é"), (3, "three"), (4, "two")] {
        let turn = client.turn_end(id, ordinal).await;
        let answer = assistant_text(&client.view(id), &turn.id);
        assert_eq!(answer, format!("You said: {text}"));
    }
    // A client that retries because its connection broke must not send again.
    client.call(send(id, "b", "two", Delivery::Queue)).await;
    let view = client.view(id);
    assert_eq!((view.turns.len(), view.queue.len()), (4, 0));
    let other = server.pair(&world, false).await;
    client.check_copy(&other, id).await;
}

#[tokio::test]
async fn a_steering_message_reaches_the_running_turn() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let id = &busy(&client, &project, CLAUDE).await;
    client
        .call(send(id, "s", "faster é", Delivery::Steer))
        .await;
    client
        .until_in(id, "the agent to take the message", |view| {
            let text = assistant_text(view, &view.turns.last()?.id);
            text.contains("Noted: faster é").then_some(())
        })
        .await;
    world.enough();
    let turn = client.turn_end(id, 1).await;
    assert_eq!(turn.status, TurnStatus::Completed);
    let view = client.view(id);
    assert_eq!((view.turns.len(), view.queue.len()), (1, 0));
    let state = view.items.iter().find_map(|item| match &item.body {
        ItemBody::User { text, state, .. } if text == "faster é" => Some(*state),
        _ => None,
    });
    assert_eq!(state, Some(MessageState::Read));
}

#[tokio::test]
async fn stop_ends_the_turn_and_holds_the_queue_until_resumed() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    for agent in [ACP, CLAUDE] {
        let id = &busy(&client, &project, agent).await;
        client.call(send(id, "next", "next", Delivery::Queue)).await;
        let thread_id = id.clone();
        client.call(TurnInterrupt { thread_id }).await;
        let turn = client.turn_end(id, 1).await;
        assert_eq!(turn.status, TurnStatus::Interrupted, "{agent}");
        assert_eq!(turn.error, None, "{agent}");
        client
            .until_in(id, "a quiet thread", |view| {
                (view.thread.status == ThreadStatus::Idle && view.thread.queue_paused).then_some(())
            })
            .await;
        let view = client.view(id);
        assert_eq!(view.queue.len(), 1);
        assert!(view.items.iter().all(|item| !item.body.is_open()));
        // Stopping what is stopped is harmless.
        let thread_id = id.clone();
        client.call(TurnInterrupt { thread_id }).await;

        let thread_id = id.clone();
        client.call(QueueResume { thread_id }).await;
        let turn = client.turn_end(id, 2).await;
        let answer = assistant_text(&client.view(id), &turn.id);
        assert_eq!(answer, "You said: next", "{agent}");
    }
}

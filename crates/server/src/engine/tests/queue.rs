//! Messages sent while the agent works.

use super::*;

fn queued(view: &ThreadView) -> Vec<&str> {
    view.queue.iter().map(|message| &*message.text).collect()
}

/// A thread whose agent streams until it is stopped or [`World::enough`].
async fn busy(world: &World) -> ThreadId {
    let id = world.start("endless").await;
    world.until(&id, |view| !said(view).is_empty()).await;
    id
}

#[tokio::test]
async fn messages_run_one_after_the_other_in_order() {
    let world = World::new().await;
    let id = world.start("run `sleep 0.3`").await;
    for message in ["one", "two", "three"] {
        world.send(&id, message).await;
    }
    let view = world.view(&id).await;
    assert_eq!(queued(&view), ["one", "two", "three"]);
    let view = world.settled(&id).await;
    let order = ["run `sleep 0.3`", "one", "two", "three"].map(|text| (text, false));
    assert_eq!(wrote(&view), order);
    assert_eq!(statuses(&view), [TurnStatus::Completed; 4]);
    let turns: Vec<u32> = view.turns.iter().map(|turn| turn.ordinal).collect();
    assert_eq!(turns, [1, 2, 3, 4]);
}

#[tokio::test]
async fn a_message_sent_twice_counts_once() {
    let world = World::new().await;
    let new = world.options(PermissionMode::FullAccess, None);
    let id = world.create(new).await.unwrap().id;
    let engine = &world.app.engine;
    let send =
        |key: &'static str| engine.send(&world.app, &id, key, text("hello"), Delivery::Queue);
    let sent = tokio::join!(send("same"), send("same"), send("same"));
    assert_eq!(sent, (Ok(()), Ok(()), Ok(())));
    let view = world.settled(&id).await;
    assert_eq!(wrote(&view).len(), 1);
    send("same").await.unwrap();
    assert_eq!(world.settled(&id).await.turns.len(), 1);
    send("new").await.unwrap();
    assert_eq!(world.settled(&id).await.turns.len(), 2);
}

#[tokio::test]
async fn a_message_that_could_not_be_kept_can_be_sent_again() {
    let world = World::new().await;
    let id = world.start("first").await;
    let view = world.settled(&id).await;
    // The store refuses the next turn: its place is taken.
    let mut taken = view.turns[0].clone();
    taken.id = "taken".into();
    taken.ordinal = 2;
    world.app.store.turn_save(&taken).await.unwrap();

    let engine = &world.app.engine;
    let send = || engine.send(&world.app, &id, "key", text("hello"), Delivery::Queue);
    assert!(is_refused(send().await, ErrorCode::Internal));
    let view = world.view(&id).await;
    assert_eq!(wrote(&view).len(), 1);
    assert_eq!(queued(&view), [""; 0], "the client still has it");

    send().await.unwrap();
    let view = world.settled(&id).await;
    assert_eq!(wrote(&view), [("first", false), ("hello", false)]);
    send().await.unwrap();
    assert_eq!(wrote(&world.settled(&id).await).len(), 2, "now it counts");
}

#[tokio::test]
async fn a_message_can_steer_the_running_turn() {
    let world = World::new().await;
    let id = busy(&world).await;
    let sent = world.deliver(&id, "shorter", Delivery::Steer).await;
    sent.unwrap();
    let noted = |view: &ThreadView| said(view).contains(&"Noted: shorter");
    world.until(&id, noted).await;
    let view = world.enough(&id).await;
    assert_eq!(wrote(&view), [("endless", false), ("shorter", true)]);
    assert_eq!(delivered(&view)[1], ("shorter", MessageState::Read));
    assert_eq!(view.turns.len(), 1);
    assert_eq!(view.queue, []);
}

/// The user's messages and how far they got.
fn delivered(view: &ThreadView) -> Vec<(&str, MessageState)> {
    let texts = view.items.iter().filter_map(|item| match &item.body {
        ItemBody::User { text, state, .. } => Some((text.as_str(), *state)),
        _ => None,
    });
    texts.collect()
}

#[tokio::test]
async fn queued_messages_change_places() {
    let world = World::new().await;
    let id = busy(&world).await;
    for message in ["one", "two", "three"] {
        world.send(&id, message).await;
    }
    let queue = world.view(&id).await.queue;
    let [one, two, three] = [0, 1, 2].map(|n| queue[n].id.clone());
    let place = async |id_: &QueuedId, before: Option<&QueuedId>| {
        let engine = &world.app.engine;
        let moved = engine.queue_move(&world.app, &id, id_, before.cloned());
        moved.await?;
        let view = world.view(&id).await;
        Ok::<_, RpcError>(
            queued(&view)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        place(&three, Some(&one)).await.unwrap(),
        ["three", "one", "two"]
    );
    assert_eq!(
        place(&three, Some(&three)).await.unwrap(),
        ["three", "one", "two"]
    );
    assert_eq!(place(&three, None).await.unwrap(), ["one", "two", "three"]);
    assert_eq!(
        place(&one, Some(&three)).await.unwrap(),
        ["two", "one", "three"]
    );
    let gone = place(&one, Some(&"nope".into())).await;
    assert!(is_refused(gone, ErrorCode::Conflict));
    let gone = place(&"nope".into(), Some(&two)).await;
    assert!(is_refused(gone, ErrorCode::Conflict));
    assert_eq!(queued(&world.view(&id).await), ["two", "one", "three"]);
}

#[tokio::test]
async fn a_steer_the_agent_never_read_goes_back_to_the_queue() {
    let timing = Timing {
        stop_grace: Duration::from_millis(200),
        ..Timing::default()
    };
    let world = World::with(timing).await;
    let id = world.start("hang").await;
    let running = |view: &ThreadView| view.thread.status == ThreadStatus::Running;
    world.until(&id, running).await;
    world.send(&id, "waiting").await;
    let sent = world.deliver(&id, "listen", Delivery::Steer).await;
    sent.unwrap();
    assert_eq!(wrote(&world.view(&id).await).len(), 2);
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert_eq!(queued(&view), ["listen", "waiting"]);
    assert!(view.thread.queue_paused);
    assert_eq!(
        delivered(&view),
        [
            ("hang", MessageState::Sent),
            ("listen", MessageState::Cancelled)
        ]
    );
}

#[tokio::test]
async fn stop_holds_the_queue_until_it_is_resumed() {
    let world = World::new().await;
    let id = busy(&world).await;
    world.send(&id, "one").await;
    world.send(&id, "two").await;
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert!(view.thread.queue_paused);
    assert_eq!(queued(&view), ["one", "two"]);

    // What the user writes now is meant for now.
    let view = world.turn(&id, "now").await;
    assert_eq!(wrote(&view).last(), Some(&("now", false)));
    assert_eq!(queued(&view), ["one", "two"]);
    assert!(view.thread.queue_paused);

    let engine = &world.app.engine;
    engine.queue_resume(&world.app, &id).await.unwrap();
    let view = world.settled(&id).await;
    assert_eq!(view.queue, []);
    assert!(!view.thread.queue_paused);
    let last: Vec<&str> = wrote(&view).iter().rev().take(2).map(|(t, _)| *t).collect();
    assert_eq!(last, ["two", "one"]);
}

#[tokio::test]
async fn a_failed_turn_holds_the_queue() {
    let world = World::new().await;
    let id = world.start("run `sleep 0.3` then fail").await;
    world.send(&id, "next").await;
    let view = world.settled(&id).await;
    assert_eq!(view.thread.status, ThreadStatus::Failed);
    assert_eq!(queued(&view), ["next"]);
    assert!(view.thread.queue_paused);
}

#[tokio::test]
async fn queued_messages_can_be_edited_removed_and_sent_now() {
    let world = World::new().await;
    let id = busy(&world).await;
    for message in ["one", "two", "three"] {
        world.send(&id, message).await;
    }
    let (app, engine) = (&world.app, &world.app.engine);
    let queue = world.view(&id).await.queue;
    let [one, two, three] = [0, 1, 2].map(|n| queue[n].id.clone());

    let empty = engine.queue_edit(app, &id, &one, text(" ")).await;
    assert!(is_refused(empty, ErrorCode::Invalid));
    let long = "é".repeat(MAX_MESSAGE_CHARS + 1);
    let long = engine.queue_edit(app, &id, &one, text(&long)).await;
    assert!(is_refused(long, ErrorCode::Invalid));
    engine
        .queue_edit(app, &id, &one, text("first"))
        .await
        .unwrap();
    engine.queue_remove(app, &id, &two).await.unwrap();
    let again = engine.queue_remove(app, &id, &two).await;
    assert!(is_refused(again, ErrorCode::Conflict));
    assert_eq!(queued(&world.view(&id).await), ["first", "three"]);

    engine.queue_send_now(app, &id, &three).await.unwrap();
    let view = world.view(&id).await;
    assert_eq!(queued(&view), ["first"]);
    assert_eq!(wrote(&view).last(), Some(&("three", true)), "it steers");
    let noted = |view: &ThreadView| said(view).contains(&"Noted: three");
    world.until(&id, noted).await;
    let view = world.enough(&id).await;
    assert_eq!(wrote(&view).last(), Some(&("first", false)));

    // With an idle agent, it starts a turn even if the queue is held.
    world.send(&id, "endless").await;
    world.send(&id, "held").await;
    world.interrupt(&id).await;
    let held = world.settled(&id).await.queue[0].id.clone();
    engine.queue_send_now(app, &id, &held).await.unwrap();
    let view = world.settled(&id).await;
    assert_eq!(wrote(&view).last(), Some(&("held", false)));
    assert_eq!(view.queue, []);
}

#[tokio::test]
async fn a_message_sent_during_the_last_snapshot_waits_for_it() {
    let world = World::new().await;
    world.slow_snapshots(0.5);
    let id = world.start("edit one.md").await;
    let measuring = |view: &ThreadView| {
        let turn = &view.turns[0];
        turn.status == TurnStatus::Completed && turn.checkpoint == Checkpoint::Pending
    };
    world.until(&id, measuring).await;
    world.send(&id, "edit two.md").await;
    let view = world.view(&id).await;
    assert_eq!(queued(&view), ["edit two.md"], "accepted, not started");
    let view = world.settled(&id).await;
    let one_file = |turn: &Turn| matches!(turn.checkpoint, Checkpoint::Ready { files: 1, .. });
    assert_eq!(view.turns.len(), 2);
    assert!(view.turns.iter().all(one_file), "{:#?}", view.turns);
}

#[tokio::test]
async fn a_message_sent_while_the_agent_stops_starts_after_it() {
    let world = World::new().await;
    let id = busy(&world).await;
    world.send(&id, "held").await;
    world.interrupt(&id).await;
    world.send(&id, "urgent").await;
    let view = world
        .until(&id, |view| {
            view.turns.len() == 2 && !view.thread.status.is_busy()
        })
        .await;
    assert_eq!(wrote(&view), [("endless", false), ("urgent", false)]);
    assert_eq!(queued(&view), ["held"]);
}

//! What clients see while an agent answers: nothing lost, nothing twice.

use crate::harness::*;
use rustycrew_proto::{rpc::*, *};

/// The whole answer of an `endless` turn that wrote `lines` lines.
fn endless(lines: usize) -> String {
    let all = (1..=lines).map(|line| format!("Line {line} é漢🦀.\n"));
    format!("{}Stopped after {lines} lines.", all.collect::<String>())
}

fn lines(view: &ThreadView) -> usize {
    let turn = view.turns.last().map(|turn| assistant_text(view, &turn.id));
    turn.map_or(0, |text| text.matches('\n').count())
}

#[tokio::test]
async fn a_client_that_reconnects_in_the_middle_of_an_answer_misses_nothing() {
    let world = World::new();
    let (server, first) = world.start().await;
    let project = world.add_project(&first).await;
    let thread = first
        .call(ThreadCreate {
            message: Some(message("endless")),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    let id = &thread.id;
    first.follow(id).await;
    let token = first.token.clone();
    let mut client = first;
    for _ in 0..5 {
        let known = lines(&client.view(id));
        client
            .until_in(id, "more of the answer", |view| {
                (lines(view) > known + 10).then_some(())
            })
            .await;
        let seen = lines(&client.view(id));
        drop(client);
        client = server.connect(&token).await.unwrap();
        let view = client.follow(id).await;
        assert!(lines(&view) >= seen, "{} < {seen}", lines(&view));
    }
    world.enough();
    let turn = client.turn_end(id, 1).await;
    let text = assistant_text(&client.view(id), &turn.id);
    let count = text.matches('\n').count();
    assert!(count > 50);
    assert_eq!(text, endless(count));
    let other = server.connect(&token).await.unwrap();
    client.check_copy(&other, id).await;
}

#[tokio::test]
async fn two_clients_see_the_same_thread() {
    let world = World::new();
    let (server, desk) = world.start().await;
    let phone = server.pair(&world, false).await;
    let project = world.add_project(&desk).await;
    let thread = desk
        .call(thread_in(&project, ACP, PermissionMode::Supervised))
        .await;
    let id = &thread.id;
    phone
        .until("the new thread to appear", |state| {
            state.thread(id).map(|_| ())
        })
        .await;
    desk.follow(id).await;
    phone.follow(id).await;
    desk.call(MessageSend {
        thread_id: id.clone(),
        client_key: "k".into(),
        message: message("endless then edit notes.md"),
        delivery: Delivery::Queue,
    })
    .await;
    for client in [&desk, &phone] {
        client
            .until_in(id, "the answer", |view| (lines(view) > 10).then_some(()))
            .await;
    }
    world.enough();
    let request = phone.request(id).await;
    assert_eq!(desk.request(id).await, request);
    // Either of them may answer, and the question goes away on both.
    phone
        .call(RequestRespond {
            thread_id: id.clone(),
            request_id: request.id,
            answer: RequestAnswer::Allow {
                scope: AllowScope::Once,
            },
            within_ms: None,
        })
        .await;
    for client in [&desk, &phone] {
        let turn = client.turn_end(id, 1).await;
        assert_eq!(turn.status, TurnStatus::Completed);
        assert!(client.view(id).requests.is_empty());
    }
    let third = server.pair(&world, false).await;
    desk.check_copy(&third, id).await;
    phone.check_copy(&third, id).await;
}

#[tokio::test]
async fn a_thread_of_five_thousand_rows_opens_by_pages() {
    const ROWS: usize = 5000;
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message(&format!("rows {ROWS}"))),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    let id = &thread.id;
    client
        .until("the end of the turn", |state| {
            let thread = state.thread(id)?;
            thread.last_turn_ended_at.map(|_| ())
        })
        .await;
    let reader = server.pair(&world, false).await;
    let view = reader.follow(id).await;
    assert!(view.has_older);
    assert!(view.items.len() <= 200, "{}", view.items.len());

    let mut items = view.items;
    let mut has_older = true;
    while has_older {
        let page = reader
            .call(ItemsBefore {
                thread_id: id.clone(),
                ordinal: items[0].ordinal,
                limit: 200,
            })
            .await;
        assert!(!page.items.is_empty());
        has_older = page.has_older;
        items.splice(0..0, page.items);
    }
    let texts: Vec<&str> = items
        .iter()
        .filter_map(|item| match &item.body {
            ItemBody::Assistant { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let expected: Vec<String> = (1..=ROWS).map(|row| format!("Row {row}")).collect();
    assert_eq!(texts, expected);

    // Still as usable as a short one.
    reader
        .call(MessageSend {
            thread_id: id.clone(),
            client_key: "k".into(),
            message: message("hello"),
            delivery: Delivery::Queue,
        })
        .await;
    let turn = reader.turn_end(id, 2).await;
    assert_eq!(
        assistant_text(&reader.view(id), &turn.id),
        "You said: hello"
    );
}

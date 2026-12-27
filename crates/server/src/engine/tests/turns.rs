//! What happens in a turn that nobody stops.

use super::*;
use rustycrew_proto::PermissionMode::*;

/// Applies changes the way a client does.
pub(super) fn follow(view: &mut ThreadView, seq: u64, change: ThreadChange) {
    assert_eq!(seq, view.seq + 1, "no change is lost or sent twice");
    view.seq = seq;
    match change {
        ThreadChange::Turn { turn } => match view.turns.iter_mut().find(|t| t.id == turn.id) {
            Some(known) => *known = turn,
            None => view.turns.push(turn),
        },
        ThreadChange::Item { item } => match view.items.iter_mut().find(|i| i.id == item.id) {
            Some(known) => *known = item,
            None => view.items.push(item),
        },
        ThreadChange::Append { item_id, text } => {
            let item = view.items.iter_mut().find(|item| item.id == item_id);
            match &mut item.expect("text goes to a known row").body {
                ItemBody::Assistant { text: known, .. }
                | ItemBody::Reasoning { text: known, .. } => known.push_str(&text),
                ItemBody::Tool(call) => call.output.push_str(&text),
                other => panic!("text for {other:?}"),
            }
        }
        ThreadChange::ItemsRemoved { ids } => {
            view.items.retain(|item| !ids.contains(&item.id));
            view.crew.forget(&ids);
        }
        ThreadChange::TurnsRemoved { ids } => view.turns.retain(|turn| !ids.contains(&turn.id)),
        ThreadChange::Request { request } => view.requests.push(request),
        ThreadChange::RequestClosed { id } => view.requests.retain(|request| request.id != id),
        ThreadChange::Queue { queue } => view.queue = queue,
        ThreadChange::Crew { crew } => view.crew.apply(crew),
        ThreadChange::Unknown => panic!("a change this version does not know"),
    }
}

#[tokio::test]
async fn a_turn_and_what_clients_see_of_it() {
    let world = World::new().await;
    let new = world.options(FullAccess, None);
    let thread = world.create(new).await.unwrap();
    assert_eq!(
        (thread.status, &*thread.title),
        (ThreadStatus::Idle, "New thread")
    );
    assert_eq!(thread.workspace.branch.as_deref(), Some("main"));

    let (client, mut frames) = world.app.hub.connect();
    let engine = &world.app.engine;
    let mut seen = engine
        .view(&world.app, &thread.id, Some(client))
        .await
        .unwrap();
    world.send(&thread.id, "Please edit the notes").await;
    world.settled(&thread.id).await;
    // The agent tells how full its memory is when it is done.
    let view = world
        .until(&thread.id, |view| view.thread.context.is_some())
        .await;
    while seen.seq < view.seq {
        match frames.recv().await.unwrap() {
            ServerFrame::Thread { seq, change, .. } => follow(&mut seen, seq, change),
            ServerFrame::Shell {
                change: ShellChange::Thread { thread },
            } => seen.thread = thread,
            _ => {}
        }
    }
    assert_eq!(seen.items, view.items);
    assert_eq!(seen.turns, view.turns);

    assert_eq!(view.thread.title, "Please edit the notes");
    assert!(view.thread.is_unread());
    assert_eq!(wrote(&view), [("Please edit the notes", false)]);
    assert_eq!(said(&view), ["Done."]);
    assert_eq!(tools(&view)[0].status, ToolStatus::Completed);
    let [turn] = &*view.turns else {
        panic!("one turn: {:#?}", view.turns);
    };
    assert_eq!((turn.ordinal, turn.status), (1, TurnStatus::Completed));
    assert!(turn.usage.as_ref().is_some_and(|usage| usage.output > 0));
    let ready = Checkpoint::Ready {
        files: 1,
        additions: 3,
        deletions: 0,
    };
    assert_eq!(turn.checkpoint, ready);
    assert!(world.file("notes.md").unwrap().contains("Écrit"));
}

#[tokio::test]
async fn an_approval_is_allowed_once_or_denied_with_a_reason() {
    let world = World::new().await;
    let id = world.start_in(Supervised, "edit one.md").await;
    let request = world.request(&id).await;
    assert!(matches!(&request.body, RequestBody::Approval { .. }));
    assert_eq!(
        world.view(&id).await.thread.status,
        ThreadStatus::NeedsApproval
    );
    assert_eq!(
        world.file("one.md"),
        None,
        "nothing happens before the answer"
    );

    let wrong = RequestAnswer::Answers {
        answers: BTreeMap::new(),
    };
    assert!(is_refused(
        world.respond(&request, wrong).await,
        ErrorCode::Invalid
    ));
    let allow = RequestAnswer::Allow {
        scope: AllowScope::Once,
    };
    let (first, second) = tokio::join!(
        world.respond(&request, allow.clone()),
        world.respond(&request, allow.clone()),
    );
    first.unwrap();
    assert!(is_refused(second, ErrorCode::Conflict), "one answer counts");
    let view = world.settled(&id).await;
    assert_eq!(view.turns[0].status, TurnStatus::Completed);
    assert!(world.file("one.md").is_some());

    world.send(&id, "edit two.md").await;
    let request = world.request(&id).await;
    let feedback = Some("not this one".to_owned());
    let deny = RequestAnswer::Deny { feedback };
    world.respond(&request, deny).await.unwrap();
    let view = world.settled(&id).await;
    assert_eq!(world.file("two.md"), None);
    assert!(said(&view).last().unwrap().contains("not this one"));
    assert_eq!(tools(&view).last().unwrap().status, ToolStatus::Cancelled);
    let empty = Checkpoint::Ready {
        files: 0,
        additions: 0,
        deletions: 0,
    };
    assert_eq!(view.turns[1].checkpoint, empty);
}

#[tokio::test]
async fn questions_are_answered() {
    let world = World::new().await;
    let id = world.start("ask me").await;
    let request = world.request(&id).await;
    assert_eq!(
        world.view(&id).await.thread.status,
        ThreadStatus::NeedsAnswer
    );
    let RequestBody::Questions { questions } = &request.body else {
        panic!("{request:?}");
    };
    let unknown = RequestAnswer::Answers {
        answers: BTreeMap::from([("nobody asked this".into(), vec!["x".into()])]),
    };
    assert!(is_refused(
        world.respond(&request, unknown).await,
        ErrorCode::Invalid
    ));
    let answers = questions.iter().zip(["SQLite", "Lints"]);
    let answers = RequestAnswer::Answers {
        answers: answers
            .map(|(question, answer)| (question.id.clone(), vec![answer.to_owned()]))
            .collect(),
    };
    world.respond(&request, answers).await.unwrap();
    let view = world.settled(&id).await;
    let answer = said(&view).last().unwrap().to_string();
    assert!(
        answer.contains("SQLite") && answer.contains("Lints"),
        "{answer}"
    );
    let kept = view.items.iter().find_map(|item| match &item.body {
        ItemBody::Answered { questions, answers } => Some((questions, answers)),
        _ => None,
    });
    let (kept, answers) = kept.expect("questions stay in the conversation");
    assert_eq!(kept, questions);
    assert_eq!(answers[&questions[0].id], ["SQLite"]);
}

#[tokio::test]
async fn approving_a_plan_leaves_plan_mode_in_the_chosen_mode() {
    let world = World::new().await;
    let mut new = world.options(Supervised, Some("plan the notes"));
    new.config.plan = true;
    let id = world.create(new).await.unwrap().id;
    let request = world.request(&id).await;
    let feedback = "more detail".to_owned();
    let reject = RequestAnswer::RejectPlan { feedback };
    world.respond(&request, reject).await.unwrap();
    let view = world.settled(&id).await;
    assert!(said(&view).last().unwrap().contains("more detail"));
    assert!(view.thread.config.plan);

    world.send(&id, "plan again").await;
    let request = world.request(&id).await;
    let approve = RequestAnswer::ApprovePlan { mode: AcceptEdits };
    world.respond(&request, approve).await.unwrap();
    let view = world.settled(&id).await;
    assert_eq!(view.thread.config.mode, AcceptEdits);
    assert!(!view.thread.config.plan);
    assert!(
        world.file("notes.md").is_some(),
        "edits need no approval now"
    );
}

#[tokio::test]
async fn a_failed_turn_tells_why_and_the_next_one_works() {
    let world = World::new().await;
    let id = world.start("fail now").await;
    let view = world.settled(&id).await;
    assert_eq!(view.thread.status, ThreadStatus::Failed);
    let error = view.turns[0].error.as_deref().unwrap();
    assert!(error.contains("asked to fail"), "{error}");
    let failure = view.turns[0].failure.as_ref();
    assert!(failure.is_some_and(|failure| failure.retry_at.is_none()));
    let view = world.turn(&id, "history").await;
    assert_eq!(view.thread.status, ThreadStatus::Idle);
    assert_eq!(statuses(&view), [TurnStatus::Failed, TurnStatus::Completed]);
}

#[tokio::test]
async fn a_crash_ends_the_turn_and_the_conversation_goes_on() {
    let world = World::new().await;
    let id = world.start("crash please").await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Failed]);
    assert!(view.turns[0].error.is_some());
    let view = world.turn(&id, "history").await;
    let answer = *said(&view).last().unwrap();
    assert!(answer.contains("1. crash please"), "resumed: {answer}");
    assert!(notices(&view).is_empty(), "{:?}", notices(&view));
}

#[tokio::test]
async fn an_agent_that_cannot_start_fails_the_turn() {
    let world = World::new().await;
    let id = world.start("hello").await;
    world.settled(&id).await;

    let missing = world.dir.path().join("not here");
    world
        .set(|settings| {
            settings.agents.get_mut(&"fake".into()).unwrap().command =
                missing.to_str().unwrap().into();
        })
        .await;
    let view = world.turn(&id, "again").await;
    let error = view.turns[1].error.as_deref().unwrap();
    assert!(error.contains("not installed"), "{error}");

    world
        .set(|settings| settings.agents.get_mut(&"fake".into()).unwrap().enabled = false)
        .await;
    let view = world.turn(&id, "again").await;
    let error = view.turns[2].error.as_deref().unwrap();
    assert!(error.contains("turned off"), "{error}");
    assert_eq!(wrote(&view).len(), 3);
}

#[tokio::test]
async fn a_folder_that_disappeared_fails_the_turn() {
    let mut world = World::new().await;
    let id = world.start("hello").await;
    world.settled(&id).await;
    if cfg!(windows) {
        // Nobody can move the folder that a program works in.
        world.restart().await;
    }
    std::fs::rename(world.folder(), world.dir.path().join("moved")).unwrap();
    let view = world.turn(&id, "again").await;
    let turn = &view.turns[1];
    assert!(turn.error.as_deref().unwrap().contains("no longer exists"));
    assert_eq!(turn.checkpoint, Checkpoint::Unavailable);
    let new = world.options(FullAccess, None);
    assert!(is_refused(world.create(new).await, ErrorCode::Invalid));
}

#[tokio::test]
async fn a_folder_without_git_works_without_snapshots() {
    let world = World::new().await;
    std::fs::remove_dir_all(world.folder().join(".git")).unwrap();
    let id = world.start("edit").await;
    let view = world.settled(&id).await;
    assert_eq!(view.turns[0].status, TurnStatus::Completed);
    assert_eq!(view.turns[0].checkpoint, Checkpoint::Unavailable);
    let restore = world.revert(&id, &view.turns[0], true).await;
    assert!(is_refused(restore, ErrorCode::Invalid));
    assert_eq!(world.view(&id).await.turns.len(), 1, "nothing was cut");
}

#[tokio::test]
async fn attachments_and_comments_reach_the_agent() {
    let world = World::new().await;
    let attachment = Attachment {
        id: "att_1".into(),
        name: "schéma.png".into(),
        mime: "image/png".into(),
        size: 3,
    };
    let path = world.app.config.attachment(&attachment.id);
    std::fs::write(&path, [1, 2, 3]).unwrap();
    let store = &world.app.store;
    store.attachment_add(&attachment, now()).await.unwrap();
    let message = MessageInput {
        text: "Look".into(),
        attachments: vec![attachment.id.clone()],
        comments: vec![ReviewComment {
            path: "src/a.rs".into(),
            start_line: 3,
            end_line: 4,
            excerpt: "let a = 1;".into(),
            text: "Why?".into(),
        }],
        fresh: false,
    };
    let mut new = world.options(FullAccess, None);
    new.message = Some(message);
    let id = world.create(new).await.unwrap().id;
    let view = world.settled(&id).await;
    let answer = said(&view)[0];
    for part in [
        "Look",
        path.to_str().unwrap(),
        "src/a.rs",
        "lines 3-4",
        "let a = 1;",
        "Why?",
    ] {
        assert!(answer.contains(part), "{part} is not in {answer}");
    }

    let unknown = MessageInput {
        attachments: vec!["att_2".into()],
        ..MessageInput::default()
    };
    let engine = &world.app.engine;
    let sent = engine
        .send(&world.app, &id, "key", unknown, Delivery::Queue)
        .await;
    assert!(is_refused(sent, ErrorCode::Invalid));
}

#[tokio::test]
async fn an_agent_may_start_a_turn_by_itself() {
    let world = World::new().await;
    let id = world.start("background work").await;
    let view = world
        .until(&id, |view| {
            view.turns.len() == 2 && !view.thread.status.is_busy()
        })
        .await;
    assert_eq!(wrote(&view).len(), 1);
    assert_eq!(said(&view).last(), Some(&"The background task is done."));
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Completed; 2]);
    let last = view.items.last().unwrap();
    assert_eq!(last.turn_id.as_ref(), Some(&view.turns[1].id));
}

#[tokio::test]
async fn rows_of_a_subagent_belong_to_its_call() {
    let world = World::new().await;
    let id = world.start("subagent").await;
    let view = world.settled(&id).await;
    let nested: Vec<&Item> = view
        .items
        .iter()
        .filter(|item| item.parent_id.is_some())
        .collect();
    assert!(!nested.is_empty());
    let call = view
        .items
        .iter()
        .find(|item| Some(&item.id) == nested[0].parent_id.as_ref());
    assert!(matches!(&call.unwrap().body, ItemBody::Tool(_)));
}

#[tokio::test]
async fn settings_change_between_turns_and_the_mode_at_once() {
    let world = World::new().await;
    let id = world.start("status").await;
    let first = said(&world.settled(&id).await)[0].to_owned();
    let mut config = config(FullAccess);
    config.model = Some("small".into());
    config.effort = Some(String::new());
    let patch = ThreadPatch {
        config: Some(config),
        ..ThreadPatch::default()
    };
    let thread = world.update(&id, patch).await.unwrap();
    assert_eq!(thread.config.effort, None, "empty means the default");
    let view = world.turn(&id, "status").await;
    let second = *said(&view).last().unwrap();
    assert!(
        second.contains("small") && !first.contains("small"),
        "{second}"
    );
    assert_eq!(view.turns[1].config.model.as_deref(), Some("small"));

    // Waits for an approval, then edits a second file without asking.
    let mut supervised = view.thread.config.clone();
    supervised.mode = Supervised;
    let patch = |config: &RunConfig| ThreadPatch {
        config: Some(config.clone()),
        ..ThreadPatch::default()
    };
    world.update(&id, patch(&supervised)).await.unwrap();
    world.send(&id, "run `true` then edit").await;
    let request = world.request(&id).await;
    supervised.mode = AcceptEdits;
    world.update(&id, patch(&supervised)).await.unwrap();
    let allow = RequestAnswer::Allow {
        scope: AllowScope::Once,
    };
    world.respond(&request, allow).await.unwrap();
    world.settled(&id).await;
    assert!(world.file("notes.md").is_some());
}

#[tokio::test]
async fn a_mode_chosen_while_the_agent_starts_counts() {
    let world = World::new().await;
    let id = world.start_in(FullAccess, "edit").await;
    let patch = ThreadPatch {
        config: Some(config(Supervised)),
        ..ThreadPatch::default()
    };
    let thread = world.update(&id, patch).await.unwrap();
    assert_eq!(thread.status, ThreadStatus::Starting);
    world.request(&id).await;
    assert_eq!(world.file("notes.md"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn twenty_threads_at_once() {
    let world = World::new().await;
    let start = |n: usize| {
        let world = &world;
        async move { world.start(&format!("edit file{n}.md then history")).await }
    };
    let ids = join_all((0..20).map(start)).await;
    for (n, id) in ids.iter().enumerate() {
        let view = world.settled(id).await;
        assert_eq!(statuses(&view), [TurnStatus::Completed], "{n}");
        let answer = *said(&view).last().unwrap();
        let own = format!("Prompts so far:\n\n1. edit file{n}.md then history\n");
        assert_eq!(answer, own, "threads do not mix");
        assert!(world.file(&format!("file{n}.md")).is_some());
    }
}

#[tokio::test]
async fn an_answer_that_the_agent_has_is_no_failure_when_the_disk_is_full() {
    let world = World::new().await;
    let id = world.start_in(Supervised, "edit").await;
    let request = world.request(&id).await;
    let database = rusqlite::Connection::open(world.dir.path().join("data/rustycrew.sqlite"));
    let database = database.unwrap();
    database
        .execute_batch(
            "CREATE TRIGGER full_items BEFORE INSERT ON items
             BEGIN SELECT RAISE(ABORT, 'full'); END;
             CREATE TRIGGER full_requests BEFORE DELETE ON requests
             BEGIN SELECT RAISE(ABORT, 'full'); END;",
        )
        .unwrap();
    let deny = || RequestAnswer::Deny { feedback: None };
    assert_eq!(world.respond(&request, deny()).await, Ok(()));
    let again = world.respond(&request, deny()).await.unwrap_err();
    assert!(
        matches!(again.code, ErrorCode::Conflict | ErrorCode::NotFound),
        "{again:?}"
    );
}

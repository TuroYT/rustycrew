//! Every way a turn can be cut short.

use super::*;

fn quick() -> Timing {
    Timing {
        stop_grace: Duration::from_millis(200),
        ..Timing::default()
    }
}

fn is_streaming(view: &ThreadView) -> bool {
    !said(view).is_empty()
}

fn is_running(view: &ThreadView) -> bool {
    view.thread.status == ThreadStatus::Running
}

#[tokio::test]
async fn stop_ends_a_turn_that_streams() {
    let world = World::new().await;
    let id = world.start("endless").await;
    world.until(&id, is_streaming).await;
    world.interrupt(&id).await;
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    assert_eq!(view.turns[0].error, None);
    assert!(!view.thread.is_unread(), "the user was there");
    assert!(said(&view)[0].starts_with("Line 1 "), "the text stays");
    world.interrupt(&id).await;
    let view = world.turn(&id, "history").await;
    assert!(said(&view).last().unwrap().contains("1. endless"));
}

#[tokio::test]
async fn stop_closes_an_open_request() {
    let world = World::new().await;
    let id = world.start_in(PermissionMode::Supervised, "edit").await;
    let request = world.request(&id).await;
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    assert_ne!(tools(&view)[0].status, ToolStatus::Completed);
    let late = world.respond(
        &request,
        RequestAnswer::Allow {
            scope: AllowScope::Once,
        },
    );
    assert!(is_refused(late.await, ErrorCode::Conflict));
    assert_eq!(world.file("notes.md"), None);
}

#[tokio::test]
async fn an_agent_that_ignores_stop_is_killed() {
    let world = World::with(quick()).await;
    let id = world.start("hang").await;
    world.until(&id, is_running).await;
    let stopped = Instant::now();
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert!(stopped.elapsed() >= quick().stop_grace);
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    let [(NoticeLevel::Warning, notice)] = notices(&view)[..] else {
        panic!("{:?}", notices(&view));
    };
    assert!(notice.contains("process was ended"));
    let view = world.turn(&id, "history").await;
    assert!(said(&view).last().unwrap().contains("1. hang"), "resumed");
}

#[tokio::test]
async fn stop_before_the_agent_runs_ends_the_setup() {
    let mut world = World::new().await;
    world.set_actions(&["echo begun; sleep 30"]).await;
    let mut new = world.options(PermissionMode::FullAccess, Some("hello"));
    new.workspace = WorkspaceKind::Worktree;
    let id = world.create(new).await.unwrap().id;
    let steps = |view: &ThreadView| -> Vec<SetupState> {
        let ItemBody::Setup { steps, .. } = &view.items[1].body else {
            panic!("{view:#?}");
        };
        steps.iter().map(|step| step.state).collect()
    };
    let begun = |view: &ThreadView| {
        let last = view.items.get(1).map(|item| &item.body);
        matches!(last, Some(ItemBody::Setup { output, .. }) if output.contains("\nbegun"))
    };
    let view = world.until(&id, begun).await;
    assert_eq!(view.thread.reason, Some(StatusReason::SettingUp));
    assert_eq!(view.thread.status, ThreadStatus::Starting);
    let stopped = Instant::now();
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert!(stopped.elapsed() < Duration::from_secs(10));
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    assert_eq!(view.thread.reason, None);
    let (done, skipped) = (SetupState::Done, SetupState::Skipped);
    assert_eq!(steps(&view), [done, done, SetupState::Failed, skipped]);
    let view = world.turn(&id, "hello again").await;
    assert_eq!(view.turns[1].status, TurnStatus::Completed);
}

#[tokio::test]
async fn stop_while_the_worktree_is_created_keeps_it() {
    let world = World::new().await;
    let mut new = world.options(PermissionMode::FullAccess, Some("hello"));
    new.workspace = WorkspaceKind::Worktree;
    let id = world.create(new).await.unwrap().id;
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    assert!(
        Path::new(&view.thread.workspace.path)
            .join("README.md")
            .is_file()
    );
    assert!(
        view.thread.workspace.branch.is_some(),
        "the thread knows it"
    );
}

#[tokio::test]
async fn shutdown_ends_everything_and_the_conversation_survives() {
    // Whatever the machine is busy with: the time limit is not what this is about.
    let timing = Timing {
        last_job: PATIENCE,
        ..Timing::default()
    };
    let mut world = World::with(timing).await;
    let id = world.start("endless").await;
    world.until(&id, is_streaming).await;
    world.send(&id, "later").await;
    let approving = world.start_in(PermissionMode::Supervised, "edit").await;
    world.request(&approving).await;
    let old = world.app.clone();
    world.restart().await;
    let refused = old
        .engine
        .send(&old, &id, "key", text("x"), Delivery::Queue)
        .await;
    assert!(is_refused(refused, ErrorCode::Conflict));

    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    assert!(
        said(&view)[0].contains("Line 1 "),
        "streamed text was saved"
    );
    assert!(view.thread.queue_paused);
    assert_eq!(view.queue.len(), 1);
    let ready = matches!(view.turns[0].checkpoint, Checkpoint::Ready { .. });
    assert!(ready, "{:?}", view.turns[0].checkpoint);
    let other = world.settled(&approving).await;
    assert_eq!(statuses(&other), [TurnStatus::Interrupted]);

    let view = world.turn(&id, "history").await;
    assert!(
        said(&view).last().unwrap().contains("1. endless"),
        "resumed"
    );
    assert_eq!(view.queue.len(), 1, "still held");
}

/// The first server vanishes without a word, as after a power cut.
#[test]
fn a_new_server_cleans_up_after_one_that_vanished() {
    let runtime = || tokio::runtime::Runtime::new().unwrap();
    let first = runtime();
    let (mut world, id) = first.block_on(async {
        let world = World::new().await;
        let id = world.start_in(PermissionMode::Supervised, "edit").await;
        world.request(&id).await;
        world.send(&id, "later").await;
        (world, id)
    });
    first.shutdown_timeout(Duration::from_secs(5));
    runtime().block_on(async {
        let data = world.dir.path().join("data");
        world.app = open_app(data, Timing::default());
        Engine::start(&world.app).await.unwrap();
        let view = world.settled(&id).await;
        assert_eq!(view.thread.status, ThreadStatus::Idle);
        assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
        assert!(view.thread.queue_paused);
        let view = world.turn(&id, "history").await;
        assert!(said(&view).last().unwrap().contains("1. edit"));
    });
}

#[tokio::test]
async fn an_idle_agent_ends_and_comes_back() {
    let timing = Timing {
        idle: Duration::from_millis(100),
        ..Timing::default()
    };
    let world = World::with(timing).await;
    let id = world.start("hello").await;
    world.settled(&id).await;
    let deadline = Instant::now() + PATIENCE;
    while !lock(&world.app.engine.actors).mailboxes.is_empty() {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let view = world.turn(&id, "history").await;
    assert!(said(&view).last().unwrap().contains("1. hello"));
}

#[tokio::test]
async fn restarting_the_session_ends_the_turn() {
    let world = World::new().await;
    let id = world.start("endless").await;
    world.until(&id, is_streaming).await;
    let engine = &world.app.engine;
    engine.restart_session(&world.app, &id).await.unwrap();
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    let view = world.turn(&id, "history").await;
    assert!(said(&view).last().unwrap().contains("1. endless"));
}

/// The fake agent has no browser, so a session that was started for one says so.
#[tokio::test]
async fn a_switch_of_claude_code_applies_from_the_next_message() {
    let told = |view: &ThreadView| {
        let warned = |item: &&Item| match &item.body {
            ItemBody::Notice { text, .. } => text.contains("Claude in Chrome"),
            _ => false,
        };
        view.items.iter().filter(warned).count()
    };
    let world = World::new().await;
    let turn_chrome = async |on: bool| {
        world
            .set(|settings| settings.agents.get_mut(&"fake".into()).unwrap().chrome = on)
            .await;
    };
    let id = world.start("hello").await;
    assert_eq!(told(&world.settled(&id).await), 0);
    turn_chrome(true).await;
    let view = world.turn(&id, "history").await;
    assert_eq!(told(&view), 1);
    assert_eq!(statuses(&view), [TurnStatus::Completed; 2]);
    assert!(said(&view).last().unwrap().contains("1. hello"));
    assert_eq!(told(&world.turn(&id, "hello").await), 1, "the same session");
    turn_chrome(false).await;
    assert_eq!(told(&world.turn(&id, "hello").await), 1);
}

#[tokio::test]
async fn shutdown_does_not_wait_forever_for_a_snapshot() {
    let timing = Timing {
        last_job: Duration::from_millis(50),
        ..Timing::default()
    };
    let mut world = World::with(timing).await;
    world.slow_snapshots(3.0);
    let id = world.start("edit").await;
    world
        .until(&id, |view| view.turns[0].status == TurnStatus::Completed)
        .await;
    world.restart().await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Completed]);
    assert_eq!(view.turns[0].checkpoint, Checkpoint::Unavailable);
}

#[tokio::test]
async fn shutdown_while_the_worktree_is_created_keeps_it() {
    let timing = Timing {
        last_job: PATIENCE,
        ..Timing::default()
    };
    let mut world = World::with(timing).await;
    let mut new = world.options(PermissionMode::FullAccess, Some("hello"));
    new.workspace = WorkspaceKind::Worktree;
    let id = world.create(new).await.unwrap().id;
    world.restart().await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    let workspace = view.thread.workspace;
    assert_eq!(workspace.branch.as_deref(), Some("crew/hello"));
    assert!(Path::new(&workspace.path).join("README.md").is_file());
}

#[tokio::test]
async fn a_thread_whose_task_was_lost_can_be_stopped_and_used_again() {
    let world = World::new().await;
    let id = world.start_in(PermissionMode::Supervised, "edit").await;
    world.request(&id).await;
    world.send(&id, "later").await;
    let steer = world.deliver(&id, "unread", Delivery::Steer).await;
    steer.unwrap();
    let bug: Op = Box::new(|_| Box::pin(async { panic!("a bug, on purpose") }));
    world.app.engine.post(&world.app, &id, bug).unwrap();
    // The first call after it may still reach the lost task.
    let _ = world.app.engine.interrupt(&world.app, &id).await;
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    assert_eq!(view.turns[0].checkpoint, Checkpoint::Unavailable);
    let queue: Vec<&str> = view.queue.iter().map(|m| &*m.text).collect();
    assert_eq!(queue, ["unread", "later"], "nobody read the first one");
    assert!(view.thread.queue_paused);
    let view = world.turn(&id, "history").await;
    assert!(said(&view).last().unwrap().contains("1. edit"), "resumed");
}

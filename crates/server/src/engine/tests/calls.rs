//! Changes outside turns.

use super::*;
use rustycrew_proto::PermissionMode::*;

impl World {
    async fn idle_thread(&self) -> ThreadId {
        let new = self.options(FullAccess, None);
        self.create(new).await.unwrap().id
    }
}

#[tokio::test]
async fn bad_messages_create_nothing() {
    let world = World::new().await;
    let new = world.options(FullAccess, Some(" \n"));
    assert!(is_refused(world.create(new).await, ErrorCode::Invalid));
    let mut new = world.options(FullAccess, Some("hello"));
    new.title = Some("  ".into());
    assert!(is_refused(world.create(new).await, ErrorCode::Invalid));
    let mut new = world.options(FullAccess, Some("hello"));
    new.project_id = "nope".into();
    assert!(is_refused(world.create(new).await, ErrorCode::NotFound));
    assert_eq!(world.app.store.threads(false).await.unwrap(), []);
}

#[tokio::test]
async fn threads_are_renamed_pinned_settled_and_archived() {
    let world = World::new().await;
    let id = world.idle_thread().await;
    let title = |title: String| ThreadPatch {
        title: Some(title),
        ..ThreadPatch::default()
    };
    let empty = world.update(&id, title("\t ".into())).await;
    assert!(is_refused(empty, ErrorCode::Invalid));
    let thread = world.update(&id, title("é".repeat(201))).await.unwrap();
    assert_eq!(thread.title, "é".repeat(200));
    let patch = ThreadPatch {
        title: Some("Two\n lines".into()),
        settled: Some(true),
        archived: Some(true),
        ..ThreadPatch::default()
    };
    let thread = world.update(&id, patch).await.unwrap();
    assert_eq!(thread.title, "Two lines");
    assert!(thread.settled_at.is_some() && thread.archived_at.is_some());
    let sent = world.deliver(&id, "hello", Delivery::Queue).await;
    assert!(is_refused(sent, ErrorCode::Conflict));

    let restore = ThreadPatch {
        archived: Some(false),
        ..ThreadPatch::default()
    };
    world.update(&id, restore).await.unwrap();
    let view = world.turn(&id, "hello").await;
    assert_eq!(view.thread.settled_at, None, "a message brings it back");
    assert_eq!(view.thread.title, "Two lines", "the user chose this title");
    assert_eq!(
        view.thread,
        world.app.store.thread(&id).await.unwrap().unwrap()
    );

    world.send(&id, "endless").await;
    let archive = ThreadPatch {
        archived: Some(true),
        ..ThreadPatch::default()
    };
    let refused = world.update(&id, archive.clone()).await;
    assert!(is_refused(refused, ErrorCode::Conflict));
    world.interrupt(&id).await;
    world.settled(&id).await;
    world.update(&id, archive).await.unwrap();
}

#[tokio::test]
async fn a_thread_can_be_archived_before_its_last_snapshot_is_done() {
    let world = World::new().await;
    world.slow_snapshots(0.5);
    let id = world.start("edit").await;
    let view = world
        .until(&id, |view| view.turns[0].status == TurnStatus::Completed)
        .await;
    assert_eq!(view.turns[0].checkpoint, Checkpoint::Pending);
    let archive = ThreadPatch {
        archived: Some(true),
        ..ThreadPatch::default()
    };
    world.update(&id, archive).await.unwrap();
    let view = world.settled(&id).await;
    assert!(view.thread.archived_at.is_some());
    assert!(matches!(
        view.turns[0].checkpoint,
        Checkpoint::Ready { files: 1, .. }
    ));
}

#[tokio::test]
async fn touch_changes_a_thread_but_not_its_status() {
    let world = World::new().await;
    let id = world.idle_thread().await;
    let engine = &world.app.engine;
    let branch = String::from("feature");
    let thread = engine
        .touch(&world.app, &id, |thread| {
            thread.workspace.branch = Some(branch.clone());
            thread.status = ThreadStatus::Running;
            thread.id = "another".into();
        })
        .await
        .unwrap();
    assert_eq!(thread.workspace.branch.as_deref(), Some("feature"));
    assert_eq!((&thread.id, thread.status), (&id, ThreadStatus::Idle));
    assert_eq!(world.view(&id).await.thread, thread);
    let gone = engine.touch(&world.app, &"none".into(), |_| {}).await;
    assert!(is_refused(gone, ErrorCode::NotFound));
}

#[tokio::test]
async fn waiting_ends_at_rest_at_a_question_or_in_time() {
    let world = World::new().await;
    let wait = |id: &ThreadId, limit: Duration| {
        let (world, id) = (&world, id.clone());
        async move {
            let engine = &world.app.engine;
            engine.wait_settled(&world.app, &id, limit).await
        }
    };
    let id = world.start("run `sleep 0.2`").await;
    world.send(&id, "last").await;
    let thread = wait(&id, PATIENCE).await.unwrap();
    assert_eq!(thread.status, ThreadStatus::Idle);
    assert_eq!(said(&world.view(&id).await).last(), Some(&"You said: last"));

    let asking = world.start("ask").await;
    let thread = wait(&asking, PATIENCE).await.unwrap();
    assert_eq!(thread.status, ThreadStatus::NeedsAnswer);

    let long = world.start("endless").await;
    let thread = wait(&long, Duration::from_millis(50)).await.unwrap();
    assert!(thread.status.is_busy());
    assert!(wait(&long, Duration::ZERO).await.unwrap().status.is_busy());

    let (deleted, ()) = tokio::join!(wait(&long, PATIENCE), async {
        world.delete(&long, false).await.unwrap();
    });
    assert!(is_refused(deleted, ErrorCode::NotFound) || world.view(&id).await.queue.is_empty());
}

#[tokio::test]
async fn the_writer_names_threads_unless_the_user_did() {
    let world = World::new().await;
    let writer = WriterConfig {
        agent: "other".into(),
        model: None,
    };
    world.set(|settings| settings.writer = Some(writer)).await;
    let id = world.start("hello").await;
    let named = |view: &ThreadView| view.thread.title.starts_with("You said: Write a title");
    let view = world.until(&id, named).await;
    assert!(view.thread.title.chars().count() <= 60);

    let rename = ThreadPatch {
        title: Some("Mine".into()),
        ..ThreadPatch::default()
    };
    world.update(&id, rename).await.unwrap();
    let late = world.app.engine.ask(&world.app, &id, |actor| {
        Box::pin(actor.retitle("hello", "Late".into()))
    });
    late.await.unwrap();
    assert_eq!(world.view(&id).await.thread.title, "Mine");
}

/// A thread of the fake agent, whose small model answers `title`.
async fn named_by_default(world: &World, title: &str) {
    let mut agent = world.agent("fake");
    agent
        .env
        .insert("RUSTYCREW_FAKE_TITLE".into(), title.into());
    world
        .set(|settings| {
            settings.agents.insert("fake".into(), agent);
        })
        .await;
}

#[tokio::test]
async fn claude_names_its_threads_with_haiku_without_a_writer() {
    let world = World::new().await;
    // The fake only answers when it was started with the model, without tools or a session.
    named_by_default(&world, "Title: \"Greeting.\"").await;
    let id = world.start("hello").await;
    let view = world
        .until(&id, |view| view.thread.title == "Greeting")
        .await;
    world.settled(&view.thread.id).await;
    // The session of the title is not counted as usage.
    let rows = world.app.store.usage(0, 0).await.unwrap();
    assert_eq!(rows.iter().map(|row| row.turns).sum::<u32>(), 1);

    let again = world.app.engine.retitle(&world.app, &id).await.unwrap();
    assert_eq!(again.title, "Greeting");

    // Titles only: nothing else is written without a writer.
    let engine = &world.app.engine;
    let text = engine.write_text(&world.app, world.folder(), "hello").await;
    assert_eq!(text, Ok(None));

    // A chosen writer wins.
    let writer = WriterConfig {
        agent: "other".into(),
        model: None,
    };
    world.set(|settings| settings.writer = Some(writer)).await;
    let chosen = engine.retitle(&world.app, &id).await.unwrap();
    assert_ne!(chosen.title, "Greeting");
}

#[tokio::test]
async fn a_default_title_that_fails_leaves_the_first_line() {
    let world = World::new().await;
    let engine = &world.app.engine;
    let config = &world.app.config.home;
    let write = async |agent: &str| {
        let agent = AgentId::from(agent);
        engine.write_title(&world.app, &agent, "hello").await
    };
    assert!(config.exists() || std::fs::create_dir_all(config).is_ok());
    // The session fails, the answer holds no title, the agent is off, or there is none.
    assert_eq!(write("fake").await, Ok(None));
    named_by_default(&world, "\"\"").await;
    assert_eq!(write("fake").await, Ok(None));
    assert_eq!(write("claude").await, Ok(None));
    assert_eq!(write("nope").await, Ok(None));

    let id = world.start("fix the door").await;
    world.settled(&id).await;
    let thread = engine.retitle(&world.app, &id).await.unwrap();
    assert_eq!(thread.title, "fix the door");

    // Other agents have no default.
    named_by_default(&world, "Greeting").await;
    assert_eq!(write("fake").await, Ok(Some("Greeting".into())));
    let mut agent = world.agent("fake");
    agent.driver = Some(Driver::Codex);
    agent
        .env
        .insert("RUSTYCREW_FAKE_TITLE".into(), "Greeting".into());
    world
        .set(|settings| {
            settings.agents.insert("fake".into(), agent);
        })
        .await;
    assert_eq!(write("fake").await, Ok(None));
}

#[tokio::test]
async fn texts_are_written_only_with_a_writer() {
    let world = World::new().await;
    let engine = &world.app.engine;
    let write = async |prompt: &str| engine.write_text(&world.app, world.folder(), prompt).await;
    assert_eq!(write("hello").await, Ok(None));
    let writer = |agent: &str| {
        Some(WriterConfig {
            agent: agent.into(),
            model: None,
        })
    };
    world
        .set(|settings| settings.writer = writer("other"))
        .await;
    assert_eq!(write("hello").await, Ok(Some("You said: hello".into())));
    // It may do nothing but write.
    let answer = write("edit").await.unwrap().unwrap();
    assert!(answer.contains("I left notes.md alone"), "{answer}");
    assert_eq!(world.file("notes.md"), None);
    assert!(is_refused(write("crash").await, ErrorCode::External));
    world
        .set(|settings| settings.writer = writer("claude"))
        .await;
    assert!(is_refused(write("hello").await, ErrorCode::External));
}

#[tokio::test]
async fn old_threads_settle_and_unused_uploads_go() {
    const DAY: Millis = 24 * 60 * 60 * 1000;
    let world = World::new().await;
    let id = world.start("hello").await;
    world.settled(&id).await;
    let pinned = world.idle_thread().await;
    let pin = ThreadPatch {
        pinned: Some(true),
        ..ThreadPatch::default()
    };
    world.update(&pinned, pin).await.unwrap();
    let attachment = Attachment {
        id: "att_1".into(),
        name: "a.txt".into(),
        mime: "text/plain".into(),
        size: 1,
    };
    let file = world.app.config.attachment(&attachment.id);
    std::fs::write(&file, "a").unwrap();
    let store = &world.app.store;
    store.attachment_add(&attachment, now()).await.unwrap();

    housekeeping::sweep(&world.app, now()).await;
    assert_eq!(world.view(&id).await.thread.settled_at, None);
    assert!(file.exists());

    world.set(|settings| settings.settle_after_days = 0).await;
    housekeeping::sweep(&world.app, now() + 8 * DAY).await;
    assert_eq!(world.view(&id).await.thread.settled_at, None, "turned off");
    assert!(!file.exists());

    world.set(|settings| settings.settle_after_days = 7).await;
    housekeeping::sweep(&world.app, now() + 6 * DAY).await;
    assert_eq!(world.view(&id).await.thread.settled_at, None);
    housekeeping::sweep(&world.app, now() + 8 * DAY).await;
    assert!(world.view(&id).await.thread.settled_at.is_some());
    assert_eq!(world.view(&pinned).await.thread.settled_at, None);
}

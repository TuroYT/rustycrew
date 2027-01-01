//! Side conversations.

use super::*;
use rustycrew_proto::PermissionMode::{AcceptEdits, FullAccess};

impl World {
    async fn side(&self, id: &ThreadId, message: Option<&str>) -> Reply<Thread> {
        let engine = &self.app.engine;
        engine.side(&self.app, id, message.map(text)).await
    }

    async fn archive(&self, id: &ThreadId, archived: bool) -> Reply<Thread> {
        let patch = ThreadPatch {
            archived: Some(archived),
            ..ThreadPatch::default()
        };
        self.update(id, patch).await
    }

    async fn stored(&self, id: &ThreadId) -> Option<Thread> {
        self.app.store.thread(id).await.unwrap()
    }
}

fn last(view: &ThreadView) -> String {
    (*said(view).last().unwrap()).to_owned()
}

fn worktree(new: NewThread) -> NewThread {
    NewThread {
        workspace: WorkspaceKind::Worktree,
        ..new
    }
}

#[tokio::test]
async fn a_side_question_neither_stops_nor_changes_a_working_thread() {
    let world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    world.send(&id, "endless").await;
    let before = world.until(&id, |view| said(view).len() == 2).await;

    let side = world.side(&id, None).await.unwrap();
    assert_eq!((side.beside(), side.is_side()), (Some(&id), true));
    assert_eq!(side.workspace, before.thread.workspace);
    assert!(!side.auto_settle);
    // The transcript holds the word that keeps the fake agent busy: this one may stop at once.
    let mut other = config(FullAccess);
    other.agent = "other".into();
    let patch = ThreadPatch {
        config: Some(other),
        ..ThreadPatch::default()
    };
    world.update(&side.id, patch).await.unwrap();
    std::fs::create_dir_all(world.dir.path().join("other")).unwrap();
    std::fs::write(world.dir.path().join("other/enough"), "").unwrap();
    let answered = world.turn(&side.id, "history").await;
    let answer = last(&answered);
    assert!(answer.contains("<side_conversation>"), "{answer}");
    assert!(answer.contains(id.as_str()), "{answer}");
    assert!(answer.contains("User: first"), "{answer}");
    assert!(answer.contains("User: endless"), "{answer}");
    assert_eq!(wrote(&answered), [("history", false)]);
    assert_eq!(answered.turns[0].checkpoint, Checkpoint::Unavailable);
    assert_eq!(answered.thread.title, "history");

    // It is told once: its own agent remembers.
    let again = last(&world.turn(&side.id, "history").await);
    assert_eq!(again.matches("<side_conversation>").count(), 1, "{again}");

    let after = world.view(&id).await;
    assert_eq!(after.thread, before.thread);
    assert_eq!(after.turns, before.turns);
    assert_eq!(after.queue, []);
    assert_eq!(wrote(&after), wrote(&before));
    world.enough(&id).await;
}

#[tokio::test]
async fn an_idle_thread_lends_its_native_conversation() {
    let world = World::new().await;
    let id = world.start("first").await;
    let source = world.settled(&id).await;
    let side = world.side(&id, None).await.unwrap();
    assert_eq!(world.view(&side.id).await.turns, []);
    let answer = last(&world.turn(&side.id, "history").await);
    assert!(answer.contains("1. first\n2. "), "{answer}");
    assert!(answer.contains("<side_conversation>"), "{answer}");
    assert!(!answer.contains("<main_thread>"), "{answer}");

    // The thread itself goes on without a word of it.
    let after = world.view(&id).await;
    assert_eq!((after.items, after.turns), (source.items, source.turns));
    let answer = last(&world.turn(&id, "history").await);
    assert!(!answer.contains("side_conversation"), "{answer}");
}

#[tokio::test]
async fn a_side_opened_early_hears_what_was_said_since() {
    let mut world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    let side = world.side(&id, None).await.unwrap().id;
    world.turn(&id, "second").await;
    world.restart().await;
    let answer = last(&world.turn(&side, "history").await);
    assert!(answer.contains("User: second"), "{answer}");

    // Without its own native conversation it is told both again.
    std::fs::remove_dir_all(world.dir.path().join("fake")).unwrap();
    world.restart().await;
    let answer = last(&world.turn(&side, "history").await);
    assert!(answer.contains("<main_thread>"), "{answer}");
    assert!(answer.contains("<earlier_conversation>"), "{answer}");

    // Asked for a new session, it knows of neither, also in the message after.
    let answer = last(&world.fresh_turn(&side, "history").await);
    assert!(!answer.contains("User: second"), "{answer}");
    std::fs::remove_dir_all(world.dir.path().join("fake")).unwrap();
    world.restart().await;
    let answer = last(&world.turn(&side, "history").await);
    assert!(!answer.contains("<main_thread>"), "{answer}");
}

#[tokio::test]
async fn a_thread_where_nothing_was_said_can_have_a_side() {
    let world = World::new().await;
    let id = world
        .create(world.options(AcceptEdits, None))
        .await
        .unwrap()
        .id;
    let side = world.side(&id, Some("history")).await.unwrap();
    assert_eq!((side.config.mode, side.config.plan), (AcceptEdits, false));
    let answer = last(&world.settled(&side.id).await);
    assert!(answer.contains("<side_conversation>"), "{answer}");
    assert!(!answer.contains("<main_thread>"), "{answer}");
}

#[tokio::test]
async fn beside_a_thread_that_plans_the_side_plans_too() {
    let world = World::new().await;
    for mode in [AcceptEdits, FullAccess] {
        let mut new = world.options(mode, None);
        new.config.plan = true;
        let id = world.create(new).await.unwrap().id;
        // Asked at once, or opened first and asked later.
        let at_once = world.side(&id, Some("history")).await.unwrap();
        let later = world.side(&id, None).await.unwrap();
        assert_eq!((later.config.mode, later.config.plan), (mode, true));
        world.send(&later.id, "history").await;
        for side in [at_once.id, later.id] {
            let turns = world.settled(&side).await.turns;
            assert!(turns[0].config.plan, "{mode:?}");
            assert_eq!(turns[0].config.mode, mode);
        }
    }
}

#[tokio::test]
async fn a_side_is_refused_where_it_cannot_work() {
    let world = World::new().await;
    let id = world.start("first").await;
    let view = world.settled(&id).await;
    let side = world.side(&id, Some("hello")).await.unwrap().id;
    let view_of_side = world.settled(&side).await;
    let nested = world.side(&side, None).await;
    assert!(is_refused(nested, ErrorCode::Invalid));
    let engine = &world.app.engine;
    let fork = engine.fork(&world.app, &side, &view_of_side.turns[0].id);
    assert!(is_refused(fork.await, ErrorCode::Invalid));
    let unknown = world.side(&"thr_x".into(), None).await;
    assert!(is_refused(unknown, ErrorCode::NotFound));

    // An empty message is refused before anything is made.
    let empty = world.side(&id, Some("  ")).await;
    assert!(is_refused(empty, ErrorCode::Invalid));
    assert_eq!(world.app.store.threads(false).await.unwrap().len(), 2);

    // Its worktree comes with the first message.
    let new = worktree(world.options(FullAccess, None));
    let planned = world.create(new).await.unwrap().id;
    assert!(is_refused(
        world.side(&planned, None).await,
        ErrorCode::Conflict
    ));
    world.turn(&planned, "hello").await;
    let side = world.side(&planned, None).await.unwrap();
    assert_eq!(side.workspace, world.view(&planned).await.thread.workspace);

    world.archive(&id, true).await.unwrap();
    assert!(is_refused(world.side(&id, None).await, ErrorCode::Conflict));
    assert_eq!(world.view(&id).await.turns, view.turns);
}

#[tokio::test]
async fn a_side_waits_for_the_setup_of_the_worktree() {
    let mut world = World::new().await;
    world
        .set_actions(&["while [ ! -e go ]; do sleep 0.05; done"])
        .await;
    let new = worktree(world.options(FullAccess, Some("hello")));
    let id = world.create(new).await.unwrap().id;
    let view = world
        .until(&id, |view| view.thread.workspace.branch.is_some())
        .await;
    assert!(is_refused(
        world.side(&id, Some("hi")).await,
        ErrorCode::Conflict
    ));
    std::fs::write(Path::new(&view.thread.workspace.path).join("go"), "").unwrap();
    world.settled(&id).await;
    world.side(&id, Some("hi")).await.unwrap();
}

#[tokio::test]
async fn sides_are_archived_and_restored_with_their_thread() {
    let world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    let side = world.side(&id, Some("endless")).await.unwrap().id;
    world.until(&side, |view| !said(view).is_empty()).await;
    let refused = world.archive(&id, true).await.unwrap_err();
    assert!(
        refused.message.contains("side conversation"),
        "{}",
        refused.message
    );
    assert_eq!(world.stored(&id).await.unwrap().archived_at, None);

    world.enough(&side).await;
    for archived in [true, false] {
        world.archive(&id, archived).await.unwrap();
        let side = world.stored(&side).await.unwrap();
        assert_eq!(side.archived_at.is_some(), archived);
    }
}

#[tokio::test]
async fn sides_go_with_their_thread_and_its_worktree() {
    let world = World::new().await;
    let new = worktree(world.options(FullAccess, Some("hello")));
    let id = world.create(new).await.unwrap().id;
    let folder = world.settled(&id).await.thread.workspace.path;
    let busy = world.side(&id, Some("endless")).await.unwrap().id;
    let empty = world.side(&id, None).await.unwrap().id;
    world.until(&busy, |view| !said(view).is_empty()).await;

    // Another thread there keeps all of them.
    let engine = &world.app.engine;
    let other = engine.create_beside(&world.app, &id, config(FullAccess), None);
    let other = other.await.unwrap().id;
    assert!(is_refused(
        world.delete(&id, true).await,
        ErrorCode::Conflict
    ));
    assert!(world.stored(&busy).await.unwrap().status.is_busy());
    world.delete(&other, false).await.unwrap();

    world.delete(&id, true).await.unwrap();
    for id in [&id, &busy, &empty] {
        assert_eq!(world.stored(id).await, None);
    }
    assert!(!Path::new(&folder).exists());
}

#[tokio::test]
async fn deleting_a_side_leaves_its_thread() {
    let world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    // The agent tells how full its context is once the turn has ended.
    let before = world.until(&id, |view| view.thread.context.is_some()).await;
    let side = world.side(&id, Some("hello")).await.unwrap().id;
    world.delete(&side, false).await.unwrap();
    assert_eq!(world.stored(&side).await, None);
    assert_eq!(world.view(&id).await.thread, before.thread);
}

#[tokio::test]
async fn sides_move_with_their_thread() {
    let world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    let side = world.side(&id, Some("hello")).await.unwrap().id;
    world.settled(&side).await;
    let folder = world.dir.path().join("elsewhere");
    std::fs::create_dir(&folder).unwrap();
    let there = project("there", &folder);
    world.app.store.project_save(&there).await.unwrap();

    let engine = &world.app.engine;
    let alone = engine.move_thread(&world.app, &side, &there.id).await;
    assert!(is_refused(alone, ErrorCode::Invalid));
    let moved = engine.move_thread(&world.app, &id, &there.id).await;
    let moved = moved.unwrap();
    let side = world.stored(&side).await.unwrap();
    assert_eq!(side.project_id, there.id);
    assert_eq!(side.workspace, moved.workspace);
    let answer = last(&world.turn(&side.id, "history").await);
    assert!(answer.contains("User: hello"), "{answer}");
}

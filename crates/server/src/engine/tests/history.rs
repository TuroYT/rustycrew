//! Going back, branching off and changing agents.

use super::*;
use rustycrew_proto::PermissionMode::FullAccess;

impl World {
    async fn fork(&self, id: &ThreadId, turn: &Turn) -> Reply<Thread> {
        self.app.engine.fork(&self.app, id, &turn.id).await
    }

    /// Three turns that wrote a file each.
    async fn three_files(&self) -> (ThreadId, ThreadView) {
        let id = self.start("edit one.md").await;
        self.settled(&id).await;
        self.turn(&id, "edit two.md").await;
        let view = self.turn(&id, "edit three.md").await;
        (id, view)
    }
}

#[tokio::test]
async fn revert_removes_turns_and_only_restores_files_when_asked() {
    let world = World::new().await;
    let (id, view) = world.three_files().await;
    world.revert(&id, &view.turns[2], false).await.unwrap();
    let after = world.view(&id).await;
    assert_eq!(after.turns, view.turns[..2]);
    assert_eq!(wrote(&after).len(), 2);
    assert!(world.file("three.md").is_some(), "files stay");
    assert!(is_refused(
        world.revert(&id, &view.turns[2], false).await,
        ErrorCode::NotFound
    ));

    std::fs::write(world.folder().join("README.md"), "changed\n").unwrap();
    world.revert(&id, &view.turns[1], true).await.unwrap();
    assert!(world.file("one.md").is_some());
    assert_eq!(world.file("two.md"), None);
    assert_eq!(world.file("three.md"), None);
    assert_eq!(world.file("README.md").as_deref(), Some("# Test\n"));

    // The agent's own memory has turns that are gone, so it gets a copy of the rest.
    let view = world.turn(&id, "history").await;
    assert_eq!(view.turns.last().unwrap().ordinal, 2);
    let answer = *said(&view).last().unwrap();
    assert!(
        answer.contains("edit one.md") && answer.contains("Done."),
        "{answer}"
    );
    assert!(!answer.contains("two.md"), "{answer}");
}

#[tokio::test]
async fn revert_to_the_first_message_empties_the_thread() {
    let world = World::new().await;
    let id = world.start("fail").await;
    let view = world.settled(&id).await;
    world.revert(&id, &view.turns[0], true).await.unwrap();
    let view = world.view(&id).await;
    assert_eq!((view.turns.len(), view.items.len()), (0, 0));
    assert_eq!(view.thread.status, ThreadStatus::Idle);
    let view = world.turn(&id, "history").await;
    let answer = *said(&view).last().unwrap();
    assert_eq!(answer, "Prompts so far:\n\n1. history\n");
}

#[tokio::test]
async fn revert_waits_for_the_turn_and_its_snapshot() {
    let world = World::new().await;
    world.slow_snapshots(0.3);
    let id = world.start("edit").await;
    let view = world.view(&id).await;
    let refused = world.revert(&id, &view.turns[0], true).await;
    assert!(is_refused(refused, ErrorCode::Conflict));
    world
        .until(&id, |view| view.turns[0].status == TurnStatus::Completed)
        .await;
    // The snapshot after the turn is still being taken.
    world.revert(&id, &view.turns[0], true).await.unwrap();
    assert_eq!(world.view(&id).await.turns, []);
    assert_eq!(world.file("notes.md"), None);
}

#[tokio::test]
async fn files_are_not_restored_under_another_running_thread() {
    let world = World::new().await;
    let (id, view) = world.three_files().await;
    let other = world.start("long story").await;
    world.until(&other, |view| !said(view).is_empty()).await;
    let refused = world.revert(&id, &view.turns[1], true).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::Conflict);
    assert!(
        refused.message.contains("long story"),
        "{}",
        refused.message
    );
    assert!(world.file("two.md").is_some());
    assert_eq!(world.view(&id).await.turns.len(), 3);

    world.interrupt(&other).await;
    world.settled(&other).await;
    world.revert(&id, &view.turns[1], true).await.unwrap();
    assert_eq!(world.file("two.md"), None);
}

#[tokio::test]
async fn a_fork_continues_from_its_turn() {
    let world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    let source = world.turn(&id, "second").await;

    // The agent itself branches its conversation.
    let whole = world.fork(&id, &source.turns[1]).await.unwrap();
    assert_eq!(whole.title, "first (fork)");
    let origin = whole.origin.clone().unwrap();
    assert_eq!(
        (origin.kind, origin.thread_id),
        (OriginKind::Fork, Some(id.clone()))
    );
    let copy = world.view(&whole.id).await;
    assert_eq!((said(&copy), wrote(&copy)), (said(&source), wrote(&source)));
    let unavailable = |turn: &Turn| turn.checkpoint == Checkpoint::Unavailable;
    assert!(copy.turns.iter().all(unavailable));
    let view = world.turn(&whole.id, "history").await;
    let answer = *said(&view).last().unwrap();
    assert_eq!(
        answer,
        "Prompts so far:\n\n1. first\n2. second\n3. history\n"
    );

    // From an earlier turn it is told what was said.
    let part = world.fork(&id, &source.turns[0]).await.unwrap();
    let view = world.turn(&part.id, "history").await;
    let answer = *said(&view).last().unwrap();
    assert!(answer.contains("You said: first"), "{answer}");
    assert!(!answer.contains("second"), "{answer}");

    let after = world.view(&id).await;
    assert_eq!((after.items, after.turns), (source.items, source.turns));
}

#[tokio::test]
async fn a_fork_used_after_its_source_moved_on_does_not_know_the_later_turns() {
    let world = World::new().await;
    let id = world.start("first").await;
    let source = world.settled(&id).await;
    let fork = world.fork(&id, &source.turns[0]).await.unwrap();
    world.turn(&id, "secret").await;
    let view = world.turn(&fork.id, "history").await;
    let answer = *said(&view).last().unwrap();
    assert!(answer.contains("You said: first"), "{answer}");
    assert!(!answer.contains("secret"), "{answer}");
}

#[tokio::test]
async fn a_running_turn_cannot_be_forked_but_earlier_ones_can() {
    let world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    world.send(&id, "endless").await;
    let view = world.until(&id, |view| said(view).len() == 2).await;
    let running = world.fork(&id, &view.turns[1]).await;
    assert!(is_refused(running, ErrorCode::Conflict));
    let fork = world.fork(&id, &view.turns[0]).await.unwrap();
    assert_eq!(world.settled(&fork.id).await.turns.len(), 1);
    let unknown = Turn {
        id: "turn_x".into(),
        ..view.turns[0].clone()
    };
    assert!(is_refused(
        world.fork(&id, &unknown).await,
        ErrorCode::NotFound
    ));
}

#[tokio::test]
async fn another_agent_gets_the_transcript() {
    let world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    let mut other = config(FullAccess);
    other.agent = "other".into();
    let patch = |config| ThreadPatch {
        config: Some(config),
        ..ThreadPatch::default()
    };
    world.update(&id, patch(other)).await.unwrap();
    let view = world.turn(&id, "history").await;
    let answer = *said(&view).last().unwrap();
    assert!(answer.contains("You said: first"), "{answer}");
    assert!(
        !answer.contains("\n2. "),
        "one prompt, in a new conversation: {answer}"
    );
    assert_eq!(view.turns[1].config.agent, "other".into());

    // Back again: its old conversation misses a turn, so it is told everything too.
    world.update(&id, patch(config(FullAccess))).await.unwrap();
    let view = world.turn(&id, "history").await;
    let answer = *said(&view).last().unwrap();
    assert!(!answer.contains("\n2. "), "{answer}");
    assert!(answer.contains("You said: first"), "{answer}");
}

#[tokio::test]
async fn a_new_session_is_told_nothing_of_the_one_before() {
    let mut world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    let view = world.fresh_turn(&id, "history").await;
    assert_eq!(statuses(&view), [TurnStatus::Completed; 2]);
    let last = |view: &ThreadView| (*said(view).last().unwrap()).to_owned();
    assert!(!last(&view).contains("first"), "{}", last(&view));

    // The one after goes on with it, also after a restart.
    world.restart().await;
    let answer = last(&world.turn(&id, "history").await);
    assert!(answer.contains("\n2. "), "one conversation: {answer}");
    assert!(!answer.contains("first"), "{answer}");

    // Another agent hears of it from there on only.
    let mut other = config(FullAccess);
    other.agent = "other".into();
    let patch = ThreadPatch {
        config: Some(other),
        ..ThreadPatch::default()
    };
    world.update(&id, patch).await.unwrap();
    let answer = last(&world.turn(&id, "history").await);
    assert!(answer.contains("history"), "{answer}");
    assert!(!answer.contains("first"), "{answer}");
}

#[tokio::test]
async fn an_unknown_agent_is_refused() {
    let world = World::new().await;
    let mut new = world.options(FullAccess, Some("hello"));
    new.config.agent = "nobody".into();
    assert!(is_refused(world.create(new).await, ErrorCode::Invalid));
    assert_eq!(world.app.store.threads(false).await.unwrap(), []);
}

#[tokio::test]
async fn a_lost_native_conversation_is_replaced_by_a_transcript() {
    let mut world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    world.restart().await;
    std::fs::remove_dir_all(world.dir.path().join("fake")).unwrap();
    let view = world.turn(&id, "history").await;
    assert_eq!(statuses(&view), [TurnStatus::Completed; 2]);
    let answer = *said(&view).last().unwrap();
    assert!(answer.contains("You said: first"), "{answer}");
    let [(NoticeLevel::Info, notice)] = notices(&view)[..] else {
        panic!("{:?}", notices(&view));
    };
    assert!(notice.contains("starts a new one"));
}

#[tokio::test]
async fn an_agent_that_cannot_reopen_its_conversation_gets_the_transcript() {
    for flags in ["no-load", ""] {
        let mut world = World::new().await;
        let speak_acp = async |world: &World, flags: &str| {
            let change = |settings: &mut Settings| {
                let agent = settings.agents.get_mut(&"fake".into()).unwrap();
                agent.driver = Some(Driver::Acp);
                agent.args = vec!["acp".into()];
                let flags = flags.to_owned();
                agent.env.insert("RUSTYCREW_FAKE_ACP".into(), flags);
            };
            world.set(change).await;
        };
        speak_acp(&world, "").await;
        let id = world.start("first").await;
        world.settled(&id).await;
        world.restart().await;
        speak_acp(&world, flags).await;
        if flags.is_empty() {
            // It could, but the conversation is gone.
            std::fs::remove_dir_all(world.dir.path().join("fake")).unwrap();
        }
        let view = world.turn(&id, "history").await;
        assert_eq!(statuses(&view), [TurnStatus::Completed; 2], "{view:#?}");
        let answer = *said(&view).last().unwrap();
        assert!(answer.contains("You said: first"), "{flags}: {answer}");
        let [(NoticeLevel::Info, notice)] = notices(&view)[..] else {
            panic!("{:?}", notices(&view));
        };
        assert!(notice.contains("starts a new one"));
    }
}

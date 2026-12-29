use super::*;
use crate::engine::{alarm::wake_due, resume::TRIES};

impl World {
    /// Rings the alarm at the time the thread waits for.
    async fn ring(&self, id: &ThreadId) -> Millis {
        let at = self.view(id).await.thread.auto_resume.unwrap().at.unwrap();
        wake_due(&self.app, at).await.unwrap();
        at
    }

    async fn limited(&self) -> ThreadId {
        let id = self.start("limit").await;
        let view = self.settled(&id).await;
        let plan = view.thread.auto_resume.expect("a plan");
        assert!(plan.at.is_some() && plan.tries == 0, "{plan:?}");
        id
    }

    fn still_limited(&self) -> PathBuf {
        let home = self.dir.path().join("fake");
        std::fs::create_dir_all(&home).unwrap();
        let sign = home.join("still-limited");
        std::fs::write(&sign, "").unwrap();
        sign
    }
}

fn resumed(view: &ThreadView) -> usize {
    let texts = wrote(view);
    let resumes = texts
        .iter()
        .filter(|(text, _)| text.starts_with("Continue"));
    resumes.count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limited_thread_goes_on_once_the_limit_is_over_also_after_a_restart() {
    let mut world = World::new().await;
    let id = world.limited().await;
    let view = world.view(&id).await;
    let at = view.thread.auto_resume.unwrap().at.unwrap();
    wake_due(&world.app, at - 1).await.unwrap();
    assert_eq!(world.view(&id).await.turns.len(), 1, "not before its time");

    world.restart().await;
    assert_eq!(
        world.view(&id).await.thread.auto_resume.unwrap().at,
        Some(at)
    );
    wake_due(&world.app, at).await.unwrap();
    wake_due(&world.app, at).await.unwrap();
    let view = world.settled(&id).await;
    assert_eq!(view.turns.len(), 2);
    assert_eq!(resumed(&view), 1);
    assert_eq!(view.thread.auto_resume, None);
    assert_eq!(view.thread.status, ThreadStatus::Idle);
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_messages_follow_the_resume_in_their_order() {
    let world = World::new().await;
    let id = world.start("endless limit").await;
    world.until(&id, |view| !said(view).is_empty()).await;
    // Both wait behind the turn that meets the limit.
    world.send(&id, "first").await;
    world.send(&id, "second").await;
    let view = world.enough(&id).await;
    assert!(view.thread.auto_resume.is_some());
    assert_eq!(view.queue.len(), 2);
    assert!(view.thread.queue_paused);
    world.ring(&id).await;
    // A turn can show a moment before its message leaves the queue.
    world
        .until(&id, |view| view.turns.len() == 4 && view.queue.is_empty())
        .await;
    let view = world.settled(&id).await;
    let texts: Vec<&str> = wrote(&view).into_iter().map(|(text, _)| text).collect();
    assert!(texts[1].starts_with("Continue"), "{texts:?}");
    assert_eq!(texts[2..], ["first", "second"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_met_again_is_tried_only_a_few_times() {
    let world = World::new().await;
    let id = world.limited().await;
    world.still_limited();
    for tries in 1..=TRIES {
        world.ring(&id).await;
        let turns = usize::from(tries) + 1;
        let view = world
            .until(&id, |view| {
                view.turns.len() == turns && view.thread.auto_resume.is_some()
            })
            .await;
        world.settled(&id).await;
        let plan = view.thread.auto_resume.unwrap();
        assert_eq!(plan.tries, tries);
        assert_eq!(plan.at.is_none(), tries == TRIES, "{plan:?}");
    }
    // By hand it starts counting again.
    world.app.engine.resume_now(&world.app, &id).await.unwrap();
    let view = world
        .until(&id, |view| {
            view.turns.len() == usize::from(TRIES) + 2 && view.thread.auto_resume.is_some()
        })
        .await;
    assert_eq!(view.thread.auto_resume.unwrap().tries, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_was_left_alone_is_not_resumed() {
    let world = World::new().await;
    let engine = &world.app.engine;
    let cancelled = world.limited().await;
    engine.resume_cancel(&world.app, &cancelled).await.unwrap();
    let stopped = world.limited().await;
    world.interrupt(&stopped).await;
    let archived = world.limited().await;
    let patch = ThreadPatch {
        archived: Some(true),
        ..ThreadPatch::default()
    };
    world.update(&archived, patch).await.unwrap();
    let continued = world.limited().await;
    world.turn(&continued, "never mind").await;
    let far = now() + 4 * 60 * 60_000;
    wake_due(&world.app, far).await.unwrap();
    for (id, turns) in [
        (&cancelled, 1),
        (&stopped, 1),
        (&archived, 1),
        (&continued, 2),
    ] {
        let thread = world.app.store.thread(id).await.unwrap().unwrap();
        assert_eq!(thread.auto_resume, None);
        assert_eq!(world.app.store.turns(id).await.unwrap().len(), turns);
    }
    assert!(is_refused(
        engine.resume_now(&world.app, &cancelled).await,
        ErrorCode::Conflict
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_sent_while_the_setting_is_off_or_a_day_too_late() {
    let world = World::new().await;
    world.set(|settings| settings.auto_resume = false).await;
    let id = world.limited().await;
    world.ring(&id).await;
    assert_eq!(world.view(&id).await.turns.len(), 1);
    world.set(|settings| settings.auto_resume = true).await;
    let at = world
        .view(&id)
        .await
        .thread
        .auto_resume
        .unwrap()
        .at
        .unwrap();
    wake_due(&world.app, at + 25 * 60 * 60_000).await.unwrap();
    let view = world.view(&id).await;
    assert_eq!(view.turns.len(), 1);
    assert_eq!(view.thread.auto_resume.unwrap().at, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_that_stopped_with_the_limit_are_named() {
    let mut world = World::new().await;
    // Slow enough that the agent is still at work when the server stops.
    let mut slow = world.agent("fake");
    slow.env.insert("RUSTYCREW_FAKE_SPEED".into(), "0.1".into());
    world
        .set(|settings| {
            settings.agents.insert("fake".into(), slow);
        })
        .await;
    let id = world.start("bgagent limit").await;
    world
        .until(&id, |view| view.thread.auto_resume.is_some())
        .await;
    world.restart().await;
    world.ring(&id).await;
    let view = world.until(&id, |view| view.turns.len() == 2).await;
    let message = wrote(&view).last().unwrap().0.to_owned();
    assert!(message.contains("“Look around”"), "{message}");
}

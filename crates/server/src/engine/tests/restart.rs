use super::*;
use crate::engine::alarm::wake_due;
use crate::engine::resume::arm_restarts;

impl World {
    /// Loses the server without a word to the actors, then starts another one. Only for
    /// threads whose agent says nothing more.
    async fn crash(&mut self) {
        self.app = open_app(self.dir.path().join("data"), self.app.engine.timing);
        Engine::start(&self.app).await.unwrap();
    }

    /// Rings the alarm at the time planned for the thread.
    async fn ring_plan(&self, id: &ThreadId) {
        let at = self.thread(id).await.auto_resume.unwrap().at.unwrap();
        wake_due(&self.app, at).await.unwrap();
    }

    async fn running(&self, message: &str) -> ThreadId {
        let id = self.start(message).await;
        self.until(&id, |view| view.thread.status == ThreadStatus::Running)
            .await;
        id
    }

    /// Its agent has said all it will say, and the turn goes on.
    async fn talking(&self) -> ThreadId {
        let id = self.running("status hang").await;
        self.until(&id, |view| {
            said(view).iter().any(|text| !text.is_empty())
                && !view.items.iter().any(|item| {
                    matches!(
                        item.body,
                        ItemBody::Assistant {
                            streaming: true,
                            ..
                        }
                    )
                })
        })
        .await;
        id
    }
}

fn texts(view: &ThreadView) -> Vec<&str> {
    wrote(view).into_iter().map(|(text, _)| text).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_cut_off_by_a_restart_goes_on_and_the_queue_follows_in_order() {
    let mut world = World::new().await;
    let id = world.running("endless").await;
    world.until(&id, |view| !said(view).is_empty()).await;
    world.send(&id, "first").await;
    world.send(&id, "second").await;
    let before = now();
    world.restart().await;
    let thread = world.thread(&id).await;
    let plan = thread.auto_resume.expect("a plan");
    assert!(
        plan.restart && plan.unpause && plan.at.unwrap() > before,
        "{plan:?}"
    );
    assert_eq!(thread.status, ThreadStatus::Idle);
    assert!(thread.queue_paused);
    wake_due(&world.app, plan.at.unwrap() - 1).await.unwrap();
    assert_eq!(world.view(&id).await.turns.len(), 1, "not before its time");
    world.ring_plan(&id).await;
    world
        .until(&id, |view| view.turns.len() == 4 && view.queue.is_empty())
        .await;
    let view = world.settled(&id).await;
    let texts = texts(&view);
    assert!(texts[1].starts_with("Continue"), "{texts:?}");
    assert!(texts[1].contains("closed or restarted"), "{texts:?}");
    assert_eq!(texts[2..], ["first", "second"]);
    assert_eq!(view.thread.auto_resume, None);
    assert!(!view.thread.restart_resumed, "the user's messages came");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_server_is_taken_up_too_but_only_once() {
    let mut world = World::new().await;
    // Says nothing: the message has to be sent again, and hangs the agent again.
    let id = world.running("hang").await;
    world.crash().await;
    let plan = world.thread(&id).await.auto_resume.expect("a plan");
    assert!(plan.restart && plan.at.is_some(), "{plan:?}");
    world.ring_plan(&id).await;
    let view = world
        .until(&id, |view| {
            view.turns.len() == 2 && view.thread.status == ThreadStatus::Running
        })
        .await;
    let resent = texts(&view)[1].to_owned();
    assert!(
        resent.starts_with("RustyCrew was closed or restarted before"),
        "{resent}"
    );
    assert!(resent.ends_with("\n\nhang"), "{resent}");
    assert!(view.thread.restart_resumed);
    world.crash().await;
    let thread = world.thread(&id).await;
    let plan = thread.auto_resume.expect("still offered");
    assert_eq!(plan.at, None, "only by hand");
    wake_due(&world.app, now() + 60 * 60_000).await.unwrap();
    assert_eq!(world.view(&id).await.turns.len(), 2);
    world.app.engine.resume_now(&world.app, &id).await.unwrap();
    world.until(&id, |view| view.turns.len() == 3).await;
    assert!(!world.thread(&id).await.restart_resumed, "the user asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_turn_that_ends_may_be_resumed_again() {
    let mut world = World::new().await;
    let id = world.talking().await;
    world.crash().await;
    world.ring_plan(&id).await;
    world.until(&id, |view| view.turns.len() == 2).await;
    let view = world.settled(&id).await;
    assert_eq!(view.turns[1].status, TurnStatus::Completed);
    assert!(!view.thread.restart_resumed);
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_that_were_not_at_work_stay_as_they_are() {
    for lost in [false, true] {
        let mut world = World::new().await;
        let done = world.start("status").await;
        world.settled(&done).await;
        let failed = world.start("fail").await;
        world.settled(&failed).await;
        let asking = world.start("ask").await;
        world.request(&asking).await;
        let stopping = world.talking().await;
        // It hangs and ignores Stop: the server is lost before the agent has to go.
        world.interrupt(&stopping).await;
        if lost {
            world.crash().await;
        } else {
            world.restart().await;
        }
        for id in [&done, &failed, &asking, &stopping] {
            let thread = world.thread(id).await;
            assert_eq!(thread.auto_resume, None, "lost: {lost}, {thread:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_that_ran_in_the_background_are_named_after_a_restart() {
    let mut world = World::new().await;
    let mut slow = world.agent("fake");
    slow.env.insert("RUSTYCREW_FAKE_SPEED".into(), "0.1".into());
    world
        .set(|settings| {
            settings.agents.insert("fake".into(), slow);
        })
        .await;
    let id = world.start("bgagent").await;
    world
        .until(&id, |view| {
            view.thread.status == ThreadStatus::Idle && view.thread.is_working()
        })
        .await;
    world.restart().await;
    let thread = world.thread(&id).await;
    assert_eq!(thread.last_turn_outcome, Some(TurnOutcome::Interrupted));
    world.ring_plan(&id).await;
    let view = world.until(&id, |view| view.turns.len() == 2).await;
    let message = texts(&view)[1].to_owned();
    assert!(message.starts_with("Continue"), "{message}");
    assert!(message.contains("“Look around”"), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn several_threads_start_one_after_the_other_unless_too_old_or_turned_off() {
    let mut world = World::new().await;
    let ids = [
        world.talking().await,
        world.talking().await,
        world.talking().await,
    ];
    world.restart().await;
    let mut times = Vec::new();
    for id in &ids {
        times.push(world.thread(id).await.auto_resume.unwrap().at.unwrap());
    }
    times.sort_unstable();
    assert_eq!(times[1] - times[0], 15_000);
    assert_eq!(times[2] - times[1], 15_000);

    // Cut off more than a day ago: by hand only.
    let mut old = world.thread(&ids[0]).await;
    old.auto_resume.as_mut().unwrap().at = Some(now() - 25 * 60 * 60_000);
    world.app.store.thread_save(&old).await.unwrap();
    arm_restarts(&world.app).await.unwrap();
    assert_eq!(world.thread(&ids[0]).await.auto_resume.unwrap().at, None);

    world
        .set(|settings| settings.resume_after_restart = false)
        .await;
    // Turned off while they wait: nothing goes, and the next start forgets them.
    wake_due(&world.app, times[2]).await.unwrap();
    assert_eq!(world.view(&ids[1]).await.turns.len(), 1);
    arm_restarts(&world.app).await.unwrap();
    for id in &ids {
        assert_eq!(world.thread(id).await.auto_resume, None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_resume_is_not_sent() {
    let mut world = World::new().await;
    let id = world.talking().await;
    world.restart().await;
    world
        .app
        .engine
        .resume_cancel(&world.app, &id)
        .await
        .unwrap();
    wake_due(&world.app, now() + 60 * 60_000).await.unwrap();
    assert_eq!(world.view(&id).await.turns.len(), 1);
    world.restart().await;
    assert_eq!(world.thread(&id).await.auto_resume, None);
}

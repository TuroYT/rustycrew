//! The thread's place in the user's list: read, settled, snoozed, in order.

use super::*;
use crate::engine::{alarm, housekeeping};
use rustycrew_proto::PermissionMode::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const HOUR: Millis = 60 * 60 * 1000;
const DAY: Millis = 24 * HOUR;

fn settle(yes: bool) -> ThreadPatch {
    ThreadPatch {
        settled: Some(yes),
        ..ThreadPatch::default()
    }
}

fn pin(yes: bool) -> ThreadPatch {
    ThreadPatch {
        pinned: Some(yes),
        ..ThreadPatch::default()
    }
}

fn snooze(until: Option<Millis>) -> ThreadPatch {
    ThreadPatch {
        snoozed_until: Some(until),
        ..ThreadPatch::default()
    }
}

fn unread(yes: bool) -> ThreadPatch {
    ThreadPatch {
        unread: Some(yes),
        ..ThreadPatch::default()
    }
}

impl World {
    async fn patch(&self, id: &ThreadId, patch: ThreadPatch) -> Thread {
        self.update(id, patch).await.unwrap()
    }

    async fn refusal(&self, id: &ThreadId, patch: ThreadPatch) -> String {
        let refused = self.update(id, patch).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::Conflict);
        refused.message
    }

    pub(super) async fn thread(&self, id: &ThreadId) -> Thread {
        self.app.store.thread(id).await.unwrap().unwrap()
    }

    async fn empty_thread(&self) -> ThreadId {
        self.create(self.options(FullAccess, None))
            .await
            .unwrap()
            .id
    }

    async fn reorder(
        &self,
        id: &ThreadId,
        section: ThreadSection,
        before: Option<&ThreadId>,
    ) -> Reply<Thread> {
        let call = ThreadReorder {
            id: id.clone(),
            section,
            before: before.cloned(),
        };
        self.app.engine.reorder(&self.app, call).await
    }

    /// The ids of a section, from top to bottom.
    async fn section(&self, pinned: bool) -> Vec<ThreadId> {
        let mut threads = self.app.store.threads(false).await.unwrap();
        threads.retain(|thread| thread.pinned == pinned);
        if pinned {
            threads.sort_by(Thread::cmp_pinned);
        } else {
            threads.sort_by(Thread::cmp_active);
        }
        threads.into_iter().map(|thread| thread.id).collect()
    }
}

#[tokio::test]
async fn a_visit_ends_done_and_failed() {
    let world = World::new().await;
    let id = world.empty_thread().await;
    let refused = world.refusal(&id, unread(true)).await;
    assert!(refused.contains("nothing to mark"), "{refused}");
    assert!(!world.thread(&id).await.is_unread());

    let thread = world.turn(&id, "hello").await.thread;
    assert!(thread.is_done() && thread.is_unread());
    assert_eq!(thread.last_turn_outcome, Some(TurnOutcome::Completed));
    let turn = &world.view(&id).await.turns[0];
    assert_eq!(thread.turn_started_at, Some(turn.started_at));
    assert_eq!(thread.last_turn_ended_at, turn.ended_at);
    assert!(
        thread
            .last_user_message_at
            .is_some_and(|at| at <= turn.started_at)
    );

    let engine = &world.app.engine;
    let seen = engine.visit(&world.app, &id).await.unwrap();
    assert!(!seen.is_done() && !seen.is_unread());
    assert!(world.patch(&id, unread(true)).await.is_done());
    assert!(!world.patch(&id, unread(false)).await.is_unread());

    let failed = world.turn(&id, "fail").await.thread;
    assert!(failed.is_unread() && !failed.is_done());
    assert_eq!(failed.last_turn_outcome, Some(TurnOutcome::Failed));
    assert!(!engine.visit(&world.app, &id).await.unwrap().is_unread());
}

#[tokio::test]
async fn settling_clears_the_pin_and_is_refused_while_something_waits() {
    let world = World::new().await;
    let id = world.start_in(Supervised, "edit").await;
    let request = world.request(&id).await;
    let said = world.refusal(&id, settle(true)).await;
    assert_eq!(
        said,
        "This thread is waiting on an approval or question. Answer it before settling."
    );
    let deny = RequestAnswer::Deny { feedback: None };
    world.respond(&request, deny).await.unwrap();
    world.settled(&id).await;

    world.send(&id, "endless").await;
    let said = world.refusal(&id, settle(true)).await;
    assert_eq!(
        said,
        "This thread is still running. Stop it before settling."
    );
    world.send(&id, "held").await;
    world.interrupt(&id).await;
    let queued = world.settled(&id).await.queue[0].id.clone();
    let said = world.refusal(&id, settle(true)).await;
    assert_eq!(
        said,
        "This thread has a queued message. Send it or remove it from the queue before settling."
    );
    let engine = &world.app.engine;
    engine.queue_remove(&world.app, &id, &queued).await.unwrap();

    world.patch(&id, pin(true)).await;
    world
        .reorder(&id, ThreadSection::Pinned, None)
        .await
        .unwrap();
    let settled = world.patch(&id, settle(true)).await;
    assert!(settled.settled_at.is_some() && !settled.pinned);
    assert_eq!(settled.pin_order_key, None);
    let again = world.patch(&id, settle(true)).await;
    assert_eq!(
        again.settled_at, settled.settled_at,
        "the first time counts"
    );

    let back = world.patch(&id, settle(false)).await;
    assert_eq!(back.settled_at, None);
    assert!(back.unsettled_at >= settled.settled_at);
    let untouched = world.patch(&id, settle(false)).await;
    assert_eq!(untouched.unsettled_at, back.unsettled_at);
}

#[tokio::test]
async fn background_work_is_shown_and_ends_with_stop() {
    let world = World::new().await;
    // Slow enough to be seen between the two turns.
    world
        .set(|settings| {
            let agent = settings.agents.get_mut(&"fake".into()).unwrap();
            agent
                .env
                .insert("RUSTYCREW_FAKE_SPEED".into(), "0.1".into());
        })
        .await;
    let id = world.start("background").await;
    let waiting = |view: &ThreadView| {
        let young = StatusReason::Background {
            count: 1,
            quiet: false,
        };
        view.thread.reason == Some(young)
    };
    let view = world.until(&id, waiting).await;
    assert_eq!(view.thread.status, ThreadStatus::Idle);
    assert!(view.thread.is_working());
    let said = world.refusal(&id, settle(true)).await;
    assert_eq!(
        said,
        "This thread is still running background agents or commands, and settling would end them. \
         Wait for them to finish, or press Stop, then settle."
    );
    world.interrupt(&id).await;
    let view = world.view(&id).await;
    assert_eq!(view.thread.reason, None);
    assert_eq!(tools(&view)[0].status, ToolStatus::Cancelled);
    world.patch(&id, settle(true)).await;
}

fn quick() -> Timing {
    Timing {
        handover: Duration::from_millis(300),
        ..Timing::default()
    }
}

#[tokio::test]
async fn a_thread_is_done_only_when_its_background_agent_is() {
    for scenario in ["bgagent", "bgresume"] {
        let world = World::with(quick()).await;
        let (_, mut frames) = world.app.hub.connect();
        let id = world.start(scenario).await;
        let view = world.until(&id, |view| view.thread.reason.is_some()).await;
        assert_eq!(view.thread.status, ThreadStatus::Idle, "{scenario}");
        assert!(
            view.thread.is_working() && !view.thread.is_done(),
            "{scenario}"
        );
        let turn_ended = view.thread.last_turn_ended_at.unwrap();
        // It takes messages meanwhile, and cannot be put away.
        assert!(!view.thread.status.is_busy());
        world.refusal(&id, settle(true)).await;

        let done = |view: &ThreadView| view.thread.reason.is_none() && view.thread.is_done();
        let view = world.until(&id, done).await;
        assert_eq!(view.thread.status, ThreadStatus::Idle);
        assert!(view.thread.last_turn_ended_at.unwrap() > turn_ended);
        // Told once, at the very end.
        let mut before = None;
        let mut news = Vec::new();
        while let Ok(frame) = frames.try_recv() {
            if let ServerFrame::Shell {
                change: ShellChange::Thread { thread },
            } = frame
            {
                news.extend(News::of(before, &thread));
                before = Some(thread.shown_status());
            }
        }
        assert_eq!(news, [News::Finished], "{scenario}");
    }
}

#[tokio::test]
async fn a_server_left_running_does_not_keep_a_thread_working() {
    // Where the system does not tell what a command is, time decides.
    for listens in [|_: &Path| Some(true), |_: &Path| None] {
        let timing = Timing {
            command_working: Duration::from_millis(1500),
            listens,
            ..quick()
        };
        a_server_is_left_running(timing).await;
    }
}

async fn a_server_is_left_running(timing: Timing) {
    let mut world = World::with(timing).await;
    let id = world.start("devserver").await;
    let view = world.until(&id, |view| view.thread.reason.is_some()).await;
    assert!(view.thread.is_working(), "{:?}", view.thread);
    // Nothing happens, and it becomes a server all the same.
    let view = world.until(&id, |view| view.thread.is_done()).await;
    let left = StatusReason::Background {
        count: 1,
        quiet: true,
    };
    assert_eq!(view.thread.reason, Some(left));
    // Settling would still end it.
    world.refusal(&id, settle(true)).await;
    world.interrupt(&id).await;
    let view = world.view(&id).await;
    assert_eq!(view.thread.reason, None);
    assert_eq!(
        view.thread.last_turn_outcome,
        Some(TurnOutcome::Completed),
        "ending a server stops no work"
    );
    world.restart().await;
    assert_eq!(world.view(&id).await.thread.reason, None);
}

#[tokio::test]
async fn a_long_command_keeps_a_thread_working_until_it_is_a_server() {
    static LOOKS: AtomicU32 = AtomicU32::new(0);
    static LISTENS: AtomicBool = AtomicBool::new(false);
    let timing = Timing {
        command_working: Duration::from_millis(100),
        look_again: Duration::from_millis(50),
        listens: |file| {
            assert!(file.ends_with("tasks/s1.output"), "{file:?}");
            LOOKS.fetch_add(1, Ordering::Relaxed);
            Some(LISTENS.load(Ordering::Relaxed))
        },
        ..quick()
    };
    let world = World::with(timing).await;
    let (_, mut frames) = world.app.hub.connect();
    let id = world.start("devserver").await;
    // Looked at several times past its time as a young command.
    let end = Instant::now() + PATIENCE;
    while LOOKS.load(Ordering::Relaxed) < 5 {
        assert!(Instant::now() < end, "nobody looks");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let view = world.view(&id).await;
    assert!(view.thread.is_working() && !view.thread.is_done());

    LISTENS.store(true, Ordering::Relaxed);
    world.until(&id, |view| view.thread.is_done()).await;
    // It stays a server, and nobody looks any more.
    let looks = LOOKS.load(Ordering::Relaxed);
    LISTENS.store(false, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(LOOKS.load(Ordering::Relaxed), looks);
    assert!(world.view(&id).await.thread.is_done());
    let mut before = None;
    let mut news = Vec::new();
    while let Ok(frame) = frames.try_recv() {
        if let ServerFrame::Shell {
            change: ShellChange::Thread { thread },
        } = frame
        {
            news.extend(News::of(before, &thread));
            before = Some(thread.shown_status());
        }
    }
    assert_eq!(news, [News::Finished]);
}

/// Looking at a command again and again does not keep its agent for ever.
#[tokio::test]
async fn an_agent_whose_command_never_ends_leaves_in_the_end() {
    let timing = Timing {
        command_working: Duration::from_millis(50),
        look_again: Duration::from_millis(50),
        background: Duration::from_millis(1500),
        listens: |_| Some(false),
        ..quick()
    };
    let world = World::with(timing).await;
    let id = world.start("devserver").await;
    let view = world.until(&id, |view| view.thread.reason.is_some()).await;
    assert!(view.thread.is_working());
    let view = world.until(&id, |view| view.thread.reason.is_none()).await;
    assert_eq!(view.thread.status, ThreadStatus::Idle);
    assert_eq!(tools(&view)[0].status, ToolStatus::Cancelled);
}

#[tokio::test]
async fn stop_ends_background_agents_without_calling_them_done() {
    let world = World::new().await;
    let id = world.start("devserver").await;
    world.until(&id, |view| view.thread.reason.is_some()).await;
    world.interrupt(&id).await;
    let view = world.view(&id).await;
    assert_eq!(view.thread.reason, None);
    assert!(!view.thread.is_done() && !view.thread.is_unread());
    assert_eq!(
        view.thread.last_turn_outcome,
        Some(TurnOutcome::Interrupted)
    );
}

#[tokio::test]
async fn a_restart_of_the_server_leaves_nothing_working() {
    let mut world = World::new().await;
    let id = world.start("devserver").await;
    world.until(&id, |view| view.thread.reason.is_some()).await;
    world.restart().await;
    let view = world.view(&id).await;
    assert_eq!(view.thread.reason, None);
    assert!(!view.thread.is_working());
}

#[tokio::test]
async fn an_agent_with_background_work_is_kept_longer() {
    let timing = Timing {
        idle: Duration::from_millis(50),
        ..Timing::default()
    };
    let world = World::with(timing).await;
    let id = world.start("background").await;
    let told = |view: &ThreadView| said(view).last() == Some(&"The background task is done.");
    let view = world.until(&id, told).await;
    assert_eq!(tools(&view)[0].status, ToolStatus::Completed);
}

#[tokio::test]
async fn a_usage_limit_says_when_it_ends_also_after_a_restart() {
    let mut world = World::new().await;
    let id = world.start("limit").await;
    let view = world.settled(&id).await;
    assert_eq!(view.thread.status, ThreadStatus::Failed);
    let Some(StatusReason::UsageLimited {
        resets_at: Some(at),
    }) = view.thread.reason
    else {
        panic!("{:?}", view.thread);
    };
    assert!(at > now() + 2 * 60 * 60 * 1000, "{at}");
    world.restart().await;
    assert_eq!(world.view(&id).await.thread.reason, view.thread.reason);
    let view = world.turn(&id, "hello").await;
    assert_eq!(view.thread.reason, None);
    let failure = TurnFailure {
        class: FailureClass::UsageLimit,
        retry_at: Some(at),
    };
    assert_eq!(view.turns[0].failure, Some(failure));
}

#[tokio::test]
async fn a_snooze_ends_on_time_also_after_a_restart() {
    let mut world = World::new().await;
    let id = world.empty_thread().await;
    let past = world.refusal(&id, snooze(Some(now()))).await;
    assert_eq!(past, "That snooze time has passed. Choose another time.");

    let (_, mut frames) = world.app.hub.connect();
    let until = now() + 300;
    let snoozed = world.patch(&id, snooze(Some(until))).await;
    assert_eq!(snoozed.snoozed_until, Some(until));
    assert!(snoozed.snoozed_at.is_some());
    let woken = tokio::time::timeout(PATIENCE, async {
        loop {
            if let ServerFrame::Shell {
                change: ShellChange::Thread { thread },
            } = frames.recv().await.unwrap()
                && thread.woke_at.is_some()
            {
                return thread;
            }
        }
    });
    let woken = woken.await.unwrap();
    assert!(woken.woke_at >= Some(until) && woken.has_woken());
    assert_eq!((woken.snoozed_until, woken.snoozed_at), (None, None));
    assert_eq!(woken.unsettled_at, woken.woke_at, "on top again");
    let engine = &world.app.engine;
    assert!(!engine.visit(&world.app, &id).await.unwrap().has_woken());

    // Due while no server runs.
    let until = now() + 200;
    world.patch(&id, snooze(Some(until))).await;
    let forever = world.empty_thread().await;
    world.patch(&forever, snooze(Some(SNOOZE_FOREVER))).await;
    world.app.engine.shutdown(&world.app).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    world.restart().await;
    assert!(
        world.thread(&id).await.has_woken(),
        "before anyone connects"
    );
    assert!(world.thread(&forever).await.is_snoozed());
    let next = alarm::wake_due(&world.app, now() + 9 * DAY).await.unwrap();
    assert_eq!(next, None, "it waits for the user only");
}

#[tokio::test]
async fn a_snooze_ends_when_the_agent_needs_the_user() {
    let world = World::new().await;
    let until = Some(now() + DAY);
    let id = world
        .start_in(Supervised, "run `sleep 0.3` then edit")
        .await;
    let request = world.request(&id).await;
    let refused = world.refusal(&id, snooze(until)).await;
    assert!(refused.contains("Answer it before snoozing"), "{refused}");
    let allow = RequestAnswer::Allow {
        scope: AllowScope::Once,
    };
    world.respond(&request, allow).await.unwrap();
    assert!(world.patch(&id, snooze(until)).await.is_snoozed());
    world.request(&id).await;
    let thread = world.thread(&id).await;
    assert!(!thread.is_snoozed() && thread.woke_at.is_some());
    world.interrupt(&id).await;
    world.settled(&id).await;

    for (prompt, wakes) in [
        ("run `sleep 0.3`", false),
        ("run `sleep 0.3` then fail", true),
    ] {
        let id = world.start(prompt).await;
        world.patch(&id, snooze(until)).await;
        let thread = world.settled(&id).await.thread;
        assert_eq!(thread.is_snoozed(), !wakes, "{prompt}");
        assert_eq!(thread.woke_at.is_some(), wakes, "{prompt}");
    }
}

#[tokio::test]
async fn only_the_user_ends_a_snooze_by_writing() {
    let world = World::new().await;
    let id = world.empty_thread().await;
    world.patch(&id, snooze(Some(SNOOZE_FOREVER))).await;
    let engine = &world.app.engine;
    engine
        .relay(&world.app, &id, "key", text("hello"), Delivery::Queue)
        .await
        .unwrap();
    let thread = world.settled(&id).await.thread;
    assert!(thread.is_snoozed());
    assert_eq!(thread.last_user_message_at, None);
    let thread = world.turn(&id, "hello").await.thread;
    assert!(!thread.is_snoozed() && thread.last_user_message_at.is_some());
    assert_eq!(thread.woke_at, None, "the user knows");

    world.patch(&id, snooze(Some(SNOOZE_FOREVER))).await;
    let woken = world.patch(&id, snooze(None)).await;
    assert!(!woken.is_snoozed() && woken.woke_at.is_none());
}

#[tokio::test]
async fn old_threads_settle_by_themselves_unless_they_should_stay() {
    let world = World::new().await;
    world.set(|settings| settings.settle_after_days = 7).await;
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(world.empty_thread().await);
    }
    let [plain, pinned, snoozed, never, returned] = &ids[..] else {
        unreachable!()
    };
    world.patch(pinned, pin(true)).await;
    world.patch(snoozed, snooze(Some(SNOOZE_FOREVER))).await;
    let keep = ThreadPatch {
        auto_settle: Some(false),
        ..ThreadPatch::default()
    };
    assert!(!world.patch(never, keep).await.auto_settle);
    world.patch(returned, settle(true)).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let back = world.patch(returned, settle(false)).await;

    let limit = 7 * DAY;
    let created = world.thread(plain).await.last_activity_at;
    housekeeping::sweep(&world.app, created + limit).await;
    assert_eq!(
        world.thread(plain).await.settled_at,
        None,
        "not one ms early"
    );
    housekeeping::sweep(&world.app, back.unsettled_at.unwrap() + limit).await;
    let settled = |id: &ThreadId| {
        let id = id.clone();
        let world = &world;
        async move { world.thread(&id).await.settled_at.is_some() }
    };
    assert!(settled(plain).await);
    for id in [pinned, snoozed, never, returned] {
        assert!(!settled(id).await);
    }
    housekeeping::sweep(&world.app, back.unsettled_at.unwrap() + limit + 1).await;
    assert!(settled(returned).await);
}

#[tokio::test]
async fn a_merged_pull_request_settles_its_thread_once() {
    let world = World::new().await;
    let pr = |state| PullRequest {
        number: 1,
        url: "https://example.com/1".into(),
        title: "One".into(),
        state,
        checks: CheckState::None,
        base: "main".into(),
        head: "one".into(),
    };
    let found = async |id: &ThreadId, state| {
        let engine = &world.app.engine;
        let found = Some(pr(state));
        let touched = engine.touch(&world.app, id, |thread| thread.pull_request = found);
        touched.await.unwrap()
    };
    let id = world.empty_thread().await;
    assert_eq!(found(&id, PrState::Open).await.settled_at, None);
    assert!(found(&id, PrState::Merged).await.settled_at.is_some());
    world.patch(&id, settle(false)).await;
    assert_eq!(
        found(&id, PrState::Merged).await.settled_at,
        None,
        "no news"
    );

    let pinned = world.empty_thread().await;
    world.patch(&pinned, pin(true)).await;
    assert_eq!(found(&pinned, PrState::Closed).await.settled_at, None);
    world.set(|settings| settings.settle_on_merge = false).await;
    let id = world.empty_thread().await;
    assert_eq!(found(&id, PrState::Closed).await.settled_at, None);
}

#[tokio::test]
async fn threads_stay_where_the_user_puts_them() {
    let world = World::new().await;
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(world.empty_thread().await);
        // Dates decide the order until then.
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
    let [a, b, c, d] = &ids[..] else {
        unreachable!()
    };
    let order = |ids: [&ThreadId; 4]| ids.map(ThreadId::clone).to_vec();
    assert_eq!(world.section(false).await, order([d, c, b, a]));
    use ThreadSection::*;
    world.reorder(a, Active, Some(c)).await.unwrap();
    assert_eq!(world.section(false).await, order([d, a, c, b]));
    world.reorder(d, Active, None).await.unwrap();
    assert_eq!(world.section(false).await, order([a, c, b, d]));
    world.reorder(b, Active, Some(a)).await.unwrap();
    assert_eq!(world.section(false).await, order([b, a, c, d]));
    // A thread with news goes to the top again.
    tokio::time::sleep(Duration::from_millis(3)).await;
    world.turn(d, "hello").await;
    assert_eq!(world.section(false).await, order([d, b, a, c]));

    // Dropped among pinned threads nobody ever moved: all of them get a key.
    world.patch(a, pin(true)).await;
    world.patch(b, pin(true)).await;
    assert_eq!(world.section(true).await, [b.clone(), a.clone()]);
    world.reorder(c, Pinned, Some(a)).await.unwrap();
    assert_eq!(world.section(true).await, [b.clone(), c.clone(), a.clone()]);
    world.reorder(a, Pinned, Some(b)).await.unwrap();
    assert_eq!(world.section(true).await, [a.clone(), b.clone(), c.clone()]);

    let gone = world.reorder(a, Pinned, Some(d)).await;
    assert!(is_refused(gone, ErrorCode::Conflict), "d is not pinned");
    world.patch(d, settle(true)).await;
    let moved = world.reorder(d, Pinned, Some(c)).await.unwrap();
    assert!(moved.pinned && moved.settled_at.is_none());
    assert_eq!(world.section(true).await, order([a, b, d, c]));
    let moved = world.reorder(d, Active, None).await.unwrap();
    assert!(!moved.pinned && moved.pin_order_key.is_none());
    let unknown = world.reorder(&"nope".into(), Active, None).await;
    assert!(is_refused(unknown, ErrorCode::NotFound));
}

#[tokio::test]
async fn a_thread_is_named_again_after_its_conversation() {
    let world = World::new().await;
    let id = world.empty_thread().await;
    let engine = &world.app.engine;
    let nothing = engine.retitle(&world.app, &id).await;
    assert!(is_refused(nothing, ErrorCode::Conflict));
    world.turn(&id, "hello there").await;
    let patch = ThreadPatch {
        title: Some("Mine".into()),
        ..ThreadPatch::default()
    };
    world.patch(&id, patch).await;
    let thread = engine.retitle(&world.app, &id).await.unwrap();
    assert_eq!(thread.title, "hello there", "nobody writes titles");

    let writer = WriterConfig {
        agent: "other".into(),
        model: None,
    };
    world.set(|settings| settings.writer = Some(writer)).await;
    let thread = engine.retitle(&world.app, &id).await.unwrap();
    assert_ne!(thread.title, "hello there");
    let unknown = engine.retitle(&world.app, &"nope".into()).await;
    assert!(is_refused(unknown, ErrorCode::NotFound));
}

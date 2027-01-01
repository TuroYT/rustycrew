//! Keeps the machine awake while an agent works.
//!
//! What counts is a turn that starts or runs, and what one left running in the background.
//! A thread that waits for a person does not: it can wait for days.

use crate::{Shared, util::lock};
use rustycrew_platform::{awake, program};
use rustycrew_proto::*;
use std::{future::Future, sync::Mutex, time::Duration};
use tokio::{task::JoinHandle, time::Instant};

/// How often the threads are looked at.
const EVERY: Duration = Duration::from_secs(5);
/// Held this long after the last work, so that a machine nobody touched for hours does not
/// fall asleep between two queued messages.
const GRACE: Duration = Duration::from_secs(30);
/// The wait after a failure, doubled each time up to the second one.
const RETRY: (Duration, Duration) = (Duration::from_secs(30), Duration::from_secs(10 * 60));

/// What holds the machine awake. Replaced in tests.
trait Holder: Send + 'static {
    type Hold: Send + 'static;
    fn take(&mut self) -> impl Future<Output = Result<Self::Hold, awake::Failure>> + Send;
    fn is_lost(hold: &mut Self::Hold) -> bool;
}

struct System;

impl Holder for System {
    type Hold = awake::Hold;

    async fn take(&mut self) -> Result<awake::Hold, awake::Failure> {
        let path = program::search_path();
        awake::Hold::take(&path, PRODUCT, "Agents are working").await
    }

    fn is_lost(hold: &mut awake::Hold) -> bool {
        hold.is_lost()
    }
}

struct Keeper<H: Holder> {
    holder: H,
    hold: Option<H::Hold>,
    problem: Option<AwakeProblem>,
    last_work: Option<Instant>,
    /// No new try before this, and the wait after the next failure.
    wait: Option<(Instant, Duration)>,
}

impl<H: Holder> Keeper<H> {
    fn new(holder: H) -> Self {
        Self {
            holder,
            hold: None,
            problem: None,
            last_work: None,
            wait: None,
        }
    }

    async fn step(&mut self, enabled: bool, working: bool) -> Awake {
        let now = Instant::now();
        if working {
            self.last_work = Some(now);
        }
        let recent = self.last_work.is_some_and(|at| now - at < GRACE);
        if self.hold.as_mut().is_some_and(H::is_lost) {
            tracing::warn!("the system stopped keeping the machine awake");
            self.hold = None;
            self.failed(AwakeProblem::Refused);
        }
        if !enabled {
            self.hold = None;
            self.problem = None;
            self.wait = None;
        } else if !recent {
            self.hold = None;
        } else if self.hold.is_none() && self.wait.is_none_or(|(at, _)| Instant::now() >= at) {
            match self.holder.take().await {
                Ok(hold) => {
                    tracing::info!("keeping the machine awake while agents work");
                    self.hold = Some(hold);
                    self.problem = None;
                    // The wait is kept: a hold lost right away is not taken again at once.
                }
                Err(failure) => {
                    if self.problem.is_none() {
                        tracing::warn!("cannot keep the machine awake: {failure:?}");
                    }
                    self.failed(match failure {
                        awake::Failure::Missing => AwakeProblem::Missing,
                        awake::Failure::Refused(_) => AwakeProblem::Refused,
                    });
                }
            }
        }
        Awake {
            held: self.hold.is_some(),
            problem: self.problem,
        }
    }

    fn failed(&mut self, problem: AwakeProblem) {
        let pause = self.wait.map_or(RETRY.0, |(_, pause)| pause);
        self.wait = Some((Instant::now() + pause, (pause * 2).min(RETRY.1)));
        self.problem = Some(problem);
    }
}

/// Whether this thread has something to keep the machine awake for.
fn is_working(status: ThreadStatus, reason: Option<&StatusReason>) -> bool {
    matches!(status, ThreadStatus::Starting | ThreadStatus::Running)
        || matches!(
            reason,
            Some(StatusReason::Background {
                count: 1..,
                quiet: false
            })
        )
}

#[derive(Default)]
pub struct KeepAwake {
    shown: Mutex<Awake>,
    running: Mutex<Option<JoinHandle<()>>>,
}

impl KeepAwake {
    pub fn get(&self) -> Awake {
        *lock(&self.shown)
    }

    /// Looks at the threads until [`Self::stop`].
    pub(crate) fn start(&self, app: &Shared) {
        self.start_with(app, System, EVERY);
    }

    fn start_with<H: Holder>(&self, app: &Shared, holder: H, every: Duration) {
        let app = std::sync::Arc::downgrade(app);
        *lock(&self.running) = Some(tokio::spawn(async move {
            let mut keeper = Keeper::new(holder);
            loop {
                let Some(app) = app.upgrade() else { return };
                // What cannot be read is left as it was.
                if let Ok(settings) = app.store.settings().await {
                    // The threads are only read while the answer matters.
                    let working = match settings.keep_awake {
                        true => app.store.threads(false).await.ok().map(|threads| {
                            threads
                                .iter()
                                .any(|t| is_working(t.status, t.reason.as_ref()))
                        }),
                        false => Some(false),
                    };
                    if let Some(working) = working {
                        let shown = keeper.step(settings.keep_awake, working).await;
                        *lock(&app.awake.shown) = shown;
                    }
                }
                drop(app);
                tokio::time::sleep(every).await;
            }
        }));
    }

    /// Lets the machine sleep again. Does not wait for a system that is slow to answer.
    pub(crate) async fn stop(&self) {
        let running = lock(&self.running).take();
        if let Some(task) = running {
            // Ending the task drops what it holds.
            task.abort();
            let _ = task.await;
        }
        lock(&self.shown).held = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::harness::World;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    };
    use tokio::time::advance;

    #[derive(Clone, Default)]
    struct Fake {
        taken: Arc<AtomicUsize>,
        live: Arc<AtomicUsize>,
        refuses: Arc<AtomicBool>,
        loses: Arc<AtomicBool>,
    }

    struct FakeHold(Fake);

    impl Drop for FakeHold {
        fn drop(&mut self) {
            self.0.live.fetch_sub(1, SeqCst);
        }
    }

    impl Holder for Fake {
        type Hold = FakeHold;

        async fn take(&mut self) -> Result<FakeHold, awake::Failure> {
            self.taken.fetch_add(1, SeqCst);
            if self.refuses.load(SeqCst) {
                return Err(awake::Failure::Refused("no".into()));
            }
            self.live.fetch_add(1, SeqCst);
            Ok(FakeHold(self.clone()))
        }

        fn is_lost(hold: &mut FakeHold) -> bool {
            hold.0.loses.load(SeqCst)
        }
    }

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_thread_that_waits_for_a_person_does_not_count() {
        use ThreadStatus::*;
        for status in [Starting, Running] {
            assert!(is_working(status, None), "{status:?}");
        }
        for status in [Idle, NeedsApproval, NeedsAnswer, Failed, Unknown] {
            assert!(!is_working(status, None), "{status:?}");
        }
        let left = |count, quiet| StatusReason::Background { count, quiet };
        assert!(is_working(Idle, Some(&left(1, false))));
        // Servers that were left running, and nothing at all.
        assert!(!is_working(Idle, Some(&left(2, true))));
        assert!(!is_working(Idle, Some(&left(0, false))));
    }

    const PATIENCE: Duration = Duration::from_secs(30);
    const LOOK: Duration = Duration::from_millis(20);

    async fn live(fake: &Fake, wanted: usize) {
        let reached = async {
            while fake.live.load(SeqCst) != wanted {
                tokio::time::sleep(LOOK).await;
            }
        };
        let reached = tokio::time::timeout(PATIENCE, reached).await;
        assert!(reached.is_ok(), "never {wanted} holds");
    }

    #[tokio::test]
    async fn the_threads_of_the_server_decide_and_stopping_lets_go() {
        let world = World::new().await;
        let fake = Fake::default();
        world.app.awake.start_with(&world.app, fake.clone(), LOOK);

        let waiting = world.thread(PermissionMode::Supervised, Some("ask")).await;
        let asked = async {
            while world.stored(&waiting.id).await.status != ThreadStatus::NeedsApproval {
                tokio::time::sleep(LOOK).await;
            }
        };
        tokio::time::timeout(PATIENCE, asked).await.unwrap();
        // Several looks, none of them during the turn before it asked.
        let before = fake.taken.load(SeqCst);
        world.set(|settings| settings.keep_awake = false).await;
        live(&fake, 0).await;
        world.set(|settings| settings.keep_awake = true).await;
        tokio::time::sleep(LOOK * 10).await;
        assert_eq!(fake.taken.load(SeqCst), before);
        assert!(!world.app.awake.get().held);

        world.thread(PermissionMode::Supervised, Some("hang")).await;
        live(&fake, 1).await;
        world.app.awake.stop().await;
        assert_eq!(fake.live.load(SeqCst), 0);
        assert!(!world.app.awake.get().held);
        world.app.engine.shutdown(&world.app).await;
    }

    #[tokio::test(start_paused = true)]
    async fn it_is_held_while_agents_work_and_a_moment_after() {
        let fake = Fake::default();
        let mut keeper = Keeper::new(fake.clone());
        assert!(!keeper.step(true, false).await.held);
        assert!(keeper.step(true, true).await.held);
        assert!(keeper.step(true, true).await.held);
        advance(GRACE - SECOND).await;
        assert!(keeper.step(true, false).await.held);
        advance(SECOND).await;
        assert!(!keeper.step(true, false).await.held);
        assert_eq!((fake.taken.load(SeqCst), fake.live.load(SeqCst)), (1, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn turning_it_off_lets_go_at_once() {
        let fake = Fake::default();
        let mut keeper = Keeper::new(fake.clone());
        assert!(keeper.step(true, true).await.held);
        assert!(!keeper.step(false, true).await.held);
        assert_eq!(fake.live.load(SeqCst), 0);
        assert!(keeper.step(true, true).await.held);
        drop(keeper);
        assert_eq!(fake.live.load(SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_is_told_and_tried_again_less_and_less_often() {
        let fake = Fake::default();
        fake.refuses.store(true, SeqCst);
        let mut keeper = Keeper::new(fake.clone());
        let shown = keeper.step(true, true).await;
        assert_eq!(shown.problem, Some(AwakeProblem::Refused));
        for (pause, tries) in [(RETRY.0, 2), (RETRY.0 * 2, 3)] {
            advance(pause - SECOND).await;
            keeper.step(true, true).await;
            assert_eq!(fake.taken.load(SeqCst), tries - 1);
            advance(SECOND).await;
            keeper.step(true, true).await;
            assert_eq!(fake.taken.load(SeqCst), tries);
        }
        for _ in 0..8 {
            advance(RETRY.1).await;
            keeper.step(true, true).await;
        }
        assert_eq!(keeper.wait.map(|(_, pause)| pause), Some(RETRY.1));
        fake.refuses.store(false, SeqCst);
        advance(RETRY.1).await;
        let shown = keeper.step(true, true).await;
        assert!(shown.held && shown.problem.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_hold_the_system_ends_is_not_shown_as_held() {
        let fake = Fake::default();
        let mut keeper = Keeper::new(fake.clone());
        keeper.step(true, true).await;
        fake.loses.store(true, SeqCst);
        let shown = keeper.step(true, true).await;
        assert!(!shown.held);
        assert_eq!(shown.problem, Some(AwakeProblem::Refused));
        assert_eq!(fake.taken.load(SeqCst), 1);
        fake.loses.store(false, SeqCst);
        advance(RETRY.0).await;
        assert!(keeper.step(true, true).await.held);
    }
}

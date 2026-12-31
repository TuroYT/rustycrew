use super::run::{self, Host, Trigger};
use crate::engine::{NewThread, Reply};
use jiff::tz::TimeZone;
use rustycrew_proto::*;
use rustycrew_store::{ScheduleMaker, Store};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

const NOW: Millis = 1_800_000_000_000;
const MINUTE: Millis = 60_000;

struct Fake {
    store: Store,
    started: Mutex<Vec<NewThread>>,
    sent: Mutex<Vec<(ThreadId, String, String)>>,
    published: Mutex<usize>,
    /// Makes the next start or send fail.
    fail: Mutex<Option<RpcError>>,
    /// Status of the threads it creates.
    status: Mutex<ThreadStatus>,
    slow: AtomicBool,
    /// Runs while a thread is being started.
    during_start: Mutex<Option<ScheduleId>>,
    _home: tempfile::TempDir,
}

impl Host for Arc<Fake> {
    fn store(&self) -> &Store {
        &self.store
    }
    async fn start_thread(&self, new: NewThread) -> Reply<Thread> {
        if self.slow.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let doomed = self.during_start.lock().unwrap().take();
        if let Some(id) = doomed {
            run::delete(self, &id).await.unwrap();
        }
        if let Some(error) = self.fail.lock().unwrap().take() {
            return Err(error);
        }
        let n = self.started.lock().unwrap().len();
        let mut made = thread(&format!("made{n}"), &new.project_id);
        made.status = *self.status.lock().unwrap();
        made.origin = new.origin.clone();
        self.store.thread_save(&made).await.unwrap();
        self.started.lock().unwrap().push(new);
        Ok(made)
    }
    async fn send(&self, id: &ThreadId, key: &str, message: MessageInput) -> Reply<()> {
        if let Some(error) = self.fail.lock().unwrap().take() {
            return Err(error);
        }
        self.sent
            .lock()
            .unwrap()
            .push((id.clone(), key.to_owned(), message.text));
        Ok(())
    }
    fn publish(&self, _schedules: Vec<Schedule>) {
        *self.published.lock().unwrap() += 1;
    }
}

fn thread(id: &str, project: &ProjectId) -> Thread {
    let workspace = Workspace {
        kind: WorkspaceKind::Local,
        path: "/tmp/p".into(),
        branch: None,
        base_branch: None,
        borrowed: false,
    };
    Thread::new(id.into(), project.clone(), id, config(), workspace, 1)
}

fn config() -> RunConfig {
    RunConfig {
        agent: "claude".into(),
        model: None,
        effort: None,
        mode: PermissionMode::Supervised,
        plan: false,
        options: Default::default(),
    }
}

async fn fake() -> Arc<Fake> {
    let home = tempfile::tempdir().unwrap();
    let store = Store::open(&home.path().join("db.sqlite")).unwrap();
    let project = Project {
        id: "p".into(),
        name: "p".into(),
        path: "/tmp/p".into(),
        is_git: false,
        default_branch: None,
        missing: false,
        position: 0,
        pinned: false,
        created_at: 1,
        default_config: None,
        default_workspace: None,
        actions: Vec::new(),
        scratch: false,
        agent_browser: None,
    };
    store.project_save(&project).await.unwrap();
    store.thread_save(&thread("t", &"p".into())).await.unwrap();
    Arc::new(Fake {
        store,
        started: Mutex::default(),
        sent: Mutex::default(),
        published: Mutex::default(),
        fail: Mutex::default(),
        status: Mutex::new(ThreadStatus::Idle),
        slow: AtomicBool::new(false),
        during_start: Mutex::default(),
        _home: home,
    })
}

fn spec(recurrence: Recurrence) -> ScheduleSpec {
    ScheduleSpec {
        name: "Nightly".into(),
        prompt: "Check the build".into(),
        recurrence,
        target: ScheduleTarget::NewThread {
            project_id: "p".into(),
            config: config(),
            workspace: WorkspaceKind::Local,
        },
        enabled: true,
        time_zone: None,
    }
}

fn every(minutes: u32) -> Recurrence {
    Recurrence::Every { minutes }
}

async fn save(host: &Arc<Fake>, spec: ScheduleSpec) -> Reply<Schedule> {
    run::save(host, None, spec, NOW, &TimeZone::UTC).await
}

async fn stored(host: &Arc<Fake>, id: &ScheduleId) -> Schedule {
    let all = host.store.schedules().await.unwrap();
    all.into_iter().find(|s| s.id == *id).unwrap()
}

async fn fire(host: &Arc<Fake>, id: &ScheduleId, trigger: Trigger, now: Millis) -> Reply<()> {
    run::fire(host, id, trigger, now, &TimeZone::UTC).await
}

fn started(host: &Arc<Fake>) -> usize {
    host.started.lock().unwrap().len()
}

async fn invalid(host: &Arc<Fake>, spec: ScheduleSpec) -> String {
    let error = save(host, spec).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Invalid, "{}", error.message);
    error.message
}

#[tokio::test]
async fn bad_schedules_are_refused_with_a_reason() {
    let host = fake().await;
    let mut blank = spec(every(5));
    blank.name = "   ".into();
    assert!(invalid(&host, blank).await.contains("name"));

    let mut long = spec(every(5));
    long.name = "é".repeat(121);
    assert!(invalid(&host, long).await.contains("120"));

    let mut empty = spec(every(5));
    empty.prompt = " \n".into();
    assert!(invalid(&host, empty).await.contains("prompt"));

    let mut huge = spec(every(5));
    huge.prompt = "x".repeat(MAX_MESSAGE_CHARS + 1);
    assert!(invalid(&host, huge).await.contains("characters"));

    assert!(invalid(&host, spec(every(0))).await.contains("minutes"));
    let past = Recurrence::Once { at: NOW };
    assert!(invalid(&host, spec(past)).await.contains("past"));
    let hour = Recurrence::Daily {
        hour: 24,
        minute: 0,
        weekdays: vec![],
    };
    assert!(invalid(&host, spec(hour)).await.contains("00:00"));

    let mut lost = spec(every(5));
    lost.target = ScheduleTarget::NewThread {
        project_id: "nope".into(),
        config: config(),
        workspace: WorkspaceKind::Local,
    };
    let error = save(&host, lost).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);

    let mut lost = spec(every(5));
    lost.target = ScheduleTarget::Thread {
        thread_id: "nope".into(),
    };
    assert_eq!(
        save(&host, lost).await.unwrap_err().code,
        ErrorCode::NotFound
    );
    assert!(host.store.schedules().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_archived_thread_cannot_be_a_target() {
    let host = fake().await;
    let mut archived = thread("old", &"p".into());
    archived.archived_at = Some(5);
    host.store.thread_save(&archived).await.unwrap();
    let mut target = spec(every(5));
    target.target = ScheduleTarget::Thread {
        thread_id: "old".into(),
    };
    let error = save(&host, target).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
}

#[tokio::test]
async fn weekdays_are_sorted_deduplicated_and_all_seven_mean_every_day() {
    let host = fake().await;
    let days = |weekdays: Vec<u8>| {
        spec(Recurrence::Daily {
            hour: 9,
            minute: 0,
            weekdays,
        })
    };
    let saved = save(&host, days(vec![4, 0, 4])).await.unwrap();
    let Recurrence::Daily { weekdays, .. } = saved.spec.recurrence else {
        panic!("not daily")
    };
    assert_eq!(weekdays, [0, 4]);
    let saved = save(&host, days(vec![6, 5, 4, 3, 2, 1, 0, 3]))
        .await
        .unwrap();
    let Recurrence::Daily { weekdays, .. } = saved.spec.recurrence else {
        panic!("not daily")
    };
    assert!(weekdays.is_empty());
}

#[tokio::test]
async fn editing_keeps_the_next_run_unless_the_timing_changes() {
    let host = fake().await;
    let saved = save(&host, spec(every(30))).await.unwrap();
    assert_eq!(saved.next_run_at, Some(NOW + 30 * MINUTE));

    let mut renamed = saved.spec.clone();
    renamed.name = "Renamed".into();
    let later = NOW + 10 * MINUTE;
    let edited = run::save(
        &host,
        Some(saved.id.clone()),
        renamed,
        later,
        &TimeZone::UTC,
    )
    .await
    .unwrap();
    assert_eq!(
        edited.next_run_at, saved.next_run_at,
        "a rename is not a restart"
    );
    assert_eq!(edited.spec.name, "Renamed");

    let mut faster = edited.spec.clone();
    faster.recurrence = every(5);
    let edited = run::save(&host, Some(saved.id.clone()), faster, later, &TimeZone::UTC)
        .await
        .unwrap();
    assert_eq!(edited.next_run_at, Some(later + 5 * MINUTE));

    let mut off = edited.spec.clone();
    off.enabled = false;
    let off = run::save(&host, Some(saved.id.clone()), off, later, &TimeZone::UTC)
        .await
        .unwrap();
    assert_eq!(off.next_run_at, None);

    let mut on = off.spec.clone();
    on.enabled = true;
    let on = run::save(&host, Some(saved.id.clone()), on, later, &TimeZone::UTC)
        .await
        .unwrap();
    assert_eq!(on.next_run_at, Some(later + 5 * MINUTE));

    let gone = run::save(&host, Some("nope".into()), on.spec, later, &TimeZone::UTC).await;
    assert_eq!(gone.unwrap_err().code, ErrorCode::NotFound);
}

#[tokio::test]
async fn a_run_missed_while_off_fires_once() {
    let host = fake().await;
    let saved = save(&host, spec(every(10))).await.unwrap();
    // The server was off for a day: many runs were missed.
    let back = NOW + 24 * 60 * MINUTE;
    let all = run::repair(&host, back, &TimeZone::UTC).await.unwrap();
    assert_eq!(
        all[0].next_run_at, saved.next_run_at,
        "repair leaves a due run alone"
    );

    fire(&host, &saved.id, Trigger::Due, back).await.unwrap();
    assert_eq!(started(&host), 1);
    let after = stored(&host, &saved.id).await;
    assert_eq!(after.next_run_at, Some(back + 10 * MINUTE));
    assert_eq!(after.last_run_at, Some(back));
    assert_eq!(after.last_thread_id, Some("made0".into()));

    // The loop looks again before the thread is done: nothing starts twice.
    fire(&host, &saved.id, Trigger::Due, back + 1)
        .await
        .unwrap();
    assert_eq!(started(&host), 1);
}

#[tokio::test]
async fn a_run_that_is_not_due_does_not_start() {
    let host = fake().await;
    let saved = save(&host, spec(every(10))).await.unwrap();
    fire(&host, &saved.id, Trigger::Due, NOW + 9 * MINUTE)
        .await
        .unwrap();
    assert_eq!(started(&host), 0);

    let mut off = saved.spec.clone();
    off.enabled = false;
    run::save(&host, Some(saved.id.clone()), off, NOW, &TimeZone::UTC)
        .await
        .unwrap();
    fire(&host, &saved.id, Trigger::Due, NOW + 99 * MINUTE)
        .await
        .unwrap();
    assert_eq!(started(&host), 0);
}

#[tokio::test]
async fn a_schedule_never_overlaps_itself() {
    let host = fake().await;
    *host.status.lock().unwrap() = ThreadStatus::Running;
    let saved = save(&host, spec(every(5))).await.unwrap();
    let first = NOW + 5 * MINUTE;
    fire(&host, &saved.id, Trigger::Due, first).await.unwrap();
    assert_eq!(started(&host), 1);

    // Next time comes, the thread of the first run is still working: the run waits.
    let second = first + 5 * MINUTE;
    fire(&host, &saved.id, Trigger::Due, second).await.unwrap();
    assert_eq!(started(&host), 1);
    let waiting = stored(&host, &saved.id).await;
    assert_eq!(waiting.next_run_at, Some(second), "still due, not skipped");

    // A person cannot start a second one either, and is told why.
    let error = fire(&host, &saved.id, Trigger::Manual, second)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    assert!(error.message.contains("still working"));

    // The thread finishes: the waiting run starts, once.
    let mut done = host.store.thread(&"made0".into()).await.unwrap().unwrap();
    done.status = ThreadStatus::Idle;
    host.store.thread_save(&done).await.unwrap();
    fire(&host, &saved.id, Trigger::Due, second + 1)
        .await
        .unwrap();
    fire(&host, &saved.id, Trigger::Due, second + 2)
        .await
        .unwrap();
    assert_eq!(started(&host), 2);
}

#[tokio::test]
async fn two_runs_at_the_same_instant_start_one_thread() {
    let host = fake().await;
    host.slow.store(true, Ordering::SeqCst);
    let saved = save(&host, spec(every(5))).await.unwrap();
    let at = NOW + 5 * MINUTE;
    let (a, b, c) = tokio::join!(
        fire(&host, &saved.id, Trigger::Due, at),
        fire(&host, &saved.id, Trigger::Due, at),
        fire(&host, &saved.id, Trigger::Manual, at),
    );
    a.unwrap();
    b.unwrap();
    // The manual one lost the race and says so.
    assert_eq!(c.unwrap_err().code, ErrorCode::Conflict);
    assert_eq!(started(&host), 1);
}

#[tokio::test]
async fn a_failed_run_keeps_its_reason_and_the_schedule_moves_on() {
    let host = fake().await;
    let saved = save(&host, spec(every(5))).await.unwrap();
    let at = NOW + 5 * MINUTE;
    *host.fail.lock().unwrap() = Some(RpcError::new(
        ErrorCode::External,
        format!("Claude Code is not installed.{}", "é".repeat(500)),
    ));
    fire(&host, &saved.id, Trigger::Due, at).await.unwrap();
    let broken = stored(&host, &saved.id).await;
    let error = broken.last_error.unwrap();
    assert!(error.starts_with("Claude Code is not installed."));
    assert_eq!(error.chars().count(), 400, "cut on a character boundary");
    assert_eq!(
        broken.next_run_at,
        Some(at + 5 * MINUTE),
        "no hot loop on a broken target"
    );
    assert_eq!(broken.last_thread_id, None);

    // The next run works and clears the error.
    fire(&host, &saved.id, Trigger::Due, at + 5 * MINUTE)
        .await
        .unwrap();
    let fixed = stored(&host, &saved.id).await;
    assert_eq!(fixed.last_error, None);
    assert_eq!(fixed.last_thread_id, Some("made0".into()));
}

#[tokio::test]
async fn a_manual_run_reports_its_failure_and_leaves_the_timing_alone() {
    let host = fake().await;
    let saved = save(&host, spec(every(60))).await.unwrap();
    *host.fail.lock().unwrap() = Some(RpcError::new(ErrorCode::External, "No agent."));
    let error = fire(&host, &saved.id, Trigger::Manual, NOW + 1)
        .await
        .unwrap_err();
    assert_eq!(error.message, "No agent.");
    let after = stored(&host, &saved.id).await;
    assert_eq!(after.last_error.as_deref(), Some("No agent."));
    assert_eq!(after.next_run_at, saved.next_run_at);

    fire(&host, &saved.id, Trigger::Manual, NOW + 2)
        .await
        .unwrap();
    let after = stored(&host, &saved.id).await;
    assert_eq!(after.next_run_at, saved.next_run_at);
    assert_eq!(after.last_run_at, Some(NOW + 2));
    assert_eq!(started(&host), 1);
}

#[tokio::test]
async fn a_single_run_happens_once_and_switches_itself_off() {
    let host = fake().await;
    let at = NOW + 5 * MINUTE;
    let saved = save(&host, spec(Recurrence::Once { at })).await.unwrap();
    assert_eq!(saved.next_run_at, Some(at));
    fire(&host, &saved.id, Trigger::Due, at).await.unwrap();
    let done = stored(&host, &saved.id).await;
    assert_eq!((done.next_run_at, done.spec.enabled), (None, false));
    assert_eq!(started(&host), 1);

    // Nothing brings it back, not even the repair at startup.
    run::repair(&host, at + 1, &TimeZone::UTC).await.unwrap();
    fire(&host, &saved.id, Trigger::Due, at + MINUTE)
        .await
        .unwrap();
    assert_eq!(started(&host), 1);

    // Turning it on again with a time in the past is refused.
    let mut again = done.spec.clone();
    again.enabled = true;
    let error = run::save(&host, Some(saved.id), again, at + 2, &TimeZone::UTC)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Invalid);
}

#[tokio::test]
async fn a_single_run_that_was_missed_is_still_owed_after_a_restart() {
    let host = fake().await;
    let at = NOW + 5 * MINUTE;
    let saved = save(&host, spec(Recurrence::Once { at })).await.unwrap();
    // A schedule written by an older version, or damaged: enabled, never run, no next run.
    let mut damaged = saved.clone();
    damaged.next_run_at = None;
    host.store.schedule_save(&damaged).await.unwrap();

    let all = run::repair(&host, at + 60 * MINUTE, &TimeZone::UTC)
        .await
        .unwrap();
    assert_eq!(all[0].next_run_at, Some(at));
    fire(&host, &saved.id, Trigger::Due, at + 60 * MINUTE)
        .await
        .unwrap();
    assert_eq!(started(&host), 1);
    // And editing the name of an overdue single run does not refuse it.
    let mut overdue = saved.clone();
    overdue.next_run_at = Some(at);
    host.store.schedule_save(&overdue).await.unwrap();
    let mut renamed = overdue.spec.clone();
    renamed.name = "Other".into();
    run::save(&host, Some(saved.id), renamed, at + 1, &TimeZone::UTC)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_enabled_schedule_without_a_next_run_gets_one() {
    let host = fake().await;
    let saved = save(&host, spec(every(15))).await.unwrap();
    let mut damaged = saved.clone();
    damaged.next_run_at = None;
    host.store.schedule_save(&damaged).await.unwrap();
    let all = run::repair(&host, NOW, &TimeZone::UTC).await.unwrap();
    assert_eq!(all[0].next_run_at, Some(NOW + 15 * MINUTE));
    assert_eq!(
        stored(&host, &saved.id).await.next_run_at,
        all[0].next_run_at
    );
    let published = *host.published.lock().unwrap();
    run::repair(&host, NOW, &TimeZone::UTC).await.unwrap();
    assert_eq!(
        *host.published.lock().unwrap(),
        published,
        "nothing changed, nothing sent"
    );
}

#[tokio::test]
async fn a_message_to_a_thread_has_a_key_that_repeats_for_the_same_run() {
    let host = fake().await;
    let mut target = spec(every(5));
    target.target = ScheduleTarget::Thread {
        thread_id: "t".into(),
    };
    let saved = save(&host, target).await.unwrap();
    let at = NOW + 5 * MINUTE;
    fire(&host, &saved.id, Trigger::Due, at + 700)
        .await
        .unwrap();
    let sent = host.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, ThreadId::new("t"));
    assert_eq!(sent[0].1, format!("schedule:{}:{at}", saved.id));
    assert_eq!(sent[0].2, "Check the build");
    assert_eq!(
        stored(&host, &saved.id).await.last_thread_id,
        Some("t".into())
    );
}

#[tokio::test]
async fn a_thread_that_disappeared_or_is_busy_is_reported_not_retried() {
    let host = fake().await;
    let mut target = spec(every(5));
    target.target = ScheduleTarget::Thread {
        thread_id: "t".into(),
    };
    let saved = save(&host, target).await.unwrap();
    let at = NOW + 5 * MINUTE;

    let mut busy = thread("t", &"p".into());
    busy.status = ThreadStatus::NeedsApproval;
    host.store.thread_save(&busy).await.unwrap();
    fire(&host, &saved.id, Trigger::Due, at).await.unwrap();
    assert!(host.sent.lock().unwrap().is_empty(), "waits for the user");

    host.store.thread_delete(&"t".into()).await.unwrap();
    fire(&host, &saved.id, Trigger::Due, at + 1).await.unwrap();
    let after = stored(&host, &saved.id).await;
    assert!(after.last_error.unwrap().contains("no longer exists"));
    assert_eq!(after.next_run_at, Some(at + 1 + 5 * MINUTE));
}

#[tokio::test]
async fn a_schedule_deleted_during_its_run_stays_deleted() {
    let host = fake().await;
    let saved = save(&host, spec(every(5))).await.unwrap();
    *host.during_start.lock().unwrap() = Some(saved.id.clone());
    fire(&host, &saved.id, Trigger::Due, NOW + 5 * MINUTE)
        .await
        .unwrap();
    assert!(host.store.schedules().await.unwrap().is_empty());
    let again = run::delete(&host, &saved.id).await.unwrap_err();
    assert_eq!(again.code, ErrorCode::NotFound);
    let run = fire(&host, &saved.id, Trigger::Manual, NOW)
        .await
        .unwrap_err();
    assert_eq!(run.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn schedules_of_a_removed_project_or_thread_are_switched_off_with_a_reason() {
    let host = fake().await;
    let project = save(&host, spec(every(5))).await.unwrap();
    let mut on_thread = spec(every(5));
    on_thread.target = ScheduleTarget::Thread {
        thread_id: "t".into(),
    };
    let thread = save(&host, on_thread).await.unwrap();

    run::target_gone(&host, None, Some(&"t".into()))
        .await
        .unwrap();
    let after = stored(&host, &thread.id).await;
    assert_eq!((after.spec.enabled, after.next_run_at), (false, None));
    assert!(after.last_error.unwrap().contains("thread"));
    assert!(stored(&host, &project.id).await.spec.enabled);

    run::target_gone(&host, Some(&"p".into()), None)
        .await
        .unwrap();
    let after = stored(&host, &project.id).await;
    assert!(!after.spec.enabled);
    assert!(after.last_error.unwrap().contains("project"));
}

async fn set_mode(host: &Arc<Fake>, id: &str, mode: PermissionMode) {
    let mut thread = host.store.thread(&id.into()).await.unwrap().unwrap();
    thread.config.mode = mode;
    host.store.thread_save(&thread).await.unwrap();
}

#[tokio::test]
async fn an_agents_schedule_never_reaches_a_thread_with_more_rights() {
    let host = fake().await;
    let mut to_thread = spec(every(5));
    to_thread.target = ScheduleTarget::Thread {
        thread_id: "t".into(),
    };
    let by = |thread: &str| {
        Some(ScheduleMaker {
            thread_id: thread.into(),
            mode: PermissionMode::AcceptEdits,
            plan: false,
        })
    };
    let zone = TimeZone::UTC;
    let made = run::save_by(&host, None, to_thread.clone(), by("maker"), NOW, &zone)
        .await
        .unwrap();
    let own = run::save_by(&host, None, to_thread.clone(), by("t"), NOW, &zone)
        .await
        .unwrap();
    let fire = async |id: &ScheduleId, now| run::fire(&host, id, Trigger::Manual, now, &zone).await;
    let sent = || host.sent.lock().unwrap().len();

    set_mode(&host, "t", PermissionMode::AcceptEdits).await;
    fire(&made.id, NOW + 1).await.unwrap();
    assert_eq!(sent(), 1);

    set_mode(&host, "t", PermissionMode::FullAccess).await;
    let error = fire(&made.id, NOW + 2).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(sent(), 1);
    let kept = stored(&host, &made.id).await;
    assert_eq!(kept.last_error.as_deref(), Some(error.message.as_str()));
    // A thread's own schedule follows the thread.
    fire(&own.id, NOW + 3).await.unwrap();
    assert_eq!(sent(), 2);

    // Switching it off and on again approves nothing, saving the form does.
    for enabled in [false, true] {
        let switched = ScheduleSpec {
            enabled,
            ..to_thread.clone()
        };
        run::save(&host, Some(made.id.clone()), switched, NOW, &zone)
            .await
            .unwrap();
        fire(&made.id, NOW + 4).await.unwrap_err();
    }
    run::save(&host, Some(made.id.clone()), to_thread, NOW, &zone)
        .await
        .unwrap();
    fire(&made.id, NOW + 5).await.unwrap();
    assert_eq!(sent(), 3);
}

#[tokio::test]
async fn the_number_of_schedules_is_bounded() {
    let host = fake().await;
    for _ in 0..200 {
        save(&host, spec(every(5))).await.unwrap();
    }
    let error = save(&host, spec(every(5))).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
}

#[tokio::test]
async fn new_threads_carry_the_name_the_prompt_and_their_origin() {
    let host = fake().await;
    let saved = save(&host, spec(every(5))).await.unwrap();
    fire(&host, &saved.id, Trigger::Due, NOW + 5 * MINUTE)
        .await
        .unwrap();
    let new = host.started.lock().unwrap()[0].clone();
    assert_eq!(new.title.as_deref(), Some("Nightly"));
    assert_eq!(new.message.unwrap().text, "Check the build");
    assert_eq!(
        new.origin,
        Some(ThreadOrigin {
            kind: OriginKind::Schedule,
            thread_id: None
        })
    );
    assert_eq!(new.project_id, ProjectId::new("p"));
}

async fn set_thread_status(host: &Arc<Fake>, id: &str, status: ThreadStatus) {
    let mut thread = host.store.thread(&id.into()).await.unwrap().unwrap();
    thread.status = status;
    host.store.thread_save(&thread).await.unwrap();
}

#[tokio::test]
async fn a_run_is_running_while_its_thread_works_and_ends_with_it() {
    let host = fake().await;
    *host.status.lock().unwrap() = ThreadStatus::Running;
    let saved = save(&host, spec(every(5))).await.unwrap();
    assert_eq!(saved.last_status, RunStatus::Never);
    assert!(!run::settle(&host).await.unwrap(), "nothing to follow yet");
    let at = NOW + 5 * MINUTE;
    fire(&host, &saved.id, Trigger::Due, at).await.unwrap();
    assert_eq!(
        stored(&host, &saved.id).await.last_status,
        RunStatus::Running
    );
    assert!(run::settle(&host).await.unwrap(), "still working");
    assert_eq!(
        stored(&host, &saved.id).await.last_status,
        RunStatus::Running
    );

    set_thread_status(&host, "made0", ThreadStatus::Idle).await;
    assert!(!run::settle(&host).await.unwrap());
    let done = stored(&host, &saved.id).await;
    assert_eq!(
        (done.last_status, done.last_error),
        (RunStatus::Succeeded, None)
    );

    // Settling again changes nothing and tells nobody.
    let told = *host.published.lock().unwrap();
    run::settle(&host).await.unwrap();
    assert_eq!(*host.published.lock().unwrap(), told);
}

#[tokio::test]
async fn a_thread_that_fails_or_vanishes_fails_the_run_with_a_reason() {
    let host = fake().await;
    *host.status.lock().unwrap() = ThreadStatus::Running;
    let saved = save(&host, spec(every(5))).await.unwrap();
    fire(&host, &saved.id, Trigger::Due, NOW + 5 * MINUTE)
        .await
        .unwrap();
    set_thread_status(&host, "made0", ThreadStatus::Failed).await;
    run::settle(&host).await.unwrap();
    let failed = stored(&host, &saved.id).await;
    assert_eq!(failed.last_status, RunStatus::Failed);
    assert!(failed.last_error.unwrap().contains("ended with an error"));

    // The next run clears the error and runs again.
    fire(&host, &saved.id, Trigger::Due, NOW + 10 * MINUTE)
        .await
        .unwrap();
    let again = stored(&host, &saved.id).await;
    assert_eq!(
        (again.last_status, again.last_error),
        (RunStatus::Running, None)
    );
    host.store.thread_delete(&"made1".into()).await.unwrap();
    run::settle(&host).await.unwrap();
    let gone = stored(&host, &saved.id).await;
    assert_eq!(gone.last_status, RunStatus::Failed);
    assert!(gone.last_error.unwrap().contains("no longer exists"));
}

#[tokio::test]
async fn a_run_that_cannot_start_is_failed_and_one_that_waits_is_queued_once() {
    let host = fake().await;
    *host.status.lock().unwrap() = ThreadStatus::Running;
    let saved = save(&host, spec(every(5))).await.unwrap();
    let first = NOW + 5 * MINUTE;
    fire(&host, &saved.id, Trigger::Due, first).await.unwrap();
    let published = *host.published.lock().unwrap();
    let second = first + 5 * MINUTE;
    for step in 0..3 {
        fire(&host, &saved.id, Trigger::Due, second + step)
            .await
            .unwrap();
    }
    assert_eq!(
        stored(&host, &saved.id).await.last_status,
        RunStatus::Queued
    );
    assert_eq!(*host.published.lock().unwrap(), published + 1, "told once");
    assert!(
        run::settle(&host).await.unwrap(),
        "a waiting run is followed"
    );

    set_thread_status(&host, "made0", ThreadStatus::Idle).await;
    *host.fail.lock().unwrap() = Some(RpcError::new(ErrorCode::External, "No agent."));
    fire(&host, &saved.id, Trigger::Due, second + 10)
        .await
        .unwrap();
    let broken = stored(&host, &saved.id).await;
    assert_eq!(broken.last_status, RunStatus::Failed);
    assert_eq!(broken.last_error.as_deref(), Some("No agent."));
}

#[tokio::test]
async fn a_schedule_reads_its_times_in_its_own_zone() {
    let host = fake().await;
    let daily = Recurrence::Daily {
        hour: 9,
        minute: 0,
        weekdays: Vec::new(),
    };
    let utc = save(&host, spec(daily.clone())).await.unwrap();
    let paris = save(
        &host,
        ScheduleSpec {
            time_zone: Some(" Europe/Paris ".into()),
            ..spec(daily.clone())
        },
    )
    .await
    .unwrap();
    assert_eq!(paris.spec.time_zone.as_deref(), Some("Europe/Paris"));
    let hour_in = |zone: &str, at: Millis| {
        let at = jiff::Timestamp::from_millisecond(at).unwrap();
        TimeZone::get(zone).unwrap().to_datetime(at).hour()
    };
    assert_eq!(hour_in("UTC", utc.next_run_at.unwrap()), 9);
    assert_eq!(hour_in("Europe/Paris", paris.next_run_at.unwrap()), 9);
    assert_ne!(utc.next_run_at, paris.next_run_at);
    // An empty name means the server's own zone.
    let blank = save(
        &host,
        ScheduleSpec {
            time_zone: Some("  ".into()),
            ..spec(daily.clone())
        },
    )
    .await
    .unwrap();
    assert_eq!(blank.spec.time_zone, None);
    assert_eq!(blank.next_run_at, utc.next_run_at);

    // Changing only the zone moves the next run.
    let moved = run::save(
        &host,
        Some(utc.id.clone()),
        ScheduleSpec {
            time_zone: Some("America/New_York".into()),
            ..spec(daily)
        },
        NOW,
        &TimeZone::UTC,
    )
    .await
    .unwrap();
    assert_eq!(hour_in("America/New_York", moved.next_run_at.unwrap()), 9);
}

#[tokio::test]
async fn a_bad_zone_name_is_refused_with_advice() {
    let host = fake().await;
    for name in ["Mars/Base", "../etc/passwd", "UTC+2", &"Europe/".repeat(20)] {
        let message = invalid(
            &host,
            ScheduleSpec {
                time_zone: Some(name.into()),
                ..spec(every(5))
            },
        )
        .await;
        assert!(message.contains("is not a time zone"), "{name}: {message}");
        assert!(
            message.chars().count() < 120,
            "a long name is cut in the message"
        );
    }
}

/// A schedule made by the agent of the thread `t`, with these rights.
async fn made_by_t(
    host: &Arc<Fake>,
    spec: ScheduleSpec,
    mode: PermissionMode,
    plan: bool,
) -> Schedule {
    let maker = ScheduleMaker {
        thread_id: "t".into(),
        mode,
        plan,
    };
    run::save_by(host, None, spec, Some(maker), NOW, &TimeZone::UTC)
        .await
        .unwrap()
}

fn with_config(mode: PermissionMode, plan: bool) -> ScheduleSpec {
    let mut spec = spec(every(5));
    spec.target = ScheduleTarget::NewThread {
        project_id: "p".into(),
        config: RunConfig {
            mode,
            plan,
            ..config()
        },
        workspace: WorkspaceKind::Local,
    };
    spec
}

async fn set_plan(host: &Arc<Fake>, id: &str, plan: bool) {
    let mut thread = host.store.thread(&id.into()).await.unwrap().unwrap();
    thread.config.plan = plan;
    host.store.thread_save(&thread).await.unwrap();
}

#[tokio::test]
async fn a_run_gets_the_rights_its_maker_has_now_and_names_it() {
    use PermissionMode::*;
    let host = fake().await;
    let made = made_by_t(&host, with_config(FullAccess, false), FullAccess, false).await;
    let person = save(&host, with_config(FullAccess, false)).await.unwrap();
    let last = || {
        let new = host.started.lock().unwrap().last().unwrap().clone();
        (new.config.mode, new.config.plan, new.origin.unwrap())
    };
    let t = ThreadId::new("t");

    // Its thread, then what it became: supervised, planning, and free again.
    for (at, mode, plan) in [
        (1, FullAccess, false),
        (2, Supervised, false),
        (3, FullAccess, true),
        (4, FullAccess, false),
    ] {
        set_mode(&host, "t", mode).await;
        set_plan(&host, "t", plan).await;
        fire(&host, &made.id, Trigger::Manual, NOW + at)
            .await
            .unwrap();
        let origin = ThreadOrigin {
            kind: OriginKind::Schedule,
            thread_id: Some(t.clone()),
        };
        assert_eq!(last(), (mode, plan, origin));
    }
    // What a person saved follows nobody.
    set_mode(&host, "t", Supervised).await;
    fire(&host, &person.id, Trigger::Manual, NOW + 5)
        .await
        .unwrap();
    let (mode, plan, origin) = last();
    assert_eq!((mode, plan, origin.thread_id), (FullAccess, false, None));

    // Without the thread, what was noted holds. More rights now give no more to the run.
    let planned = made_by_t(&host, with_config(AcceptEdits, false), AcceptEdits, true).await;
    set_mode(&host, "t", FullAccess).await;
    fire(&host, &planned.id, Trigger::Manual, NOW + 6)
        .await
        .unwrap();
    assert_eq!((last().0, last().1), (AcceptEdits, true));
    host.store.thread_delete(&t).await.unwrap();
    fire(&host, &planned.id, Trigger::Manual, NOW + 7)
        .await
        .unwrap();
    assert_eq!((last().0, last().1), (AcceptEdits, true));
}

#[tokio::test]
async fn a_plan_of_the_maker_holds_for_the_threads_it_writes_to() {
    use PermissionMode::*;
    let host = fake().await;
    host.store
        .thread_save(&thread("other", &"p".into()))
        .await
        .unwrap();
    let mut target = spec(every(5));
    target.target = ScheduleTarget::Thread {
        thread_id: "other".into(),
    };
    let sent = || host.sent.lock().unwrap().len();
    let planned = made_by_t(&host, target.clone(), FullAccess, true).await;
    set_plan(&host, "other", true).await;
    fire(&host, &planned.id, Trigger::Manual, NOW + 1)
        .await
        .unwrap();
    assert_eq!(sent(), 1);
    set_plan(&host, "other", false).await;
    let error = fire(&host, &planned.id, Trigger::Manual, NOW + 2)
        .await
        .unwrap_err();
    assert!(error.message.contains("planning"), "{}", error.message);
    // Also when the maker began to plan, or lost rights, after it made the task.
    let acting = made_by_t(&host, target, FullAccess, false).await;
    set_plan(&host, "t", true).await;
    fire(&host, &acting.id, Trigger::Manual, NOW + 3)
        .await
        .unwrap_err();
    set_plan(&host, "t", false).await;
    set_mode(&host, "other", Auto).await;
    fire(&host, &acting.id, Trigger::Manual, NOW + 4)
        .await
        .unwrap_err();
    assert_eq!(sent(), 1);
    set_mode(&host, "t", Auto).await;
    fire(&host, &acting.id, Trigger::Manual, NOW + 5)
        .await
        .unwrap();
    assert_eq!(sent(), 2);
}

#[tokio::test]
async fn runs_of_one_maker_wait_for_a_place_among_its_children() {
    let host = fake().await;
    *host.status.lock().unwrap() = ThreadStatus::Running;
    host.slow.store(true, Ordering::SeqCst);
    let at = NOW + 5 * MINUTE;
    let mut made = Vec::new();
    for _ in 0..9 {
        let once = ScheduleSpec {
            recurrence: Recurrence::Once { at },
            ..with_config(PermissionMode::Supervised, false)
        };
        made.push(made_by_t(&host, once, PermissionMode::Supervised, false).await);
    }
    // All at the same instant: the ninth waits, and its only run is not lost.
    let runs = made.iter().map(|one| {
        let (host, id) = (host.clone(), one.id.clone());
        tokio::spawn(async move { fire(&host, &id, Trigger::Due, at).await })
    });
    for run in runs.collect::<Vec<_>>() {
        run.await.unwrap().unwrap();
    }
    assert_eq!(started(&host), 8);
    let all = host.store.schedules().await.unwrap();
    let mut waiting = all
        .iter()
        .filter(|one| one.last_status == RunStatus::Queued);
    let ninth = waiting.next().unwrap().id.clone();
    assert!(waiting.next().is_none());
    let error = fire(&host, &ninth, Trigger::Manual, at).await.unwrap_err();
    assert!(error.message.contains("8 threads"), "{}", error.message);

    // A person's own task does not wait for them.
    let person = save(&host, spec(every(5))).await.unwrap();
    fire(&host, &person.id, Trigger::Manual, at).await.unwrap();
    assert_eq!(started(&host), 9);

    set_thread_status(&host, "made0", ThreadStatus::Idle).await;
    fire(&host, &ninth, Trigger::Due, at + 1).await.unwrap();
    assert_eq!(started(&host), 10);
}

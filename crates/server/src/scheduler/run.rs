//! Saving schedules and starting their runs.

use super::next::{check, next_run};
use crate::util::lock;
use crate::{
    Shared,
    engine::{NewThread, Reply, lower},
    mcp::rules::{self, rank},
    util::{first_chars, new_id},
};
use jiff::tz::TimeZone;
use rustycrew_proto::{rpc::Delivery, *};
use rustycrew_store::{ScheduleMaker, Store};
use std::sync::Mutex;
use tokio::sync::Mutex as AsyncMutex;

const MAX_SCHEDULES: usize = 200;
const MAX_NAME_CHARS: usize = 120;
const MAX_ERROR_CHARS: usize = 400;
const MAX_ZONE_BYTES: usize = 64;

/// Held while a schedule is read, changed and saved, so edits, runs and repairs of the
/// same schedule never overwrite each other. Never held while a thread is started.
static WRITES: AsyncMutex<()> = AsyncMutex::const_new(());
/// Schedules being started right now.
static FIRING: Mutex<Vec<ScheduleId>> = Mutex::new(Vec::new());

/// What the scheduler needs from the rest of the server.
pub(crate) trait Host: Send + Sync {
    fn store(&self) -> &Store;
    async fn start_thread(&self, new: NewThread) -> Reply<Thread>;
    async fn send(&self, thread: &ThreadId, key: &str, message: MessageInput) -> Reply<()>;
    fn publish(&self, schedules: Vec<Schedule>);
}

impl Host for Shared {
    fn store(&self) -> &Store {
        &self.store
    }
    async fn start_thread(&self, new: NewThread) -> Reply<Thread> {
        self.engine.create(self, new).await
    }
    async fn send(&self, thread: &ThreadId, key: &str, message: MessageInput) -> Reply<()> {
        self.engine
            .relay(self, thread, key, message, Delivery::Queue)
            .await
    }
    fn publish(&self, schedules: Vec<Schedule>) {
        self.hub.shell(ShellChange::Schedules { schedules });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
    /// Its time came.
    Due,
    /// A person asked.
    Manual,
}

/// Marks a schedule as being started until dropped.
struct Claim(ScheduleId);

impl Claim {
    fn take(id: &ScheduleId) -> Option<Self> {
        let mut firing = lock(&FIRING);
        if firing.contains(id) {
            return None;
        }
        firing.push(id.clone());
        Some(Self(id.clone()))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut firing = lock(&FIRING);
        firing.retain(|id| *id != self.0);
    }
}

/// The zone a schedule reads its times in: its own, else the server's. A name the system
/// no longer knows falls back too, so the schedule keeps running.
fn zone_of(spec: &ScheduleSpec, server: &TimeZone) -> TimeZone {
    spec.time_zone
        .as_deref()
        .and_then(|name| TimeZone::get(name).ok())
        .unwrap_or_else(|| server.clone())
}

fn failure(error: rustycrew_store::StoreError) -> RpcError {
    crate::util::internal(error)
}

fn not_found() -> RpcError {
    RpcError::new(ErrorCode::NotFound, "This task no longer exists.")
}

async fn load<H: Host>(host: &H, id: &ScheduleId) -> Reply<Option<Schedule>> {
    let all = host.store().schedules().await.map_err(failure)?;
    Ok(all.into_iter().find(|schedule| schedule.id == *id))
}

/// Saves and tells every client. The caller holds [`WRITES`].
async fn put<H: Host>(host: &H, schedule: &Schedule) -> Reply<()> {
    host.store()
        .schedule_save(schedule)
        .await
        .map_err(failure)?;
    announce(host).await
}

async fn announce<H: Host>(host: &H) -> Reply<()> {
    let all = host.store().schedules().await.map_err(failure)?;
    host.publish(all);
    Ok(())
}

/// Saves what a person wrote.
pub(crate) async fn save<H: Host>(
    host: &H,
    id: Option<ScheduleId>,
    spec: ScheduleSpec,
    now: Millis,
    zone: &TimeZone,
) -> Reply<Schedule> {
    save_by(host, id, spec, None, now, zone).await
}

pub(crate) async fn save_by<H: Host>(
    host: &H,
    id: Option<ScheduleId>,
    mut spec: ScheduleSpec,
    maker: Option<ScheduleMaker>,
    now: Millis,
    zone: &TimeZone,
) -> Reply<Schedule> {
    normalize(&mut spec)?;
    check_target(host, &spec.target).await?;
    let _writing = WRITES.lock().await;
    let all = host.store().schedules().await.map_err(failure)?;
    let existing = match &id {
        Some(id) => Some(
            all.iter()
                .find(|schedule| schedule.id == *id)
                .cloned()
                .ok_or_else(not_found)?,
        ),
        None => None,
    };
    if existing.is_none() && all.len() >= MAX_SCHEDULES {
        return Err(RpcError::new(
            ErrorCode::Conflict,
            format!("There are already {MAX_SCHEDULES} tasks. Delete one first."),
        ));
    }
    let next_run_at = plan_next(&spec, existing.as_ref(), now, &zone_of(&spec, zone))?;
    let schedule = Schedule {
        id: id.unwrap_or_else(|| ScheduleId::new(new_id("sch"))),
        next_run_at,
        last_run_at: existing.as_ref().and_then(|old| old.last_run_at),
        last_thread_id: existing.as_ref().and_then(|old| old.last_thread_id.clone()),
        // A changed schedule starts clean: the old error was about the old target.
        last_error: existing
            .as_ref()
            .filter(|old| old.spec.target == spec.target)
            .and_then(|old| old.last_error.clone()),
        last_status: existing
            .as_ref()
            .map(|old| old.last_status)
            .unwrap_or_default(),
        spec,
    };
    // Switching a schedule on or off says nothing about what is in it. Any other save by a
    // person makes it theirs.
    if existing.is_some_and(|old| only_switched(&old.spec, &schedule.spec)) {
        put(host, &schedule).await?;
        return Ok(schedule);
    }
    host.store()
        .schedule_save_by(&schedule, maker.as_ref())
        .await
        .map_err(failure)?;
    announce(host).await?;
    Ok(schedule)
}

fn only_switched(old: &ScheduleSpec, new: &ScheduleSpec) -> bool {
    let same = ScheduleSpec {
        enabled: new.enabled,
        ..old.clone()
    };
    old.enabled != new.enabled && same == *new
}

fn normalize(spec: &mut ScheduleSpec) -> Reply<()> {
    let invalid = |message: &str| Err(RpcError::new(ErrorCode::Invalid, message));
    spec.name = spec.name.trim().to_owned();
    if spec.name.is_empty() {
        return invalid("Give the task a name.");
    }
    if spec.name.chars().count() > MAX_NAME_CHARS {
        return invalid(&format!(
            "The name can have {MAX_NAME_CHARS} characters at most."
        ));
    }
    if spec.prompt.trim().is_empty() {
        return invalid("Write the prompt to send.");
    }
    if spec.prompt.chars().count() > MAX_MESSAGE_CHARS {
        return invalid(&format!(
            "The prompt can have {MAX_MESSAGE_CHARS} characters at most."
        ));
    }
    spec.time_zone = spec
        .time_zone
        .take()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty());
    if let Some(name) = &spec.time_zone
        && (name.len() > MAX_ZONE_BYTES || TimeZone::get(name).is_err())
    {
        return invalid(&format!(
            "“{}” is not a time zone. Use a name like Europe/Paris.",
            first_chars(name, 40)
        ));
    }
    if let Recurrence::Daily { weekdays, .. } = &mut spec.recurrence {
        weekdays.sort_unstable();
        weekdays.dedup();
        // Every day listed is the same as none.
        if weekdays.len() == 7 {
            weekdays.clear();
        }
    }
    check(&spec.recurrence).or_else(|message| invalid(&message))
}

async fn check_target<H: Host>(host: &H, target: &ScheduleTarget) -> Reply<()> {
    let gone = |what: &str| {
        Err(RpcError::new(
            ErrorCode::NotFound,
            format!("This {what} no longer exists."),
        ))
    };
    match target {
        ScheduleTarget::NewThread { project_id, .. } => {
            match host.store().project(project_id).await.map_err(failure)? {
                Some(_) => Ok(()),
                None => gone("project"),
            }
        }
        ScheduleTarget::Thread { thread_id } => {
            match host.store().thread(thread_id).await.map_err(failure)? {
                Some(thread) if thread.archived_at.is_some() => Err(RpcError::new(
                    ErrorCode::Conflict,
                    "This thread is archived. Restore it first.",
                )),
                Some(_) => Ok(()),
                None => gone("thread"),
            }
        }
        ScheduleTarget::Unknown => unknown_target(),
    }
}

/// An edit that changes neither when nor whether it runs keeps its next run.
fn plan_next(
    spec: &ScheduleSpec,
    old: Option<&Schedule>,
    now: Millis,
    zone: &TimeZone,
) -> Reply<Option<Millis>> {
    if let Some(old) = old
        && old.spec.recurrence == spec.recurrence
        && old.spec.time_zone == spec.time_zone
        && old.spec.enabled == spec.enabled
    {
        return Ok(old.next_run_at);
    }
    if !spec.enabled {
        return Ok(None);
    }
    if let Recurrence::Once { at } = spec.recurrence
        && at <= now
    {
        return Err(RpcError::new(
            ErrorCode::Invalid,
            "That time is already in the past. Pick a later one.",
        ));
    }
    next_run(&spec.recurrence, now, zone)
        .map(Some)
        .ok_or_else(|| RpcError::new(ErrorCode::Invalid, "This task would never run."))
}

pub(crate) async fn delete<H: Host>(host: &H, id: &ScheduleId) -> Reply<()> {
    let _writing = WRITES.lock().await;
    if load(host, id).await?.is_none() {
        return Err(not_found());
    }
    host.store().schedule_delete(id).await.map_err(failure)?;
    announce(host).await
}

/// The schedules as stored, after giving an enabled schedule without a next run one.
pub(crate) async fn repair<H: Host>(
    host: &H,
    now: Millis,
    zone: &TimeZone,
) -> Reply<Vec<Schedule>> {
    let _writing = WRITES.lock().await;
    let mut all = host.store().schedules().await.map_err(failure)?;
    let mut changed = false;
    for schedule in all
        .iter_mut()
        .filter(|s| s.spec.enabled && s.next_run_at.is_none())
    {
        match (&schedule.spec.recurrence, schedule.last_run_at) {
            // Saved in the past and never run: the run is overdue, not lost.
            (Recurrence::Once { at }, None) => schedule.next_run_at = Some(*at),
            (Recurrence::Once { .. }, Some(_)) => schedule.spec.enabled = false,
            (rule, _) => {
                schedule.next_run_at = next_run(rule, now, &zone_of(&schedule.spec, zone));
            }
        }
        host.store()
            .schedule_save(schedule)
            .await
            .map_err(failure)?;
        changed = true;
    }
    if changed {
        host.publish(all.clone());
    }
    Ok(all)
}

/// Starts a run. `Ok` also when a due run found its previous run still working and waits.
pub(crate) async fn fire<H: Host>(
    host: &H,
    id: &ScheduleId,
    trigger: Trigger,
    now: Millis,
    zone: &TimeZone,
) -> Reply<()> {
    let Some(_claim) = Claim::take(id) else {
        return match trigger {
            Trigger::Due => Ok(()),
            Trigger::Manual => Err(still_working()),
        };
    };
    let maker = host.store().schedule_maker(id).await.map_err(failure)?;
    // Runs of what an agent made count as its children, from the count until they exist.
    let _alone = match maker {
        Some(_) => Some(rules::STARTING.lock().await),
        None => None,
    };
    let Some((schedule, due_at)) = begin(host, id, trigger, now, zone).await? else {
        return Ok(());
    };
    let outcome = start(host, &schedule, due_at).await;
    finish(host, id, &outcome).await?;
    match (trigger, outcome) {
        (Trigger::Manual, Err(error)) => Err(error),
        _ => Ok(()),
    }
}

fn still_working() -> RpcError {
    RpcError::new(
        ErrorCode::Conflict,
        "The previous run of this task is still working.",
    )
}

/// Decides whether to run and moves the schedule past this run, before anything starts.
async fn begin<H: Host>(
    host: &H,
    id: &ScheduleId,
    trigger: Trigger,
    now: Millis,
    zone: &TimeZone,
) -> Reply<Option<(Schedule, Millis)>> {
    let _writing = WRITES.lock().await;
    let mut schedule = load(host, id).await?.ok_or_else(not_found)?;
    let due_at = match trigger {
        Trigger::Due => match schedule
            .next_run_at
            .filter(|at| schedule.spec.enabled && *at <= now)
        {
            Some(at) => at,
            None => return Ok(None),
        },
        Trigger::Manual => now,
    };
    let obstacle = match previous_run_working(host, &schedule).await? {
        true => Some(still_working()),
        false => crowded(host, &schedule).await?,
    };
    if let Some(obstacle) = obstacle {
        return match trigger {
            Trigger::Due => {
                // Said once: the run is retried every few seconds.
                if schedule.last_status != RunStatus::Queued {
                    schedule.last_status = RunStatus::Queued;
                    put(host, &schedule).await?;
                }
                Ok(None)
            }
            Trigger::Manual => Err(obstacle),
        };
    }
    schedule.last_run_at = Some(now);
    schedule.last_status = RunStatus::Running;
    if trigger == Trigger::Due {
        schedule.next_run_at = next_run(
            &schedule.spec.recurrence,
            now,
            &zone_of(&schedule.spec, zone),
        );
        if matches!(schedule.spec.recurrence, Recurrence::Once { .. }) {
            schedule.spec.enabled = false;
        }
    }
    put(host, &schedule).await?;
    Ok(Some((schedule, due_at)))
}

fn unknown_target<T>() -> Reply<T> {
    Err(RpcError::new(
        ErrorCode::Invalid,
        "This version of RustyCrew does not know what this task starts.",
    ))
}

/// The thread the latest run works in, when there was one.
fn run_thread(schedule: &Schedule) -> Option<ThreadId> {
    match &schedule.spec.target {
        ScheduleTarget::NewThread { .. } => schedule.last_thread_id.clone(),
        ScheduleTarget::Thread { thread_id } => Some(thread_id.clone()),
        ScheduleTarget::Unknown => None,
    }
}

async fn previous_run_working<H: Host>(host: &H, schedule: &Schedule) -> Reply<bool> {
    let Some(thread) = run_thread(schedule) else {
        return Ok(false);
    };
    let found = host.store().thread(&thread).await.map_err(failure)?;
    Ok(found.is_some_and(|thread| thread.is_at_work()))
}

/// Why the run has to wait: the agent that made the schedule has as many threads at work as
/// it may have.
async fn crowded<H: Host>(host: &H, schedule: &Schedule) -> Reply<Option<RpcError>> {
    if !matches!(schedule.spec.target, ScheduleTarget::NewThread { .. }) {
        return Ok(None);
    }
    let maker = host.store().schedule_maker(&schedule.id).await;
    let Some(maker) = maker.map_err(failure)? else {
        return Ok(None);
    };
    let all = host.store().threads(false).await.map_err(failure)?;
    let live = rules::live_children(&all, &maker.thread_id);
    Ok((live >= rules::MAX_LIVE_CHILDREN).then(|| {
        RpcError::new(
            ErrorCode::Conflict,
            format!(
                "An agent made this task, and {live} threads that it started are still working. Wait for one of them to end."
            ),
        )
    }))
}

/// The agent that made a schedule, if one did, with the rights it had then or has now,
/// whichever are fewer.
async fn maker_now<H: Host>(host: &H, id: &ScheduleId) -> Reply<Option<ScheduleMaker>> {
    let maker = host.store().schedule_maker(id).await.map_err(failure)?;
    let Some(mut maker) = maker else {
        return Ok(None);
    };
    let thread = host.store().thread(&maker.thread_id).await;
    if let Some(thread) = thread.map_err(failure)? {
        maker.mode = lower(maker.mode, thread.config.mode);
        maker.plan |= thread.config.plan;
    }
    Ok(Some(maker))
}

/// The agent that made a schedule could message this thread then. It must not reach it
/// once the thread may do more than that agent may. Its own thread always stays its own.
async fn check_rights<H: Host>(host: &H, id: &ScheduleId, target: &ThreadId) -> Reply<()> {
    let maker = maker_now(host, id).await?;
    let Some(maker) = maker.filter(|maker| maker.thread_id != *target) else {
        return Ok(());
    };
    let Some(thread) = host.store().thread(target).await.map_err(failure)? else {
        return Ok(());
    };
    let refuse = |why: String| {
        let advice = "Read the prompt, then save the task to send it anyway.";
        Err(RpcError::new(
            ErrorCode::Conflict,
            format!("{why} {advice}"),
        ))
    };
    let mode = thread.config.mode;
    if rank(mode) > rank(maker.mode) {
        return refuse(format!(
            "An agent made this task, with rights up to the mode “{}”, and this thread now works in “{}”.",
            maker.mode.name().en,
            mode.name().en
        ));
    }
    if maker.plan && !thread.config.plan {
        return refuse(
            "An agent made this task while it was planning, and this thread does not plan.".into(),
        );
    }
    Ok(())
}

async fn start<H: Host>(host: &H, schedule: &Schedule, due_at: Millis) -> Reply<ThreadId> {
    let message = MessageInput {
        text: schedule.spec.prompt.clone(),
        ..MessageInput::default()
    };
    match &schedule.spec.target {
        ScheduleTarget::NewThread {
            project_id,
            config,
            workspace,
        } => {
            let mut config = config.clone();
            let maker = maker_now(host, &schedule.id).await?;
            if let Some(maker) = &maker {
                config.mode = lower(config.mode, maker.mode);
                config.plan |= maker.plan;
            }
            let new = NewThread {
                project_id: project_id.clone(),
                config,
                workspace: *workspace,
                base_branch: None,
                title: Some(schedule.spec.name.clone()),
                origin: Some(ThreadOrigin {
                    kind: OriginKind::Schedule,
                    thread_id: maker.map(|maker| maker.thread_id),
                }),
                message: Some(message),
            };
            Ok(host.start_thread(new).await?.id)
        }
        ScheduleTarget::Thread { thread_id } => {
            check_target(host, &schedule.spec.target).await?;
            check_rights(host, &schedule.id, thread_id).await?;
            // The same run sends the same key, so a retry never sends twice.
            let key = format!("schedule:{}:{due_at}", schedule.id);
            host.send(thread_id, &key, message).await?;
            Ok(thread_id.clone())
        }
        ScheduleTarget::Unknown => unknown_target(),
    }
}

/// Keeps what the run produced, unless the schedule was deleted meanwhile.
async fn finish<H: Host>(host: &H, id: &ScheduleId, outcome: &Reply<ThreadId>) -> Reply<()> {
    let _writing = WRITES.lock().await;
    let Some(mut schedule) = load(host, id).await? else {
        return Ok(());
    };
    match outcome {
        Ok(thread) => {
            schedule.last_thread_id = Some(thread.clone());
            schedule.last_error = None;
            // Started is not over: `settle` ends the run when its thread stops working.
            schedule.last_status = RunStatus::Running;
        }
        Err(error) => {
            schedule.last_error = Some(first_chars(&error.message, MAX_ERROR_CHARS).to_owned());
            schedule.last_status = RunStatus::Failed;
        }
    }
    put(host, &schedule).await
}

/// Ends the runs whose thread stopped working: they succeeded, or failed when the thread
/// did. A run being started is left alone. Says whether a run is still working or waiting.
pub(crate) async fn settle<H: Host>(host: &H) -> Reply<bool> {
    let _writing = WRITES.lock().await;
    let firing = lock(&FIRING).clone();
    let mut all = host.store().schedules().await.map_err(failure)?;
    let mut changed = false;
    let mut waiting = false;
    for schedule in &mut all {
        let status = schedule.last_status;
        if firing.contains(&schedule.id) {
            waiting = true;
            continue;
        }
        match status {
            RunStatus::Queued => waiting = true,
            RunStatus::Running => {
                let ended = ended_run(host, schedule).await?;
                waiting |= ended.is_none();
                if let Some((status, error)) = ended {
                    schedule.last_status = status;
                    schedule.last_error = error.or(schedule.last_error.take());
                    host.store()
                        .schedule_save(schedule)
                        .await
                        .map_err(failure)?;
                    changed = true;
                }
            }
            RunStatus::Never | RunStatus::Succeeded | RunStatus::Failed | RunStatus::Unknown => {}
        }
    }
    if changed {
        host.publish(all);
    }
    Ok(waiting)
}

/// How the latest run ended, `None` while its thread still works.
async fn ended_run<H: Host>(
    host: &H,
    schedule: &Schedule,
) -> Reply<Option<(RunStatus, Option<String>)>> {
    let Some(id) = run_thread(schedule) else {
        return Ok(Some((RunStatus::Succeeded, None)));
    };
    let Some(thread) = host.store().thread(&id).await.map_err(failure)? else {
        let gone = "The thread of this run no longer exists.".to_owned();
        return Ok(Some((RunStatus::Failed, Some(gone))));
    };
    Ok(match thread.status {
        _ if thread.is_at_work() => None,
        ThreadStatus::Failed => {
            let error = "The run ended with an error. Open its thread to see it.".to_owned();
            Some((RunStatus::Failed, Some(error)))
        }
        _ => Some((RunStatus::Succeeded, None)),
    })
}

pub(crate) async fn target_gone<H: Host>(
    host: &H,
    project: Option<&ProjectId>,
    thread: Option<&ThreadId>,
) -> Reply<()> {
    let _writing = WRITES.lock().await;
    let all = host.store().schedules().await.map_err(failure)?;
    let mut changed = false;
    for mut schedule in all {
        let reason = match &schedule.spec.target {
            ScheduleTarget::NewThread { project_id, .. } if Some(project_id) == project => {
                "The project of this task was removed."
            }
            ScheduleTarget::Thread { thread_id } if Some(thread_id) == thread => {
                "The thread of this task was deleted."
            }
            _ => continue,
        };
        schedule.spec.enabled = false;
        schedule.next_run_at = None;
        schedule.last_error = Some(reason.into());
        host.store()
            .schedule_save(&schedule)
            .await
            .map_err(failure)?;
        changed = true;
    }
    if changed {
        announce(host).await?;
    }
    Ok(())
}

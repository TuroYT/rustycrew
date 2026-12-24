//! Starts scheduled prompts.
//!
//! Everything a schedule needs to survive a restart is stored with it: `next_run_at` is
//! moved forward before a run starts, so a crash costs at most one run and never repeats
//! one. A run missed while the server was off is due on the next start and fires once.
//! A schedule never overlaps itself: while the thread of its previous run is still
//! working, the run stays due and starts when that thread is free.

mod next;
mod run;
#[cfg(test)]
mod tests;

pub use next::{MAX_EVERY_MINUTES, check as check_recurrence, next_run};

use crate::{Shared, engine::Reply};
use run::Trigger;
use rustycrew_proto::*;
use rustycrew_store::ScheduleMaker;
use std::time::Duration;
use tokio::sync::Notify;

/// Tells the loop that a schedule changed, so it does not sleep through an earlier run.
static WAKE: Notify = Notify::const_new();
/// The longest the loop sleeps: a changed clock or a schedule saved elsewhere is noticed.
const LONGEST_SLEEP: Duration = Duration::from_secs(60);
/// How often a run that has to wait for its previous thread looks again.
const RETRY: Duration = Duration::from_secs(5);

/// Called once by the HTTP server after `Engine::start`. Must not block: long work goes to a task.
pub fn start(app: &Shared) {
    tokio::spawn(run_loop(std::sync::Arc::downgrade(app)));
    crate::api::watch_pull_requests(app);
}

pub async fn save(app: &Shared, id: Option<ScheduleId>, spec: ScheduleSpec) -> Reply<Schedule> {
    let zone = jiff::tz::TimeZone::system();
    let saved = run::save(app, id, spec, crate::util::now(), &zone).await?;
    WAKE.notify_one();
    Ok(saved)
}

/// A new schedule asked for by the agent of `maker`. It never sends to a thread that has
/// more rights than that agent had.
pub async fn save_for_agent(
    app: &Shared,
    maker: ScheduleMaker,
    spec: ScheduleSpec,
) -> Reply<Schedule> {
    let zone = jiff::tz::TimeZone::system();
    let saved = run::save_by(app, None, spec, Some(maker), crate::util::now(), &zone).await?;
    WAKE.notify_one();
    Ok(saved)
}

pub async fn delete(app: &Shared, id: &ScheduleId) -> Reply<()> {
    run::delete(app, id).await?;
    WAKE.notify_one();
    Ok(())
}

/// Runs it now, besides its normal times. Fails when its previous run still works, or
/// when the run itself cannot start: the reason is also kept in `last_error`.
pub async fn run_now(app: &Shared, id: &ScheduleId) -> Reply<()> {
    let zone = jiff::tz::TimeZone::system();
    let started = run::fire(app, id, Trigger::Manual, crate::util::now(), &zone).await;
    // The loop then follows the run and tells when it ends.
    WAKE.notify_one();
    started
}

/// Switches off the schedules that can no longer run because their project or thread is gone.
pub async fn target_gone(app: &Shared, project: Option<&ProjectId>, thread: Option<&ThreadId>) {
    if let Err(error) = run::target_gone(app, project, thread).await {
        tracing::warn!("could not switch off the schedules of a removed target: {error}");
    }
}

async fn run_loop(app: std::sync::Weak<crate::App>) {
    loop {
        let Some(shared) = app.upgrade() else { return };
        let zone = jiff::tz::TimeZone::system();
        let sleep = tick(&shared, &zone).await;
        // Only the next wake-up is held, never the whole server.
        drop(shared);
        tokio::select! {
            () = tokio::time::sleep(sleep) => {}
            () = WAKE.notified() => {}
        }
    }
}

/// Starts what is due and says how long to sleep.
async fn tick(app: &Shared, zone: &jiff::tz::TimeZone) -> Duration {
    let now = crate::util::now();
    let schedules = match run::repair(app, now, zone).await {
        Ok(schedules) => schedules,
        Err(error) => {
            tracing::error!("could not read the schedules: {}", error.message);
            return LONGEST_SLEEP;
        }
    };
    let mut sleep = LONGEST_SLEEP;
    let mut due = false;
    // A run that has not ended is looked at again soon, to tell when it does.
    match run::settle(app).await {
        Ok(true) => sleep = RETRY,
        Ok(false) => {}
        Err(error) => tracing::warn!("could not settle the schedule runs: {}", error.message),
    }
    for schedule in &schedules {
        let Some(at) = schedule.next_run_at.filter(|_| schedule.spec.enabled) else {
            continue;
        };
        if at <= now {
            due = true;
            let (app, id, zone) = (app.clone(), schedule.id.clone(), zone.clone());
            tokio::spawn(async move {
                if let Err(error) = run::fire(&app, &id, Trigger::Due, now, &zone).await {
                    tracing::warn!(schedule = %id, "scheduled run failed: {}", error.message);
                }
            });
        } else {
            let wait = u64::try_from(at - now).unwrap_or(u64::MAX);
            sleep = sleep.min(Duration::from_millis(wait));
        }
    }
    if due { sleep.min(RETRY) } else { sleep }
}

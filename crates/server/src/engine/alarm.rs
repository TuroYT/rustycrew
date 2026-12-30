//! Ends snoozes on time, and takes up threads that wait to go on. The dates are in
//! the store, so a restart loses none.

use super::Reply;
use crate::{
    Shared,
    util::{internal, now},
};
use rustycrew_proto::*;
use std::{sync::Arc, time::Duration};
use tokio::time::timeout;

/// Timers stand still while a computer sleeps, dates do not.
const LONGEST_SLEEP: Duration = Duration::from_secs(20);
/// When to try again after an error.
const RETRY: Millis = 60_000;

/// Wakes what is due, then keeps doing so until the server is gone.
pub(super) async fn start(app: &Shared) {
    let mut next = ring(app).await;
    let alarm = app.engine.alarm.clone();
    let app = Arc::downgrade(app);
    tokio::spawn(async move {
        loop {
            let left = next.map_or(LONGEST_SLEEP, |next| {
                Duration::from_millis(u64::try_from(next - now()).unwrap_or(0))
            });
            let changed = timeout(left.min(LONGEST_SLEEP), alarm.notified()).await;
            let Some(app) = app.upgrade() else { return };
            if changed.is_ok() || next.is_some_and(|next| next <= now()) {
                next = ring(&app).await;
            }
        }
    });
}

/// Wakes every thread whose time has come. Returns when the next one is due.
async fn ring(app: &Shared) -> Option<Millis> {
    // An error was already logged.
    let next = wake_due(app, now()).await;
    next.unwrap_or_else(|_| Some(now() + RETRY))
}

pub(super) async fn wake_due(app: &Shared, now: Millis) -> Reply<Option<Millis>> {
    let mut next = None;
    let settings = app.store.settings().await.map_err(internal)?;
    for thread in app.store.threads(false).await.map_err(internal)? {
        let plan = thread.auto_resume.as_ref();
        let plan = plan.filter(|plan| settings.resumes(plan));
        let at = plan.and_then(|plan| plan.at);
        let Some(until) = thread.snoozed_until else {
            match at {
                Some(at) if at <= now => {
                    let resumed = app.engine.ask(app, &thread.id, move |actor| {
                        Box::pin(actor.resume_if_due(now))
                    });
                    match resumed.await {
                        Ok(Some(later)) => next = earliest(next, later),
                        Ok(None) => {}
                        Err(_) => next = earliest(next, now + RETRY),
                    }
                }
                Some(at) => next = earliest(next, at),
                None => {}
            }
            continue;
        };
        // A snoozed thread is taken up once it is back.
        if at.is_some() && until <= now {
            next = earliest(next, now + 1000);
        }
        if until <= now {
            // The actor looks again: the user may have chosen another time since.
            let woken = app.engine.ask(app, &thread.id, move |actor| {
                Box::pin(actor.wake_if_due(now))
            });
            if woken.await.is_err() {
                next = earliest(next, now + RETRY);
            }
        } else if until != SNOOZE_FOREVER {
            next = earliest(next, until);
        }
    }
    Ok(next)
}

fn earliest(next: Option<Millis>, date: Millis) -> Option<Millis> {
    Some(next.map_or(date, |next| next.min(date)))
}

//! Slow chores: settling old threads, removing uploads nobody sent and secrets that are old.

use super::{Reply, organize::is_forgotten};
use crate::{
    App, Shared,
    util::{internal, now},
};
use rustycrew_proto::*;
use std::{
    io::ErrorKind,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};
use tokio::time::MissedTickBehavior;

const EVERY: Duration = Duration::from_secs(10 * 60);
const DAY: Millis = 24 * 60 * 60 * 1000;
/// Time to send a message after attaching a file to it.
const UPLOAD_LIFE: Millis = DAY;

/// Runs until the server is gone.
pub(super) fn start(app: &Shared) {
    let app = Arc::downgrade(app);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        // After a suspended laptop wakes up, one round is enough.
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(app) = app.upgrade() else { return };
            sweep(&app, now()).await;
        }
    });
}

/// Failures are logged by whoever sees them. The next round tries again.
pub(super) async fn sweep(app: &Shared, now: Millis) {
    let _ = settle(app, now).await;
    let _ = prune_uploads(app, now).await;
    let now = UNIX_EPOCH + Duration::from_millis(now.try_into().unwrap_or_default());
    crate::secrets::prune(&app.config, now).await;
}

async fn settle(app: &Shared, now: Millis) -> Reply<()> {
    let settings = app.store.settings().await.map_err(internal)?;
    if settings.settle_after_days == 0 {
        return Ok(());
    }
    let limit = now - Millis::from(settings.settle_after_days) * DAY;
    let threads = app.store.threads(false).await.map_err(internal)?;
    let old = threads
        .into_iter()
        .filter(|thread| thread.settled_at.is_none() && is_forgotten(thread, limit));
    for thread in old {
        // The actor looks again: a message may have arrived since.
        let settled = app.engine.ask(app, &thread.id, move |actor| {
            Box::pin(actor.settle_if_untouched_since(limit))
        });
        let _ = settled.await;
    }
    Ok(())
}

async fn prune_uploads(app: &App, now: Millis) -> Reply<()> {
    let unused = app.store.attachments_prune(now - UPLOAD_LIFE).await;
    for id in unused.map_err(internal)? {
        match tokio::fs::remove_file(app.config.attachment(&id)).await {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                tracing::warn!(%id, "cannot delete an unused upload: {error}");
            }
            _ => {}
        }
    }
    Ok(())
}

//! Closing what a previous process left open.

use crate::db::begin;
use crate::items::{NewItem, StoredItem, save};
use crate::{Recovery, Result};
use rusqlite::Connection;
use rustycrew_proto::{Item, ItemBody, Millis, ThreadId, ToolStatus};

pub(crate) const RUNNING_THREADS: &str =
    "SELECT DISTINCT thread_id FROM turns WHERE status = 'running' ORDER BY thread_id";
pub(crate) const INTERRUPT_TURNS: &str = "UPDATE turns SET status = 'interrupted', \
    ended_at = COALESCE(ended_at, ?1) WHERE status = 'running'";
/// The end snapshot of a turn never comes after a restart.
pub(crate) const DROP_PENDING_CHECKPOINTS: &str =
    "UPDATE turns SET checkpoint = 'unavailable' WHERE checkpoint = 'pending'";
pub(crate) const LIVE_ITEMS: &str = "SELECT thread_id, id, turn_id, parent_id, ordinal, \
    created_at, body FROM items WHERE live = 1";
pub(crate) const PAUSE_QUEUES: &str = "UPDATE threads SET queue_paused = 1 \
    WHERE queue_paused = 0 AND id IN (SELECT thread_id FROM queue)";
pub(crate) const IDLE_THREADS: &str =
    "UPDATE threads SET status = 'idle' WHERE status NOT IN ('idle', 'failed')";

/// Closes every turn, tool, stream, request and busy thread, in one transaction.
/// Each step finds its rows through a partial index, so finished history is not read.
pub(crate) fn recover(conn: &mut Connection, now: Millis) -> Result<Recovery> {
    let tx = begin(conn)?;

    let interrupted: Vec<ThreadId> = tx
        .prepare_cached(RUNNING_THREADS)?
        .query_map([], |row| row.get::<_, String>(0).map(ThreadId::from))?
        .collect::<rusqlite::Result<_>>()?;
    tx.prepare_cached(INTERRUPT_TURNS)?.execute([now])?;
    tx.prepare_cached(DROP_PENDING_CHECKPOINTS)?.execute([])?;

    close_live_items(&tx, now)?;

    tx.prepare_cached("DELETE FROM requests")?.execute([])?;
    tx.prepare_cached(PAUSE_QUEUES)?.execute([])?;
    tx.prepare_cached(IDLE_THREADS)?.execute([])?;

    tx.commit()?;
    Ok(Recovery { interrupted })
}

fn close_live_items(conn: &Connection, now: Millis) -> Result<()> {
    let live: Vec<(String, StoredItem)> = conn
        .prepare_cached(LIVE_ITEMS)?
        .query_map([], |row| Ok((row.get(0)?, StoredItem::read_from(row, 1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (thread, stored) in live {
        let mut item = stored.decode()?;
        close(&mut item, now);
        save(conn, &thread, &NewItem::encode(&item)?)?;
    }
    Ok(())
}

fn close(item: &mut Item, now: Millis) {
    match &mut item.body {
        ItemBody::Assistant { streaming, .. } | ItemBody::Reasoning { streaming, .. } => {
            *streaming = false;
        }
        ItemBody::Tool(call) if call.status == ToolStatus::Running => {
            call.status = ToolStatus::Cancelled;
            call.ended_at.get_or_insert(now);
        }
        _ => {}
    }
}

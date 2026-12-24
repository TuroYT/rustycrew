//! Closing what a previous process left open.

use crate::db::begin;
use crate::items::{NewItem, StoredItem, save};
use crate::{Recovery, Result};
use rusqlite::{Connection, params};
use rustycrew_proto::{CompactState, Item, ItemBody, Millis, SetupState, ThreadId, ToolStatus};
use std::collections::BTreeSet;

pub(crate) const RUNNING_THREADS: &str =
    "SELECT DISTINCT thread_id FROM turns WHERE status = 'running' ORDER BY thread_id";
pub(crate) const INTERRUPT_TURNS: &str = "UPDATE turns SET status = 'interrupted', \
    ended_at = COALESCE(ended_at, ?1) WHERE status = 'running'";
/// The end snapshot of a turn never comes after a restart.
pub(crate) const DROP_PENDING_CHECKPOINTS: &str =
    "UPDATE turns SET checkpoint = 'unavailable' WHERE checkpoint = 'pending'";
pub(crate) const LIVE_ITEMS: &str = "SELECT thread_id, id, turn_id, parent_id, ordinal, \
    created_at, ended_at, body FROM items WHERE live = 1";
pub(crate) const PAUSE_QUEUES: &str = "UPDATE threads SET queue_paused = 1 \
    WHERE queue_paused = 0 AND id IN (SELECT thread_id FROM queue)";
pub(crate) const IDLE_THREADS: &str =
    "UPDATE threads SET status = 'idle' WHERE status NOT IN ('idle', 'failed')";

/// The threads of the turns above. See `Extra` in [`crate::threads`].
pub(crate) const THREAD_STOPPED: &str = "UPDATE threads SET data = json_set(data, \
    '$.extra.last_turn_ended_at', ?2, '$.extra.last_turn_outcome', 'interrupted') WHERE id = ?1";

/// Forgets what a thread tells about processes that are gone. A usage limit stays.
pub(crate) const THREAD_AT_REST: &str = "UPDATE threads SET data = json_remove(data, \
    '$.extra.subagent_count', CASE json_extract(data, '$.extra.reason.type') \
        WHEN 'usage_limited' THEN '$.extra.subagent_count' ELSE '$.extra.reason' END) \
    WHERE id = ?1";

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

    let mut stopped = tx.prepare_cached(THREAD_STOPPED)?;
    for thread in &interrupted {
        stopped.execute(params![thread.as_str(), now])?;
    }
    drop(stopped);
    let mut at_rest = tx.prepare_cached(THREAD_AT_REST)?;
    let interrupted_ids = interrupted.iter().map(|thread| thread.as_str().to_owned());
    // A subagent or a background command always has a live row.
    let left_work: BTreeSet<String> = close_live_items(&tx, now)?
        .into_iter()
        .chain(interrupted_ids)
        .collect();
    for thread in left_work {
        at_rest.execute([thread])?;
    }
    drop(at_rest);

    tx.prepare_cached("DELETE FROM requests")?.execute([])?;
    tx.prepare_cached(PAUSE_QUEUES)?.execute([])?;
    tx.prepare_cached(IDLE_THREADS)?.execute([])?;

    tx.commit()?;
    Ok(Recovery { interrupted })
}

/// Returns the thread of each row.
fn close_live_items(conn: &Connection, now: Millis) -> Result<Vec<String>> {
    let live: Vec<(String, StoredItem)> = conn
        .prepare_cached(LIVE_ITEMS)?
        .query_map([], |row| Ok((row.get(0)?, StoredItem::read_from(row, 1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut threads = Vec::with_capacity(live.len());
    for (thread, stored) in live {
        let mut item = stored.decode()?;
        close(&mut item, now);
        save(conn, &thread, &NewItem::encode(&item)?)?;
        threads.push(thread);
    }
    Ok(threads)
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
        ItemBody::Compacted { state, .. } => *state = CompactState::Stopped,
        ItemBody::Setup { steps, .. } => {
            for step in steps {
                match step.state {
                    SetupState::Running => {
                        step.state = SetupState::Failed;
                        step.ended_at = Some(now);
                    }
                    SetupState::Pending => step.state = SetupState::Skipped,
                    _ => {}
                }
            }
        }
        _ => {}
    }
    item.ended_at = Some(now);
}

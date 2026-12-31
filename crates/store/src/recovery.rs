//! Closing what a previous process left open.

use crate::codec::{is_unreadable, pass_over, readable};
use crate::db::begin;
use crate::items::{NewItem, StoredItem, save};
use crate::{Recovery, Result, crew, queue, threads};
use rusqlite::{Connection, OptionalExtension, params};
use rustycrew_proto::{Item, Millis, QueuedMessage, ThreadId};
use std::collections::{BTreeMap, BTreeSet};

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

/// What the user sent into those turns and no agent read. `CROSS JOIN` makes SQLite start
/// from the few running turns, not from every item.
pub(crate) const UNREAD_MESSAGES: &str = "SELECT i.thread_id, i.id, i.turn_id, i.parent_id, \
    i.ordinal, i.created_at, i.ended_at, i.body \
    FROM turns t CROSS JOIN items i ON i.thread_id = t.thread_id AND i.turn_id = t.id \
    WHERE t.status = 'running' AND i.kind = 'user' \
    AND CASE WHEN json_valid(i.body) THEN json_extract(i.body, '$.state') END = 'pending' ORDER BY i.thread_id, i.ordinal";

/// The threads of the turns above. See `Extra` in [`crate::threads`].
pub(crate) const THREAD_STOPPED: &str = "UPDATE threads SET data = json_set(data, \
    '$.extra.last_turn_ended_at', ?2, '$.extra.last_turn_outcome', 'interrupted') WHERE id = ?1 AND json_valid(data)";

const LAST_TURN: &str = "SELECT id FROM turns WHERE thread_id = ?1 ORDER BY ordinal DESC LIMIT 1";

const BACKGROUND_THREADS: &str = "SELECT id FROM threads WHERE CASE WHEN json_valid(data) \
        THEN json_extract(data, '$.extra.reason.type') END = 'background'";

/// Forgets what a thread tells about processes that are gone. A usage limit stays.
pub(crate) const THREAD_AT_REST: &str = "UPDATE threads SET data = json_remove(data, \
    '$.extra.subagent_count', CASE json_extract(data, '$.extra.reason.type') \
        WHEN 'usage_limited' THEN '$.extra.subagent_count' ELSE '$.extra.reason' END) \
    WHERE id = ?1 AND json_valid(data)";

/// The last thing seen of a turn, from its own rows and the newest one of the thread, which
/// may have come after the turn ended.
pub(crate) const LAST_SIGN: &str = "SELECT MAX(at) FROM ( \
    SELECT MAX(created_at, COALESCE(ended_at, created_at)) AS at FROM items \
        WHERE thread_id = ?1 AND turn_id = ?2 \
    UNION ALL SELECT * FROM (SELECT MAX(created_at, COALESCE(ended_at, created_at)) FROM items \
        WHERE thread_id = ?1 ORDER BY ordinal DESC LIMIT 1))";

/// Closes every turn, tool, stream, request and busy thread, in one transaction.
/// Each step finds its rows through a partial index, so finished history is not read. A row that
/// cannot be read is passed over and kept as it is: it must not keep the server from starting.
pub(crate) fn recover(conn: &mut Connection, now: Millis) -> Result<Recovery> {
    let tx = begin(conn)?;

    let interrupted: Vec<ThreadId> = tx
        .prepare_cached(RUNNING_THREADS)?
        .query_map([], |row| row.get::<_, String>(0).map(ThreadId::from))?
        .collect::<rusqlite::Result<_>>()?;
    // A subagent or a background command has a live row. A thread may still be waiting for
    // the agent's turn about the last one, without any.
    let waiting: Vec<String> = tx
        .prepare_cached(BACKGROUND_THREADS)?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    // Before anything says that nobody is at work.
    let ids = interrupted.iter().map(|thread| thread.as_str().to_owned());
    for thread in ids.chain(waiting.iter().cloned()).collect::<BTreeSet<_>>() {
        match mark_cut_off(&tx, &ThreadId::from(thread.as_str()), now) {
            Err(error) if is_unreadable(&error) => pass_over("threads", &thread, &error),
            marked => marked?,
        }
    }
    take_back(&tx)?;
    tx.prepare_cached(INTERRUPT_TURNS)?.execute([now])?;
    tx.prepare_cached(DROP_PENDING_CHECKPOINTS)?.execute([])?;

    let mut stopped = tx.prepare_cached(THREAD_STOPPED)?;
    for thread in &interrupted {
        if !is_readable(&tx, thread.as_str())? {
            continue;
        }
        stopped.execute(params![thread.as_str(), now])?;
    }
    drop(stopped);
    let mut at_rest = tx.prepare_cached(THREAD_AT_REST)?;
    let interrupted_ids = interrupted.iter().map(|thread| thread.as_str().to_owned());
    let left_work: BTreeSet<String> = close_live_items(&tx, now)?
        .into_iter()
        .chain(waiting)
        .chain(interrupted_ids)
        .collect();
    for thread in left_work {
        if is_readable(&tx, &thread)? {
            at_rest.execute([thread])?;
        }
    }
    drop(at_rest);
    crew::stop_all(&tx, now)?;

    tx.prepare_cached("DELETE FROM requests")?.execute([])?;
    tx.prepare_cached(PAUSE_QUEUES)?.execute([])?;
    tx.prepare_cached(IDLE_THREADS)?.execute([])?;

    tx.commit()?;
    Ok(Recovery { interrupted })
}

/// Whether the data of a thread may be changed: what cannot be read stays as it is.
fn is_readable(conn: &Connection, id: &str) -> Result<bool> {
    let thread = threads::get(conn, &id.into()).and_then(|row| {
        let thread = row.map(threads::ThreadRow::decode).transpose()?;
        Ok(thread.is_some())
    });
    match thread {
        Err(error) if is_unreadable(&error) => Ok(false),
        known => known,
    }
}

/// Remembers that a thread was at work, unless the user had stopped it or put it away, or it
/// waits for an answer. The server takes it up again. See [`Thread::cut_off`].
fn mark_cut_off(conn: &Connection, id: &ThreadId, now: Millis) -> Result<()> {
    let Some(mut thread) = threads::get(conn, id)?
        .map(threads::ThreadRow::decode)
        .transpose()?
    else {
        return Ok(());
    };
    let away = thread.archived_at.is_some() || thread.settled_at.is_some();
    if away || thread.stop_asked || !thread.is_working() {
        return Ok(());
    }
    let turn: Option<String> = conn
        .prepare_cached(LAST_TURN)?
        .query_row([id.as_str()], |row| row.get(0))
        .optional()?;
    let Some(turn) = turn else {
        return Ok(());
    };
    // The last sign of it: when the process was lost is not known. The thread itself only knows
    // when the turn began, which may be long ago.
    let sign: Option<Millis> = conn
        .prepare_cached(LAST_SIGN)?
        .query_row([id.as_str(), &turn], |row| row.get(0))?;
    let sign = sign.map_or(Millis::MIN, |sign| sign.min(now));
    let (at, unpause) = (thread.last_activity_at.max(sign), !thread.queue_paused);
    thread.cut_off(turn.into(), at, unpause);
    threads::save(conn, &threads::ThreadRow::encode(&thread)?)
}

/// Puts messages the agent never read back in front of the queue. Their rows stay, and say
/// that they were cancelled.
fn take_back(conn: &Connection) -> Result<()> {
    let mut unread: BTreeMap<String, Vec<QueuedMessage>> = BTreeMap::new();
    for (thread, stored) in rows(conn, UNREAD_MESSAGES)? {
        let Some(mut item) = decoded(stored) else {
            continue;
        };
        let Some(message) = item.take_back() else {
            continue;
        };
        save(conn, &thread, &NewItem::encode(&item)?)?;
        unread.entry(thread).or_default().push(message);
    }
    for (thread, messages) in unread {
        queue::put_first(conn, &thread.into(), messages)?;
    }
    Ok(())
}

fn decoded(stored: StoredItem) -> Option<Item> {
    let id = stored.id.clone();
    let item = stored.decode();
    item.inspect_err(|error| pass_over("items", &id, error))
        .ok()
}

/// The items a query finds, each with its thread.
fn rows(conn: &Connection, query: &str) -> Result<Vec<(String, StoredItem)>> {
    let mut query = conn.prepare_cached(query)?;
    let found = query.query_map([], |row| Ok((row.get(0)?, StoredItem::read_from(row, 1)?)))?;
    readable("items", found)
}

/// Returns the thread of each row.
fn close_live_items(conn: &Connection, now: Millis) -> Result<Vec<String>> {
    let live = rows(conn, LIVE_ITEMS)?;
    let mut threads = Vec::with_capacity(live.len());
    for (thread, stored) in live {
        if let Some(mut item) = decoded(stored) {
            item.close(now);
            save(conn, &thread, &NewItem::encode(&item)?)?;
        }
        threads.push(thread);
    }
    Ok(threads)
}

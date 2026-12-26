//! Cutting a thread's history short and copying it into another thread.

use crate::codec::new_id;
use crate::db::begin;
use crate::{Result, crew};
use rusqlite::{Connection, params};
use rustycrew_proto::{ItemId, Millis, ThreadId, TurnId};
use std::collections::HashMap;

/// Turns of a thread from an ordinal on.
const TURNS_FROM: &str = "SELECT id FROM turns WHERE thread_id = ?1 AND ordinal >= ?2";

/// Items that belong to a cut: those of the removed turns, and notes that sit outside any
/// turn but after the first removed item.
fn cut_items(select: &str) -> String {
    format!(
        "SELECT {select} FROM items WHERE thread_id = ?1 AND \
         (turn_id IN ({TURNS_FROM}) OR (turn_id IS NULL AND ordinal > ?3))"
    )
}

/// Deletes the turn with this ordinal and every later one, with their items and the
/// requests waiting on them. Their attachments count as uploaded `now`, so that the user has
/// time to send them again before they are pruned.
pub(crate) fn truncate(
    conn: &mut Connection,
    thread: &ThreadId,
    turn_ordinal: u32,
    now: Millis,
) -> Result<(Vec<TurnId>, Vec<ItemId>)> {
    let tx = begin(conn)?;
    let from = i64::from(turn_ordinal);
    let thread = thread.as_str();

    let turns: Vec<TurnId> = tx
        .prepare_cached(&format!("{TURNS_FROM} ORDER BY ordinal"))?
        .query_map(params![thread, from], |row| {
            row.get::<_, String>(0).map(TurnId::from)
        })?
        .collect::<rusqlite::Result<_>>()?;
    if turns.is_empty() {
        return Ok((turns, Vec::new()));
    }

    // Where the removed part of the timeline starts. Without removed items, nothing
    // outside a turn is touched.
    let boundary: i64 = tx
        .prepare_cached(&format!(
            "SELECT COALESCE(MIN(ordinal), {}) FROM items WHERE thread_id = ?1 \
             AND turn_id IN ({TURNS_FROM})",
            i64::MAX
        ))?
        .query_row(params![thread, from], |row| row.get(0))?;

    let items: Vec<ItemId> = tx
        .prepare_cached(&format!("{} ORDER BY ordinal", cut_items("id")))?
        .query_map(params![thread, from, boundary], |row| {
            row.get::<_, String>(0).map(ItemId::from)
        })?
        .collect::<rusqlite::Result<_>>()?;

    tx.prepare_cached(&format!(
        "DELETE FROM requests WHERE thread_id = ?1 AND turn_id IN ({TURNS_FROM})"
    ))?
    .execute(params![thread, from])?;
    tx.prepare_cached(&format!(
        "UPDATE attachments SET created_at = ?4 WHERE id IN \
            (SELECT attachment_id FROM item_attachments WHERE item_seq IN ({}))",
        cut_items("seq")
    ))?
    .execute(params![thread, from, boundary, now])?;
    tx.prepare_cached(&format!(
        "DELETE FROM items WHERE seq IN ({})",
        cut_items("seq")
    ))?
    .execute(params![thread, from, boundary])?;
    tx.prepare_cached("DELETE FROM turns WHERE thread_id = ?1 AND ordinal >= ?2")?
        .execute(params![thread, from])?;
    tx.commit()?;
    Ok((turns, items))
}

/// Copies the turns up to `turn_ordinal` and their items from one thread to another.
/// Rows are copied as they are, under fresh ids; links between them are kept.
pub(crate) fn copy(
    conn: &mut Connection,
    from: &ThreadId,
    to: &ThreadId,
    turn_ordinal: u32,
) -> Result<()> {
    let tx = begin(conn)?;
    let (from, to, upto) = (from.as_str(), to.as_str(), i64::from(turn_ordinal));

    let turn_ids = copy_turns(&tx, from, to, upto)?;
    if turn_ids.is_empty() {
        return Ok(());
    }

    // The items of the copied turns, and the notes outside any turn up to the last of them.
    let items: Vec<(i64, String, Option<String>)> = {
        let mut stmt = tx.prepare_cached(
            "SELECT seq, id, turn_id FROM items WHERE thread_id = ?1 AND ordinal <= \
             COALESCE((SELECT MAX(ordinal) FROM items WHERE thread_id = ?1 AND turn_id IN \
                (SELECT id FROM turns WHERE thread_id = ?1 AND ordinal <= ?2)), -1) \
             ORDER BY ordinal",
        )?;
        stmt.query_map(params![from, upto], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let kept: Vec<_> = items
        .into_iter()
        .filter(|(_, _, turn)| turn.as_ref().is_none_or(|t| turn_ids.contains_key(t)))
        .collect();
    let item_ids: HashMap<&str, String> = kept
        .iter()
        .map(|(_, id, _)| (id.as_str(), new_id()))
        .collect();

    let mut insert = tx.prepare_cached(
        "INSERT INTO items (id, thread_id, turn_id, parent_id, ordinal, created_at, ended_at, \
                            kind, live, search_text, body) \
         SELECT ?3, ?2, ?4, ?5, ordinal, created_at, ended_at, kind, live, search_text, body \
         FROM items WHERE seq = ?1",
    )?;
    let mut link = tx.prepare_cached(
        "INSERT INTO item_attachments (item_seq, attachment_id) \
         SELECT ?2, attachment_id FROM item_attachments WHERE item_seq = ?1",
    )?;
    let mut parent_of = tx.prepare_cached("SELECT parent_id FROM items WHERE seq = ?1")?;
    for (seq, id, turn) in &kept {
        let parent: Option<String> = parent_of.query_row([seq], |row| row.get(0))?;
        let parent = parent.and_then(|p| item_ids.get(p.as_str()).cloned());
        let turn = turn.as_ref().and_then(|t| turn_ids.get(t)).cloned();
        insert.execute(params![seq, to, item_ids[id.as_str()], turn, parent])?;
        link.execute(params![seq, tx.last_insert_rowid()])?;
    }
    drop((insert, link, parent_of));
    crew::copy(&tx, from, to, &item_ids)?;
    tx.commit()?;
    Ok(())
}

/// Returns old turn id to new turn id.
fn copy_turns(
    conn: &Connection,
    from: &str,
    to: &str,
    upto: i64,
) -> Result<HashMap<String, String>> {
    let old: Vec<String> = conn
        .prepare_cached(
            "SELECT id FROM turns WHERE thread_id = ?1 AND ordinal <= ?2 ORDER BY ordinal",
        )?
        .query_map(params![from, upto], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut insert = conn.prepare_cached(
        "INSERT INTO turns (id, thread_id, ordinal, status, error, started_at, ended_at, \
                            checkpoint, files, additions, deletions, data) \
         SELECT ?3, ?2, ordinal, status, error, started_at, ended_at, checkpoint, files, \
                additions, deletions, data \
         FROM turns WHERE thread_id = ?1 AND id = ?4",
    )?;
    let mut ids = HashMap::with_capacity(old.len());
    for id in old {
        let fresh = new_id();
        insert.execute(params![from, to, fresh, id])?;
        ids.insert(id, fresh);
    }
    Ok(ids)
}

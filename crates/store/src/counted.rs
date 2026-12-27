//! Usage read from the files that agents keep, request by request, and how far each file was
//! read. What RustyCrew recorded itself is marked, so that nothing counts twice.

use crate::Result;
use crate::codec::db_int;
use crate::db::begin;
use rusqlite::{Connection, params};
use rustycrew_proto::{AgentId, Millis, ThreadId, TokenUsage};
use std::collections::HashMap;

/// A request is written to its file a little before or after the turn is recorded.
macro_rules! slack {
    () => {
        "2000"
    };
}

/// What one request used, as a file of an agent tells it.
#[derive(Clone, Debug, PartialEq)]
pub struct CountedRequest {
    /// The same request has the same key wherever it is written.
    pub key: String,
    pub at: Millis,
    pub model: String,
    /// The conversation of the agent it was made in.
    pub session: String,
    pub usage: TokenUsage,
    /// It ended an answer to the person.
    pub turn: bool,
}

/// How far a file was read, good while its size and date stay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountedFile {
    pub path: String,
    pub size: i64,
    pub modified: Millis,
    /// JSON of the caller.
    pub cursor: String,
}

pub(crate) fn files(conn: &Connection) -> Result<HashMap<String, CountedFile>> {
    let mut stmt = conn.prepare_cached("SELECT path, size, modified, cursor FROM counted_files")?;
    let files = stmt.query_map([], |row| {
        Ok(CountedFile {
            path: row.get(0)?,
            size: row.get(1)?,
            modified: row.get(2)?,
            cursor: row.get(3)?,
        })
    })?;
    files
        .map(|file| Ok(file.map(|file| (file.path.clone(), file))?))
        .collect()
}

/// Saves requests and the place reached in their file together: a stop in between neither
/// loses nor repeats any. A request met again keeps its largest counts.
///
/// It is RustyCrew's own when a turn recorded here covers it.
pub(crate) fn save(
    conn: &mut Connection,
    agent: &AgentId,
    requests: &[CountedRequest],
    file: &CountedFile,
) -> Result<()> {
    let tx = begin(conn)?;
    {
        let mut insert = tx.prepare_cached(concat!(
            "INSERT INTO counted
                 (key, at, agent, model, session, input, output, cache_read, cache_write,
                  cost_usd, turns, ours)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                 EXISTS (SELECT 1 FROM recorded WHERE session = ?5
                             AND ?2 BETWEEN since - ",
            slack!(),
            " AND until + ",
            slack!(),
            "))
             ON CONFLICT (key) DO UPDATE SET
                 at = min(at, excluded.at),
                 input = max(input, excluded.input),
                 output = max(output, excluded.output),
                 cache_read = max(cache_read, excluded.cache_read),
                 cache_write = max(cache_write, excluded.cache_write),
                 cost_usd = coalesce(max(cost_usd, excluded.cost_usd), cost_usd, excluded.cost_usd),
                 turns = max(turns, excluded.turns),
                 ours = max(ours, excluded.ours)"
        ))?;
        for request in requests {
            insert.execute(params![
                request.key,
                request.at,
                agent.as_str(),
                request.model,
                request.session,
                db_int(request.usage.input),
                db_int(request.usage.output),
                db_int(request.usage.cache_read),
                db_int(request.usage.cache_write),
                request.usage.cost_usd,
                request.turn,
            ])?;
        }
        tx.prepare_cached(
            "INSERT INTO counted_files (path, size, modified, cursor) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (path) DO UPDATE SET
                size = excluded.size, modified = excluded.modified, cursor = excluded.cursor",
        )?
        .execute(params![file.path, file.size, file.modified, file.cursor])?;
    }
    tx.commit()?;
    Ok(())
}

/// A turn of `thread` from `since` to `until` was recorded with what it used: the requests
/// of its conversation in that time are counted there.
pub(crate) fn recorded(
    conn: &mut Connection,
    thread: &ThreadId,
    since: Millis,
    until: Millis,
) -> Result<()> {
    let tx = begin(conn)?;
    tx.prepare_cached(
        "INSERT INTO recorded (session, since, until)
         SELECT native_id, ?2, ?3 FROM sessions WHERE thread_id = ?1",
    )?
    .execute(params![thread.as_str(), since, until])?;
    tx.prepare_cached(concat!(
        "UPDATE counted SET ours = 1
         WHERE session = (SELECT native_id FROM sessions WHERE thread_id = ?1)
             AND at BETWEEN ?2 - ",
        slack!(),
        " AND ?3 + ",
        slack!()
    ))?
    .execute(params![thread.as_str(), since, until])?;
    tx.commit()?;
    Ok(())
}

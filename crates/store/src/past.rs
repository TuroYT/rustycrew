//! Sessions that agents keep on disk: what is known of each file, and which became threads.

use crate::db::begin;
use crate::{NativeSession, Result};
use rusqlite::{Connection, OptionalExtension, Row, params};
use rustycrew_proto::{AgentId, Millis, ThreadId};
use std::collections::HashSet;

/// What was read from a session file, good for as long as its size and date stay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownFile {
    pub path: String,
    pub size: i64,
    pub modified: Millis,
    /// JSON of the caller.
    pub data: String,
}

/// A session of an agent that became a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub thread_id: ThreadId,
    pub agent: AgentId,
    pub native_id: String,
    /// Turns of the thread up to this ordinal came from the file.
    pub last_turn: u32,
    /// Date of the last message taken from the file.
    pub seen_at: Millis,
}

pub(crate) fn files(conn: &Connection) -> Result<Vec<KnownFile>> {
    let mut stmt = conn.prepare_cached("SELECT path, size, modified, data FROM session_files")?;
    Ok(stmt
        .query_map([], |row| {
            Ok(KnownFile {
                path: row.get(0)?,
                size: row.get(1)?,
                modified: row.get(2)?,
                data: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn files_save(
    conn: &mut Connection,
    changed: &[KnownFile],
    gone: &[String],
) -> Result<()> {
    let tx = begin(conn)?;
    {
        let mut save = tx.prepare_cached(
            "INSERT INTO session_files (path, size, modified, data) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (path) DO UPDATE SET
                size = excluded.size, modified = excluded.modified, data = excluded.data",
        )?;
        for file in changed {
            save.execute(params![file.path, file.size, file.modified, file.data])?;
        }
        let mut delete = tx.prepare_cached("DELETE FROM session_files WHERE path = ?1")?;
        for path in gone {
            delete.execute([path])?;
        }
    }
    tx.commit()?;
    Ok(())
}

const IMPORTS: &str = "SELECT thread_id, agent, native_id, last_turn, seen_at FROM imports";

fn read(row: &Row<'_>) -> rusqlite::Result<Import> {
    Ok(Import {
        thread_id: row.get::<_, String>(0)?.into(),
        agent: row.get::<_, String>(1)?.into(),
        native_id: row.get(2)?,
        last_turn: row.get(3)?,
        seen_at: row.get(4)?,
    })
}

pub(crate) fn imports(conn: &Connection) -> Result<Vec<Import>> {
    let mut stmt = conn.prepare_cached(IMPORTS)?;
    Ok(stmt.query_map([], read)?.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn import(conn: &Connection, thread: &ThreadId) -> Result<Option<Import>> {
    let sql = format!("{IMPORTS} WHERE thread_id = ?1");
    Ok(conn
        .prepare_cached(&sql)?
        .query_row([thread.as_str()], read)
        .optional()?)
}

pub(crate) fn import_save(conn: &Connection, import: &Import) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO imports (thread_id, agent, native_id, last_turn, seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (thread_id) DO UPDATE SET
            agent = excluded.agent, native_id = excluded.native_id,
            last_turn = excluded.last_turn, seen_at = excluded.seen_at",
    )?
    .execute(params![
        import.thread_id.as_str(),
        import.agent.as_str(),
        import.native_id,
        import.last_turn,
        import.seen_at
    ])?;
    Ok(())
}

/// Every native conversation that began in a thread, also when the thread left it or is gone.
pub(crate) fn own_sessions(conn: &Connection) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare_cached("SELECT native_id FROM own_sessions")?;
    let ids = stmt.query_map([], |row| row.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn sessions(conn: &Connection) -> Result<Vec<(ThreadId, NativeSession)>> {
    let mut stmt = conn.prepare_cached("SELECT thread_id, agent, native_id FROM sessions")?;
    Ok(stmt
        .query_map([], |row| {
            let session = NativeSession {
                agent: row.get::<_, String>(1)?.into(),
                native_id: row.get(2)?,
            };
            Ok((row.get::<_, String>(0)?.into(), session))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

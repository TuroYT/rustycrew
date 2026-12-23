use crate::codec::{from_json, tag, to_json, untag};
use crate::{NativeSession, Result};
use rusqlite::{Connection, OptionalExtension, Row, params};
use rustycrew_proto::{
    ContextUsage, PullRequest, RunConfig, Thread, ThreadId, ThreadOrigin, Workspace,
};
use serde::{Deserialize, Serialize};

const COLUMNS: &str = "id, project_id, title, status, pinned, settled_at, archived_at, unread, \
                       created_at, last_activity_at, queue_paused, data";

/// Newest activity first, one index scan per list.
pub(crate) const LIST: &str = "SELECT id, project_id, title, status, pinned, settled_at, \
    archived_at, unread, created_at, last_activity_at, queue_paused, data FROM threads \
    WHERE archived = ?1 ORDER BY last_activity_at DESC, id";

#[derive(Serialize)]
struct DataOut<'a> {
    config: &'a RunConfig,
    workspace: &'a Workspace,
    origin: &'a Option<ThreadOrigin>,
    pull_request: &'a Option<PullRequest>,
    context: &'a Option<ContextUsage>,
}

#[derive(Deserialize)]
struct DataIn {
    config: RunConfig,
    workspace: Workspace,
    origin: Option<ThreadOrigin>,
    pull_request: Option<PullRequest>,
    context: Option<ContextUsage>,
}

/// A thread as stored, JSON not yet decoded.
pub(crate) struct ThreadRow {
    id: String,
    project_id: String,
    title: String,
    branch: Option<String>,
    status: String,
    pinned: bool,
    settled_at: Option<i64>,
    archived_at: Option<i64>,
    unread: bool,
    created_at: i64,
    last_activity_at: i64,
    queue_paused: bool,
    data: String,
}

impl ThreadRow {
    pub fn encode(thread: &Thread) -> Result<Self> {
        let data = to_json(&DataOut {
            config: &thread.config,
            workspace: &thread.workspace,
            origin: &thread.origin,
            pull_request: &thread.pull_request,
            context: &thread.context,
        })?;
        Ok(Self {
            id: thread.id.to_string(),
            project_id: thread.project_id.to_string(),
            title: thread.title.clone(),
            branch: thread.workspace.branch.clone(),
            status: tag(&thread.status)?,
            pinned: thread.pinned,
            settled_at: thread.settled_at,
            archived_at: thread.archived_at,
            unread: thread.unread,
            created_at: thread.created_at,
            last_activity_at: thread.last_activity_at,
            queue_paused: thread.queue_paused,
            data,
        })
    }

    pub fn decode(self) -> Result<Thread> {
        let data: DataIn = from_json(&self.data)?;
        Ok(Thread {
            id: self.id.into(),
            project_id: self.project_id.into(),
            title: self.title,
            config: data.config,
            workspace: data.workspace,
            status: untag(&self.status)?,
            origin: data.origin,
            pinned: self.pinned,
            settled_at: self.settled_at,
            archived_at: self.archived_at,
            unread: self.unread,
            created_at: self.created_at,
            last_activity_at: self.last_activity_at,
            queue_paused: self.queue_paused,
            pull_request: data.pull_request,
            context: data.context,
        })
    }

    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            project_id: row.get(1)?,
            title: row.get(2)?,
            branch: None,
            status: row.get(3)?,
            pinned: row.get(4)?,
            settled_at: row.get(5)?,
            archived_at: row.get(6)?,
            unread: row.get(7)?,
            created_at: row.get(8)?,
            last_activity_at: row.get(9)?,
            queue_paused: row.get(10)?,
            data: row.get(11)?,
        })
    }
}

pub(crate) fn list(conn: &Connection, archived: bool) -> Result<Vec<ThreadRow>> {
    let mut stmt = conn.prepare_cached(LIST)?;
    Ok(stmt
        .query_map([archived], ThreadRow::read)?
        .collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn get(conn: &Connection, id: &ThreadId) -> Result<Option<ThreadRow>> {
    let sql = format!("SELECT {COLUMNS} FROM threads WHERE id = ?1");
    Ok(conn
        .prepare_cached(&sql)?
        .query_row([id.as_str()], ThreadRow::read)
        .optional()?)
}

/// An upsert, never a replace: replacing would delete the row and, with it, the
/// turns, items, queue and session that hang off it.
pub(crate) fn save(conn: &Connection, row: &ThreadRow) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO threads (id, project_id, title, branch, status, pinned, settled_at,
                              archived_at, unread, created_at, last_activity_at, queue_paused, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT (id) DO UPDATE SET
            project_id = excluded.project_id, title = excluded.title, branch = excluded.branch,
            status = excluded.status, pinned = excluded.pinned, settled_at = excluded.settled_at,
            archived_at = excluded.archived_at, unread = excluded.unread,
            created_at = excluded.created_at, last_activity_at = excluded.last_activity_at,
            queue_paused = excluded.queue_paused, data = excluded.data",
    )?
    .execute(params![
        row.id,
        row.project_id,
        row.title,
        row.branch,
        row.status,
        row.pinned,
        row.settled_at,
        row.archived_at,
        row.unread,
        row.created_at,
        row.last_activity_at,
        row.queue_paused,
        row.data
    ])?;
    Ok(())
}

pub(crate) fn delete(conn: &Connection, id: &ThreadId) -> Result<()> {
    conn.prepare_cached("DELETE FROM threads WHERE id = ?1")?
        .execute([id.as_str()])?;
    Ok(())
}

pub(crate) fn session(conn: &Connection, id: &ThreadId) -> Result<Option<NativeSession>> {
    Ok(conn
        .prepare_cached("SELECT agent, native_id FROM sessions WHERE thread_id = ?1")?
        .query_row([id.as_str()], |row| {
            Ok(NativeSession {
                agent: row.get::<_, String>(0)?.into(),
                native_id: row.get(1)?,
            })
        })
        .optional()?)
}

pub(crate) fn session_set(
    conn: &Connection,
    id: &ThreadId,
    session: Option<&NativeSession>,
) -> Result<()> {
    match session {
        Some(session) => conn
            .prepare_cached(
                "INSERT INTO sessions (thread_id, agent, native_id) VALUES (?1, ?2, ?3)
                 ON CONFLICT (thread_id) DO UPDATE SET
                    agent = excluded.agent, native_id = excluded.native_id",
            )?
            .execute(params![
                id.as_str(),
                session.agent.as_str(),
                session.native_id
            ])?,
        None => conn
            .prepare_cached("DELETE FROM sessions WHERE thread_id = ?1")?
            .execute([id.as_str()])?,
    };
    Ok(())
}

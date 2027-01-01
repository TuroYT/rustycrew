use crate::codec::{from_json, readable, tag, to_json, untag};
use crate::{NativeSession, Result};
use rusqlite::{Connection, OptionalExtension, Row, params};
use rustycrew_proto::{
    AutoResume, ContextUsage, Millis, PullRequest, RunConfig, StatusReason, Thread, ThreadId,
    ThreadOrigin, TurnOutcome, Workspace,
};
use serde::{Deserialize, Serialize};

const COLUMNS: &str = "id, project_id, title, status, pinned, settled_at, archived_at, \
                       created_at, last_activity_at, queue_paused, data";

/// Newest activity first, one index scan per list.
pub(crate) const LIST: &str = "SELECT id, project_id, title, status, pinned, settled_at, \
    archived_at, created_at, last_activity_at, queue_paused, data FROM threads \
    WHERE archived = ?1 ORDER BY last_activity_at DESC, id";

#[derive(Serialize)]
struct DataOut<'a> {
    config: &'a RunConfig,
    workspace: &'a Workspace,
    origin: &'a Option<ThreadOrigin>,
    pull_request: &'a Option<PullRequest>,
    context: &'a Option<ContextUsage>,
    extra: Extra,
}

#[derive(Deserialize)]
struct DataIn {
    config: RunConfig,
    workspace: Workspace,
    origin: Option<ThreadOrigin>,
    pull_request: Option<PullRequest>,
    context: Option<ContextUsage>,
    #[serde(default)]
    extra: Extra,
}

/// What the interface sorts and labels threads with. Named in the scripts of
/// [`crate::schema`] and [`crate::recovery`].
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Extra {
    /// Except for a usage limit, it is about live processes, like `subagent_count`:
    /// recovery removes both.
    reason: Option<StatusReason>,
    subagent_count: u32,
    pin_order_key: Option<String>,
    active_order_key: Option<String>,
    active_order_at: Option<Millis>,
    unsettled_at: Option<Millis>,
    never_settle: bool,
    snoozed_until: Option<Millis>,
    snoozed_at: Option<Millis>,
    woke_at: Option<Millis>,
    last_visited_at: Option<Millis>,
    last_user_message_at: Option<Millis>,
    turn_started_at: Option<Millis>,
    last_turn_ended_at: Option<Millis>,
    last_turn_outcome: Option<TurnOutcome>,
    waiting_since: Option<Millis>,
    auto_resume: Option<AutoResume>,
    restart_resumed: bool,
    stop_asked: bool,
    watch_pull_request: Option<bool>,
}

impl Extra {
    fn of(thread: &Thread) -> Self {
        Self {
            reason: thread.reason.clone(),
            subagent_count: thread.subagent_count,
            pin_order_key: thread.pin_order_key.clone(),
            active_order_key: thread.active_order_key.clone(),
            active_order_at: thread.active_order_at,
            unsettled_at: thread.unsettled_at,
            never_settle: !thread.auto_settle,
            snoozed_until: thread.snoozed_until,
            snoozed_at: thread.snoozed_at,
            woke_at: thread.woke_at,
            last_visited_at: thread.last_visited_at,
            last_user_message_at: thread.last_user_message_at,
            turn_started_at: thread.turn_started_at,
            last_turn_ended_at: thread.last_turn_ended_at,
            last_turn_outcome: thread.last_turn_outcome,
            waiting_since: thread.waiting_since,
            auto_resume: thread.auto_resume.clone(),
            restart_resumed: thread.restart_resumed,
            stop_asked: thread.stop_asked,
            watch_pull_request: thread.watch_pull_request,
        }
    }
}

/// A thread as stored, JSON not yet decoded.
pub(crate) struct ThreadRow {
    pub(crate) id: String,
    project_id: String,
    title: String,
    branch: Option<String>,
    status: String,
    pinned: bool,
    settled_at: Option<i64>,
    archived_at: Option<i64>,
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
            extra: Extra::of(thread),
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
            created_at: thread.created_at,
            last_activity_at: thread.last_activity_at,
            queue_paused: thread.queue_paused,
            data,
        })
    }

    pub fn decode(self) -> Result<Thread> {
        let data: DataIn = from_json(&self.data)?;
        let extra = data.extra;
        Ok(Thread {
            status: untag(&self.status)?,
            reason: extra.reason,
            subagent_count: extra.subagent_count,
            origin: data.origin,
            pinned: self.pinned,
            pin_order_key: extra.pin_order_key,
            active_order_key: extra.active_order_key,
            active_order_at: extra.active_order_at,
            settled_at: self.settled_at,
            unsettled_at: extra.unsettled_at,
            auto_settle: !extra.never_settle,
            snoozed_until: extra.snoozed_until,
            snoozed_at: extra.snoozed_at,
            woke_at: extra.woke_at,
            archived_at: self.archived_at,
            last_activity_at: self.last_activity_at,
            last_visited_at: extra.last_visited_at,
            last_user_message_at: extra.last_user_message_at,
            turn_started_at: extra.turn_started_at,
            last_turn_ended_at: extra.last_turn_ended_at,
            last_turn_outcome: extra.last_turn_outcome,
            waiting_since: extra.waiting_since,
            auto_resume: extra.auto_resume,
            restart_resumed: extra.restart_resumed,
            stop_asked: extra.stop_asked,
            watch_pull_request: extra.watch_pull_request,
            queue_paused: self.queue_paused,
            pull_request: data.pull_request,
            context: data.context,
            ..Thread::new(
                self.id.into(),
                self.project_id.into(),
                self.title,
                data.config,
                data.workspace,
                self.created_at,
            )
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
            created_at: row.get(7)?,
            last_activity_at: row.get(8)?,
            queue_paused: row.get(9)?,
            data: row.get(10)?,
        })
    }
}

pub(crate) fn list(conn: &Connection, archived: bool) -> Result<Vec<ThreadRow>> {
    let mut stmt = conn.prepare_cached(LIST)?;
    readable("threads", stmt.query_map([archived], ThreadRow::read)?)
}

/// The threads of [`list`], archived or not, or an error when one of them cannot be read.
pub(crate) fn all(conn: &Connection) -> Result<Vec<ThreadRow>> {
    let sql = format!("SELECT {COLUMNS} FROM threads ORDER BY last_activity_at DESC, id");
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map([], ThreadRow::read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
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
                              archived_at, created_at, last_activity_at, queue_paused, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT (id) DO UPDATE SET
            project_id = excluded.project_id, title = excluded.title, branch = excluded.branch,
            status = excluded.status, pinned = excluded.pinned, settled_at = excluded.settled_at,
            archived_at = excluded.archived_at,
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
        Some(session) => {
            // One that was imported did not begin here.
            conn.prepare_cached(
                "INSERT OR IGNORE INTO own_sessions (native_id) SELECT ?1
                 WHERE NOT EXISTS (SELECT 1 FROM imports WHERE native_id = ?1)",
            )?
            .execute([&session.native_id])?;
            conn.prepare_cached(
                "INSERT INTO sessions (thread_id, agent, native_id) VALUES (?1, ?2, ?3)
                 ON CONFLICT (thread_id) DO UPDATE SET
                    agent = excluded.agent, native_id = excluded.native_id",
            )?
            .execute(params![
                id.as_str(),
                session.agent.as_str(),
                session.native_id
            ])?
        }
        None => conn
            .prepare_cached("DELETE FROM sessions WHERE thread_id = ?1")?
            .execute([id.as_str()])?,
    };
    Ok(())
}

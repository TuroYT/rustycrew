//! Server settings and schedules.

use crate::Result;
use crate::codec::{from_json, readable, to_json};
use rusqlite::{Connection, OptionalExtension, params};
use rustycrew_proto::{
    AgentId, Driver, ModelInfo, PermissionMode, Schedule, ScheduleId, Settings, ThreadId,
};
use serde::{Deserialize, Serialize};

/// The thread whose agent made a schedule, with the rights it had at that time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleMaker {
    pub thread_id: ThreadId,
    pub mode: PermissionMode,
    /// It was planning. Absent from what older versions stored.
    #[serde(default)]
    pub plan: bool,
}

/// What an agent offered the last time it answered, for the time until it does again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownAgent {
    pub id: AgentId,
    pub driver: Driver,
    pub command: String,
    pub args: Vec<String>,
    pub models: Vec<ModelInfo>,
    pub default_model: Option<String>,
}

pub(crate) const SETTINGS_KEY: &str = "settings";
pub(crate) const AGENTS_KEY: &str = "known_agents";

/// What is stored under a key, nothing before the first save.
pub(crate) fn get(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached("SELECT value FROM kv WHERE key = ?1")?
        .query_row([key], |row| row.get(0))
        .optional()?)
}

pub(crate) fn reset_key(reset: &str) -> String {
    format!("reset_request {reset}")
}

/// What an agent was already told about a pull request.
pub(crate) fn watch_key(url: &str) -> String {
    format!("pull_request_watch {url}")
}

pub(crate) fn remove(conn: &Connection, key: &str) -> Result<()> {
    conn.prepare_cached("DELETE FROM kv WHERE key = ?1")?
        .execute([key])?;
    Ok(())
}

pub(crate) fn decode(stored: Option<String>) -> Result<Settings> {
    match stored {
        Some(json) => from_json(&json),
        None => Ok(Settings::default()),
    }
}

pub(crate) fn save<T: Serialize + ?Sized>(conn: &Connection, key: &str, value: &T) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO kv (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )?
    .execute(params![key, to_json(value)?])?;
    Ok(())
}

/// Schedules in the order they were first saved.
pub(crate) fn schedules(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached("SELECT data FROM schedules ORDER BY seq")?;
    readable("schedules", stmt.query_map([], |row| row.get(0))?)
}

pub(crate) fn schedule_save(conn: &Connection, schedule: &Schedule) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO schedules (id, data) VALUES (?1, ?2)
         ON CONFLICT (id) DO UPDATE SET data = excluded.data",
    )?
    .execute(params![schedule.id.as_str(), to_json(schedule)?])?;
    Ok(())
}

/// The agent that made a schedule, nothing for one that a person saved.
pub(crate) fn schedule_maker(conn: &Connection, id: &ScheduleId) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached("SELECT maker FROM schedules WHERE id = ?1")?
        .query_row([id.as_str()], |row| row.get(0))
        .optional()?
        .flatten())
}

pub(crate) fn schedule_set_maker(
    conn: &Connection,
    id: &ScheduleId,
    maker: Option<&ScheduleMaker>,
) -> Result<()> {
    let maker = maker.map(to_json).transpose()?;
    conn.prepare_cached("UPDATE schedules SET maker = ?2 WHERE id = ?1")?
        .execute(params![id.as_str(), maker])?;
    Ok(())
}

pub(crate) fn schedule_delete(conn: &Connection, id: &ScheduleId) -> Result<()> {
    conn.prepare_cached("DELETE FROM schedules WHERE id = ?1")?
        .execute([id.as_str()])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_maker_stored_by_an_older_version_was_not_planning() {
        let maker: ScheduleMaker = from_json(r#"{"thread_id":"t","mode":"auto"}"#).unwrap();
        assert_eq!((maker.mode, maker.plan), (PermissionMode::Auto, false));
    }
}

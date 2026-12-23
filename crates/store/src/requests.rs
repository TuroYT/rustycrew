use crate::Result;
use crate::codec::{from_json, to_json};
use rusqlite::{Connection, params};
use rustycrew_proto::{Request, RequestId, ThreadId};

/// A request as stored, JSON not yet decoded.
pub(crate) struct RequestRow {
    id: String,
    thread_id: String,
    turn_id: String,
    item_id: Option<String>,
    created_at: i64,
    body: String,
}

impl RequestRow {
    pub fn encode(request: &Request) -> Result<Self> {
        Ok(Self {
            id: request.id.to_string(),
            thread_id: request.thread_id.to_string(),
            turn_id: request.turn_id.to_string(),
            item_id: request.item_id.as_ref().map(ToString::to_string),
            created_at: request.created_at,
            body: to_json(&request.body)?,
        })
    }

    pub fn decode(self) -> Result<Request> {
        Ok(Request {
            id: self.id.into(),
            thread_id: self.thread_id.into(),
            turn_id: self.turn_id.into(),
            item_id: self.item_id.map(Into::into),
            created_at: self.created_at,
            body: from_json(&self.body)?,
        })
    }
}

pub(crate) fn list(conn: &Connection, thread: &ThreadId) -> Result<Vec<RequestRow>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, thread_id, turn_id, item_id, created_at, body FROM requests \
         WHERE thread_id = ?1 ORDER BY seq",
    )?;
    Ok(stmt
        .query_map([thread.as_str()], |row| {
            Ok(RequestRow {
                id: row.get(0)?,
                thread_id: row.get(1)?,
                turn_id: row.get(2)?,
                item_id: row.get(3)?,
                created_at: row.get(4)?,
                body: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn save(conn: &Connection, row: &RequestRow) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO requests (id, thread_id, turn_id, item_id, created_at, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET
            thread_id = excluded.thread_id, turn_id = excluded.turn_id,
            item_id = excluded.item_id, created_at = excluded.created_at, body = excluded.body",
    )?
    .execute(params![
        row.id,
        row.thread_id,
        row.turn_id,
        row.item_id,
        row.created_at,
        row.body
    ])?;
    Ok(())
}

pub(crate) fn delete(conn: &Connection, id: &RequestId) -> Result<()> {
    conn.prepare_cached("DELETE FROM requests WHERE id = ?1")?
        .execute([id.as_str()])?;
    Ok(())
}

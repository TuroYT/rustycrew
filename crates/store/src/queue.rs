use crate::Result;
use crate::codec::{from_json, pass_over, readable, to_json};
use crate::db::begin;
use rusqlite::{Connection, Row, params};
use rustycrew_proto::{QueuedMessage, ThreadId};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct DataOut<'a> {
    text: &'a str,
    attachments: &'a [rustycrew_proto::Attachment],
    comments: &'a [rustycrew_proto::ReviewComment],
    fresh: bool,
}

#[derive(Deserialize)]
struct DataIn {
    text: String,
    attachments: Vec<rustycrew_proto::Attachment>,
    comments: Vec<rustycrew_proto::ReviewComment>,
    #[serde(default)]
    fresh: bool,
}

/// A queued message as stored, JSON not yet decoded.
pub(crate) struct QueuedRow {
    pub(crate) id: String,
    created_at: i64,
    data: String,
    attachments: Vec<String>,
}

impl QueuedRow {
    pub fn encode(message: &QueuedMessage) -> Result<Self> {
        Ok(Self {
            id: message.id.to_string(),
            created_at: message.created_at,
            data: to_json(&DataOut {
                text: &message.text,
                attachments: &message.attachments,
                comments: &message.comments,
                fresh: message.fresh,
            })?,
            attachments: message
                .attachments
                .iter()
                .map(|a| a.id.to_string())
                .collect(),
        })
    }

    pub fn decode(self) -> Result<QueuedMessage> {
        let data: DataIn = from_json(&self.data)?;
        Ok(QueuedMessage {
            id: self.id.into(),
            text: data.text,
            attachments: data.attachments,
            comments: data.comments,
            fresh: data.fresh,
            created_at: self.created_at,
        })
    }
}

pub(crate) fn list(conn: &Connection, thread: &ThreadId) -> Result<Vec<QueuedRow>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, created_at, data FROM queue WHERE thread_id = ?1 ORDER BY position",
    )?;
    readable(
        "queue",
        stmt.query_map([thread.as_str()], |row| read(row, 0))?,
    )
}

/// Reads `id, created_at, data` starting at column `first`.
fn read(row: &Row<'_>, first: usize) -> rusqlite::Result<QueuedRow> {
    Ok(QueuedRow {
        id: row.get(first)?,
        created_at: row.get(first + 1)?,
        data: row.get(first + 2)?,
        attachments: Vec::new(),
    })
}

/// Replaces the whole queue of a thread, except for what cannot be read.
pub(crate) fn set(conn: &mut Connection, thread: &ThreadId, queue: &[QueuedRow]) -> Result<()> {
    let tx = begin(conn)?;
    replace(&tx, thread, queue)?;
    tx.commit()?;
    Ok(())
}

/// Puts messages before those that wait.
pub(crate) fn put_first(
    conn: &Connection,
    thread: &ThreadId,
    messages: Vec<QueuedMessage>,
) -> Result<()> {
    let mut queue = messages;
    for waiting in list(conn, thread)? {
        let id = waiting.id.clone();
        match waiting.decode() {
            Ok(message) => queue.push(message),
            Err(error) => pass_over("queue", &id, &error),
        }
    }
    let rows = queue.iter().map(QueuedRow::encode);
    replace(conn, thread, &rows.collect::<Result<Vec<_>>>()?)
}

/// Removes the messages that can be read. The others are not known to whoever sets the queue:
/// they make room for it, and are returned.
fn clear(conn: &Connection, thread: &ThreadId) -> Result<Vec<i64>> {
    let rows: Vec<(i64, bool)> = conn
        .prepare_cached("SELECT seq, id, created_at, data FROM queue WHERE thread_id = ?1")?
        .query_map([thread.as_str()], |row| {
            let known = read(row, 1).is_ok_and(|row| row.decode().is_ok());
            Ok((row.get(0)?, known))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut kept = Vec::new();
    for (seq, known) in rows {
        if known {
            conn.prepare_cached("DELETE FROM queue WHERE seq = ?1")?
                .execute([seq])?;
        } else {
            conn.prepare_cached("UPDATE queue SET position = -1 - seq WHERE seq = ?1")?
                .execute([seq])?;
            kept.push(seq);
        }
    }
    Ok(kept)
}

pub(crate) fn replace(conn: &Connection, thread: &ThreadId, queue: &[QueuedRow]) -> Result<()> {
    let kept = clear(conn, thread)?;
    {
        let mut insert = conn.prepare_cached(
            "INSERT INTO queue (id, thread_id, position, created_at, data) \
             VALUES (?1, ?2, ?3, ?4, ?5) RETURNING seq",
        )?;
        let mut link = conn.prepare_cached(
            "INSERT OR IGNORE INTO queue_attachments (queue_seq, attachment_id) VALUES (?1, ?2)",
        )?;
        for (position, row) in queue.iter().enumerate() {
            let seq: i64 = insert.query_row(
                params![
                    row.id,
                    thread.as_str(),
                    position as i64,
                    row.created_at,
                    row.data
                ],
                |r| r.get(0),
            )?;
            for attachment in &row.attachments {
                link.execute(params![seq, attachment])?;
            }
        }
    }
    for (place, seq) in (queue.len()..).zip(kept) {
        conn.prepare_cached("UPDATE queue SET position = ?2 WHERE seq = ?1")?
            .execute(params![seq, place as i64])?;
    }
    Ok(())
}

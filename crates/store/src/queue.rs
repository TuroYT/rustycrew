use crate::Result;
use crate::codec::{from_json, to_json};
use crate::db::begin;
use rusqlite::{Connection, params};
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
    id: String,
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
    Ok(stmt
        .query_map([thread.as_str()], |row| {
            Ok(QueuedRow {
                id: row.get(0)?,
                created_at: row.get(1)?,
                data: row.get(2)?,
                attachments: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// Replaces the whole queue of a thread.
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
        queue.push(waiting.decode()?);
    }
    let rows = queue.iter().map(QueuedRow::encode);
    replace(conn, thread, &rows.collect::<Result<Vec<_>>>()?)
}

fn replace(conn: &Connection, thread: &ThreadId, queue: &[QueuedRow]) -> Result<()> {
    conn.prepare_cached("DELETE FROM queue WHERE thread_id = ?1")?
        .execute([thread.as_str()])?;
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
    Ok(())
}

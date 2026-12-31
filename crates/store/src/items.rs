use crate::codec::{from_json, readable, to_json};
use crate::db::begin;
use crate::{Result, crew};
use rusqlite::{Connection, OptionalExtension, Row, params};
use rustycrew_proto::{Item, ItemBody, ItemId, ThreadId};

/// The newest page: a descending index scan that stops after `limit + 1` rows.
pub(crate) const BEFORE: &str = "SELECT id, turn_id, parent_id, ordinal, created_at, ended_at, body \
    FROM items WHERE thread_id = ?1 AND ordinal < ?2 ORDER BY ordinal DESC LIMIT ?3";

pub(crate) const MESSAGES: &str = "SELECT id, turn_id, parent_id, ordinal, created_at, ended_at, body \
    FROM items WHERE thread_id = ?1 AND kind IN ('user', 'assistant') ORDER BY ordinal";

pub(crate) const LAST_ORDINAL: &str =
    "SELECT COALESCE(MAX(ordinal), 0) FROM items WHERE thread_id = ?1";

/// Saving a row whose placement is unchanged, which is what a streaming save does,
/// only names the four columns that change. The unique indexes on `(thread_id,
/// ordinal)` and `(thread_id, id)` and the `items_turn` and `items_messages` partial
/// indexes are left alone; only `items_live` is touched, and it holds just the open rows.
pub(crate) const REWRITE: &str = "UPDATE items SET live = ?1, search_text = ?2, body = ?3, \
        ended_at = ?4 \
    WHERE thread_id = ?5 AND id = ?6 AND ordinal = ?7 AND created_at = ?8 AND kind = ?9 \
      AND turn_id IS ?10 AND parent_id IS ?11 RETURNING seq";

const UPSERT: &str = "INSERT INTO items \
        (id, thread_id, turn_id, parent_id, ordinal, created_at, kind, live, search_text, body, \
         ended_at) \
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
    ON CONFLICT (thread_id, id) DO UPDATE SET \
        turn_id = excluded.turn_id, parent_id = excluded.parent_id, ordinal = excluded.ordinal, \
        created_at = excluded.created_at, kind = excluded.kind, live = excluded.live, \
        search_text = excluded.search_text, body = excluded.body, ended_at = excluded.ended_at \
    RETURNING seq";

/// An item ready to be written. Everything costly is computed before it reaches the
/// database thread.
pub(crate) struct NewItem {
    id: String,
    turn_id: Option<String>,
    parent_id: Option<String>,
    ordinal: i64,
    created_at: i64,
    ended_at: Option<i64>,
    kind: &'static str,
    live: bool,
    search_text: Option<String>,
    body: String,
    attachments: Vec<String>,
    /// It is the row of a subagent, or with `true` of a workflow.
    agent: Option<bool>,
}

impl NewItem {
    pub fn encode(item: &Item) -> Result<Self> {
        Ok(Self {
            id: item.id.to_string(),
            turn_id: item.turn_id.as_ref().map(ToString::to_string),
            parent_id: item.parent_id.as_ref().map(ToString::to_string),
            ordinal: item.ordinal,
            created_at: item.created_at,
            ended_at: item.ended_at,
            kind: kind(&item.body),
            live: item.body.is_open(),
            search_text: search_text(&item.body),
            body: to_json(&item.body)?,
            attachments: attachments(&item.body),
            agent: match &item.body {
                ItemBody::Tool(call) => call.agent.as_ref().map(|agent| agent.run),
                _ => None,
            },
        })
    }
}

fn kind(body: &ItemBody) -> &'static str {
    match body {
        ItemBody::User { .. } => "user",
        ItemBody::Assistant { .. } => "assistant",
        ItemBody::Reasoning { .. } => "reasoning",
        ItemBody::Tool(_) => "tool",
        ItemBody::Todo { .. } => "todo",
        ItemBody::Plan { .. } => "plan",
        ItemBody::Notice { .. } => "notice",
        ItemBody::Answered { .. } => "answered",
        ItemBody::Compacted { .. } => "compacted",
        ItemBody::Setup { .. } => "setup",
        // Never stored: it cannot be serialized.
        ItemBody::Unknown => "unknown",
    }
}

/// What the search index holds. Streaming text is left out until it is complete, so
/// that saving it again and again costs no index work.
fn search_text(body: &ItemBody) -> Option<String> {
    let text = match body {
        ItemBody::User { text, .. } => text,
        ItemBody::Assistant {
            text,
            streaming: false,
        } => text,
        _ => return None,
    };
    (!text.trim().is_empty()).then(|| text.clone())
}

fn attachments(body: &ItemBody) -> Vec<String> {
    match body {
        ItemBody::User { attachments, .. } => {
            attachments.iter().map(|a| a.id.to_string()).collect()
        }
        _ => Vec::new(),
    }
}

/// An item as stored, JSON not yet decoded.
pub(crate) struct StoredItem {
    pub(crate) id: String,
    turn_id: Option<String>,
    parent_id: Option<String>,
    ordinal: i64,
    created_at: i64,
    ended_at: Option<i64>,
    body: String,
}

impl StoredItem {
    pub fn decode(self) -> Result<Item> {
        Ok(Item {
            id: self.id.into(),
            turn_id: self.turn_id.map(Into::into),
            parent_id: self.parent_id.map(Into::into),
            ordinal: self.ordinal,
            created_at: self.created_at,
            ended_at: self.ended_at,
            body: from_json(&self.body)?,
        })
    }

    pub fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Self::read_from(row, 0)
    }

    /// Reads `id, turn_id, parent_id, ordinal, created_at, ended_at, body` starting at column `first`.
    pub fn read_from(row: &Row<'_>, first: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(first)?,
            turn_id: row.get(first + 1)?,
            parent_id: row.get(first + 2)?,
            ordinal: row.get(first + 3)?,
            created_at: row.get(first + 4)?,
            ended_at: row.get(first + 5)?,
            body: row.get(first + 6)?,
        })
    }
}

pub(crate) fn save_all(conn: &mut Connection, thread: &ThreadId, items: &[NewItem]) -> Result<()> {
    let tx = begin(conn)?;
    for item in items {
        save(&tx, thread.as_str(), item)?;
    }
    tx.commit()?;
    Ok(())
}

/// Insert or replace one item and return its row number.
pub(crate) fn save(conn: &Connection, thread: &str, item: &NewItem) -> Result<i64> {
    let rewritten = conn
        .prepare_cached(REWRITE)?
        .query_row(
            params![
                item.live,
                item.search_text,
                item.body,
                item.ended_at,
                thread,
                item.id,
                item.ordinal,
                item.created_at,
                item.kind,
                item.turn_id,
                item.parent_id
            ],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    let seq = match rewritten {
        Some(seq) => seq,
        None => conn.prepare_cached(UPSERT)?.query_row(
            params![
                item.id,
                thread,
                item.turn_id,
                item.parent_id,
                item.ordinal,
                item.created_at,
                item.kind,
                item.live,
                item.search_text,
                item.body,
                item.ended_at
            ],
            |row| row.get(0),
        )?,
    };
    if item.kind == "user" {
        link_attachments(conn, seq, &item.attachments)?;
    }
    if let Some(run) = item.agent {
        crew::note_row(conn, thread, &item.id, run)?;
    }
    Ok(seq)
}

fn link_attachments(conn: &Connection, seq: i64, ids: &[String]) -> Result<()> {
    conn.prepare_cached("DELETE FROM item_attachments WHERE item_seq = ?1")?
        .execute([seq])?;
    let mut insert = conn.prepare_cached(
        "INSERT OR IGNORE INTO item_attachments (item_seq, attachment_id) VALUES (?1, ?2)",
    )?;
    for id in ids {
        insert.execute(params![seq, id])?;
    }
    Ok(())
}

/// The newest `limit` items below `before`, oldest first, and whether older ones remain.
pub(crate) fn before(
    conn: &Connection,
    thread: &ThreadId,
    before: Option<i64>,
    limit: u32,
) -> Result<(Vec<StoredItem>, bool)> {
    let wanted = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut stmt = conn.prepare_cached(BEFORE)?;
    // One more than asked tells whether older items remain.
    let mut rows = stmt
        .query_map(
            params![
                thread.as_str(),
                before.unwrap_or(i64::MAX),
                i64::from(limit) + 1
            ],
            StoredItem::read,
        )?
        .collect::<Vec<_>>();
    let has_older = rows.len() > wanted;
    rows.truncate(wanted);
    rows.reverse();
    Ok((readable("items", rows)?, has_older))
}

pub(crate) fn one(conn: &Connection, thread: &ThreadId, id: &ItemId) -> Result<Option<StoredItem>> {
    let sql = "SELECT id, turn_id, parent_id, ordinal, created_at, ended_at, body FROM items \
        WHERE thread_id = ?1 AND id = ?2";
    Ok(conn
        .prepare_cached(sql)?
        .query_row([thread.as_str(), id.as_str()], StoredItem::read)
        .optional()?)
}

pub(crate) fn messages(conn: &Connection, thread: &ThreadId) -> Result<Vec<StoredItem>> {
    let mut stmt = conn.prepare_cached(MESSAGES)?;
    readable(
        "items",
        stmt.query_map([thread.as_str()], StoredItem::read)?,
    )
}

pub(crate) fn last_ordinal(conn: &Connection, thread: &ThreadId) -> Result<i64> {
    Ok(conn
        .prepare_cached(LAST_ORDINAL)?
        .query_row([thread.as_str()], |row| row.get(0))?)
}

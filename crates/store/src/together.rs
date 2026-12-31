//! One write for changes of a thread that would lose or repeat a message if only some of them
//! were kept: the queue, the turn, and the rows that say where a message went.

use crate::db::begin;
use crate::items::{self, NewItem};
use crate::queue::{self, QueuedRow};
use crate::threads::{self, ThreadRow};
use crate::turns::{self, TurnRow};
use crate::{Result, requests};
use rusqlite::Connection;
use rustycrew_proto::{Item, QueuedMessage, RequestId, Thread, ThreadId, Turn};

#[derive(Clone, Debug, Default)]
pub struct Together {
    pub turns: Vec<Turn>,
    pub items: Vec<Item>,
    /// Requests to delete.
    pub requests: Vec<RequestId>,
    /// The whole queue, if it changed.
    pub queue: Option<Vec<QueuedMessage>>,
    pub thread: Option<Thread>,
}

pub(crate) struct Rows {
    turns: Vec<TurnRow>,
    items: Vec<NewItem>,
    requests: Vec<RequestId>,
    queue: Option<Vec<QueuedRow>>,
    thread: Option<ThreadRow>,
}

impl Rows {
    pub fn encode(changes: &Together) -> Result<Self> {
        let queue = changes.queue.as_ref();
        let queue = queue.map(|queue| queue.iter().map(QueuedRow::encode).collect());
        Ok(Self {
            turns: changes
                .turns
                .iter()
                .map(TurnRow::encode)
                .collect::<Result<_>>()?,
            items: changes
                .items
                .iter()
                .map(NewItem::encode)
                .collect::<Result<_>>()?,
            requests: changes.requests.clone(),
            queue: queue.transpose()?,
            thread: changes.thread.as_ref().map(ThreadRow::encode).transpose()?,
        })
    }
}

pub(crate) fn save(conn: &mut Connection, thread: &ThreadId, rows: &Rows) -> Result<()> {
    let tx = begin(conn)?;
    for turn in &rows.turns {
        turns::save(&tx, turn)?;
    }
    for item in &rows.items {
        items::save(&tx, thread.as_str(), item)?;
    }
    for request in &rows.requests {
        requests::delete(&tx, request)?;
    }
    if let Some(queue) = &rows.queue {
        queue::replace(&tx, thread, queue)?;
    }
    if let Some(row) = &rows.thread {
        threads::save(&tx, row)?;
    }
    tx.commit()?;
    Ok(())
}

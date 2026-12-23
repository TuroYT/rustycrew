//! Idempotency keys of `MessageSend`.

use crate::Result;
use crate::db::begin;
use rusqlite::{Connection, params};
use rustycrew_proto::{Millis, ThreadId};

/// How long a key is remembered.
pub(crate) const KEEP: Millis = 7 * 24 * 60 * 60 * 1000;

pub(crate) const FORGET_OLD: &str = "DELETE FROM claims WHERE at < ?1";

/// True the first time a key is seen for a thread. Keys older than [`KEEP`] are
/// forgotten, so the same key can be used again after that.
pub(crate) fn claim(
    conn: &mut Connection,
    thread: &ThreadId,
    key: &str,
    now: Millis,
) -> Result<bool> {
    let tx = begin(conn)?;
    tx.prepare_cached(FORGET_OLD)?
        .execute([now.saturating_sub(KEEP)])?;
    let claimed = tx
        .prepare_cached("INSERT OR IGNORE INTO claims (thread_id, key, at) VALUES (?1, ?2, ?3)")?
        .execute(params![thread.as_str(), key, now])?;
    tx.commit()?;
    Ok(claimed == 1)
}

use crate::Result;
use crate::codec::{corrupt, from_json, readable, tag, to_json, untag};
use rusqlite::{Connection, Row, params};
use rustycrew_proto::{Checkpoint, RunConfig, ThreadId, TokenUsage, Turn, TurnFailure};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct DataOut<'a> {
    config: &'a RunConfig,
    usage: &'a Option<TokenUsage>,
    failure: &'a Option<TurnFailure>,
}

#[derive(Deserialize)]
struct DataIn {
    config: RunConfig,
    usage: Option<TokenUsage>,
    #[serde(default)]
    failure: Option<TurnFailure>,
}

/// A turn as stored, JSON not yet decoded.
pub(crate) struct TurnRow {
    pub(crate) id: String,
    thread_id: String,
    ordinal: i64,
    status: String,
    error: Option<String>,
    started_at: i64,
    ended_at: Option<i64>,
    checkpoint: String,
    files: Option<i64>,
    additions: Option<i64>,
    deletions: Option<i64>,
    data: String,
}

impl TurnRow {
    pub fn encode(turn: &Turn) -> Result<Self> {
        let (checkpoint, files, additions, deletions) = match &turn.checkpoint {
            Checkpoint::Unavailable => ("unavailable", None, None, None),
            Checkpoint::Pending => ("pending", None, None, None),
            Checkpoint::Ready {
                files,
                additions,
                deletions,
            } => (
                "ready",
                Some(i64::from(*files)),
                Some(i64::from(*additions)),
                Some(i64::from(*deletions)),
            ),
        };
        Ok(Self {
            id: turn.id.to_string(),
            thread_id: turn.thread_id.to_string(),
            ordinal: i64::from(turn.ordinal),
            status: tag(&turn.status)?,
            error: turn.error.clone(),
            started_at: turn.started_at,
            ended_at: turn.ended_at,
            checkpoint: checkpoint.to_owned(),
            files,
            additions,
            deletions,
            data: to_json(&DataOut {
                config: &turn.config,
                usage: &turn.usage,
                failure: &turn.failure,
            })?,
        })
    }

    pub fn decode(self) -> Result<Turn> {
        let data: DataIn = from_json(&self.data)?;
        let counts = |value: Option<i64>| {
            value
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| corrupt(format!("turn {} has no change counts", self.id)))
        };
        let checkpoint = match self.checkpoint.as_str() {
            "unavailable" => Checkpoint::Unavailable,
            "pending" => Checkpoint::Pending,
            "ready" => Checkpoint::Ready {
                files: counts(self.files)?,
                additions: counts(self.additions)?,
                deletions: counts(self.deletions)?,
            },
            other => return Err(corrupt(format!("unknown checkpoint state `{other}`"))),
        };
        let ordinal = u32::try_from(self.ordinal)
            .map_err(|_| corrupt(format!("turn ordinal out of range: {}", self.ordinal)))?;
        Ok(Turn {
            id: self.id.into(),
            thread_id: self.thread_id.into(),
            ordinal,
            status: untag(&self.status)?,
            error: self.error,
            failure: data.failure,
            config: data.config,
            started_at: self.started_at,
            ended_at: self.ended_at,
            usage: data.usage,
            checkpoint,
        })
    }

    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            thread_id: row.get(1)?,
            ordinal: row.get(2)?,
            status: row.get(3)?,
            error: row.get(4)?,
            started_at: row.get(5)?,
            ended_at: row.get(6)?,
            checkpoint: row.get(7)?,
            files: row.get(8)?,
            additions: row.get(9)?,
            deletions: row.get(10)?,
            data: row.get(11)?,
        })
    }
}

pub(crate) const COLUMNS: &str = "id, thread_id, ordinal, status, error, started_at, ended_at, \
                                  checkpoint, files, additions, deletions, data";

pub(crate) fn list(conn: &Connection, thread: &ThreadId) -> Result<Vec<TurnRow>> {
    let sql = format!("SELECT {COLUMNS} FROM turns WHERE thread_id = ?1 ORDER BY ordinal");
    let mut stmt = conn.prepare_cached(&sql)?;
    readable("turns", stmt.query_map([thread.as_str()], TurnRow::read)?)
}

/// Ordinal of the newest turn, also of one that cannot be read. 0 without any.
pub(crate) fn last_ordinal(conn: &Connection, thread: &ThreadId) -> Result<u32> {
    let last: i64 = conn
        .prepare_cached("SELECT COALESCE(MAX(ordinal), 0) FROM turns WHERE thread_id = ?1")?
        .query_row([thread.as_str()], |row| row.get(0))?;
    u32::try_from(last).map_err(|_| corrupt(format!("turn ordinal out of range: {last}")))
}

pub(crate) fn save(conn: &Connection, row: &TurnRow) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO turns (id, thread_id, ordinal, status, error, started_at, ended_at,
                            checkpoint, files, additions, deletions, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT (thread_id, id) DO UPDATE SET
            ordinal = excluded.ordinal, status = excluded.status, error = excluded.error,
            started_at = excluded.started_at, ended_at = excluded.ended_at,
            checkpoint = excluded.checkpoint, files = excluded.files,
            additions = excluded.additions, deletions = excluded.deletions, data = excluded.data",
    )?
    .execute(params![
        row.id,
        row.thread_id,
        row.ordinal,
        row.status,
        row.error,
        row.started_at,
        row.ended_at,
        row.checkpoint,
        row.files,
        row.additions,
        row.deletions,
        row.data
    ])?;
    Ok(())
}

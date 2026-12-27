//! Token usage per ended turn, and subscription limits.

use crate::Result;
use crate::codec::{db_int, from_db_int};
use crate::db::begin;
use rusqlite::{Connection, params};
use rustycrew_proto::{AgentId, LimitWindow, Millis, TokenUsage, UsageRow};

/// One row per ended turn, so that usage outlives the thread it came from.
pub(crate) fn add(
    conn: &Connection,
    at: Millis,
    agent: &AgentId,
    model: &str,
    usage: &TokenUsage,
) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO usage (at, agent, model, input, output, cache_read, cache_write, cost_usd)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?
    .execute(params![
        at,
        agent.as_str(),
        model,
        db_int(usage.input),
        db_int(usage.output),
        db_int(usage.cache_read),
        db_int(usage.cache_write),
        usage.cost_usd.filter(|cost| cost.is_finite())
    ])?;
    Ok(())
}

/// Rows of one bucket kind. `?1` is the first moment, `?2` the client's offset in minutes.
/// A row whose time is too large for a calendar date is left out. A bucket is unpriced
/// when a turn in it used tokens and reported no cost.
macro_rules! by_bucket {
    ($bucket:literal, $window:literal) => {
        concat!(
            "SELECT day, agent, model, CAST(TOTAL(turns) AS INTEGER), TOTAL(input), TOTAL(output), \
                    TOTAL(cache_read), TOTAL(cache_write), SUM(cost_usd), TOTAL(unpriced) \
             FROM (SELECT ",
            $bucket,
            " AS day, agent, model, turns, input, output, cache_read, cache_write, cost_usd, \
                    (cost_usd IS NULL AND input + output + cache_read + cache_write > 0) AS unpriced \
                  FROM (SELECT at, agent, model, 1 AS turns, input, output, cache_read, \
                               cache_write, cost_usd FROM usage \
                        UNION ALL \
                        SELECT at, agent, model, turns, input, output, cache_read, cache_write, \
                               cost_usd FROM counted WHERE ours = 0) \
                  WHERE at >= ?1",
            $window,
            ") WHERE day IS NOT NULL \
             GROUP BY day, agent, model ORDER BY day, agent, model"
        )
    };
}

/// Days start at local midnight: `at` is shifted by the client's offset before its
/// date is taken.
pub(crate) const BY_DAY: &str = by_bucket!("date((at + ?2 * 60000) / 1000, 'unixepoch')", "");

/// The 24 hours from `?1`, cut at local hours: `2026-12-24T09`.
pub(crate) const BY_HOUR: &str = by_bucket!(
    "strftime('%Y-%m-%dT%H', (at + ?2 * 60000) / 1000, 'unixepoch')",
    " AND at < ?1 + 86400000"
);

pub(crate) fn by_day(
    conn: &Connection,
    since: Millis,
    utc_offset_minutes: i32,
) -> Result<Vec<UsageRow>> {
    rows(conn, BY_DAY, since, utc_offset_minutes)
}

pub(crate) fn by_hour(
    conn: &Connection,
    since: Millis,
    utc_offset_minutes: i32,
) -> Result<Vec<UsageRow>> {
    rows(conn, BY_HOUR, since, utc_offset_minutes)
}

fn rows(
    conn: &Connection,
    sql: &str,
    since: Millis,
    utc_offset_minutes: i32,
) -> Result<Vec<UsageRow>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(params![since, utc_offset_minutes], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, u32>(3)?,
            [row.get::<_, f64>(4)?, row.get(5)?, row.get(6)?, row.get(7)?],
            row.get::<_, Option<f64>>(8)?,
            row.get::<_, f64>(9)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (day, agent, model, turns, totals, cost_usd, unpriced) = row?;
        out.push(UsageRow {
            day,
            agent: agent.into(),
            model,
            turns,
            usage: TokenUsage {
                input: total("input", totals[0])?,
                output: total("output", totals[1])?,
                cache_read: total("cache_read", totals[2])?,
                cache_write: total("cache_write", totals[3])?,
                cost_usd,
            },
            unpriced: unpriced > 0.0,
        });
    }
    Ok(out)
}

/// `TOTAL` sums in floating point so that it never fails on overflow; token counts
/// stay far below the 2^53 where that loses precision.
fn total(column: &str, sum: f64) -> Result<u64> {
    from_db_int(column, sum.round() as i64)
}

pub(crate) fn limits(conn: &Connection) -> Result<Vec<LimitWindow>> {
    let mut stmt = conn.prepare_cached(
        "SELECT agent, label, used, resets_at, updated_at FROM limits ORDER BY agent, seq",
    )?;
    Ok(stmt
        .query_map([], |row| {
            Ok(LimitWindow {
                agent: row.get::<_, String>(0)?.into(),
                label: row.get(1)?,
                used: row.get(2)?,
                resets_at: row.get(3)?,
                updated_at: row.get(4)?,
                window_ms: None,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// Replaces every window of the agents present in `limits`.
pub(crate) fn limits_save(conn: &mut Connection, limits: &[LimitWindow]) -> Result<()> {
    let tx = begin(conn)?;
    {
        let mut delete = tx.prepare_cached("DELETE FROM limits WHERE agent = ?1")?;
        let mut done: Vec<&str> = Vec::new();
        for window in limits {
            if !done.contains(&window.agent.as_str()) {
                delete.execute([window.agent.as_str()])?;
                done.push(window.agent.as_str());
            }
        }
        let mut insert = tx.prepare_cached(
            "INSERT INTO limits (agent, label, used, resets_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (agent, label) DO UPDATE SET
                used = excluded.used, resets_at = excluded.resets_at,
                updated_at = excluded.updated_at",
        )?;
        for window in limits {
            // NaN is stored as NULL, which the column refuses.
            let used = if window.used.is_finite() {
                window.used
            } else {
                0.0
            };
            insert.execute(params![
                window.agent.as_str(),
                window.label,
                used,
                window.resets_at,
                window.updated_at
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

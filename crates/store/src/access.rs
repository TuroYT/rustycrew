//! Pairing codes and devices. Only hashes of secrets are stored.

use crate::Result;
use crate::codec::{tag, untag};
use crate::db::begin;
use rusqlite::{Connection, OptionalExtension, Row, params};
use rustycrew_proto::{Access, Device, DeviceId, Millis};

/// A device that has not been seen for this long can no longer sign in.
pub(crate) const IDLE_LIMIT: Millis = 30 * 24 * 60 * 60 * 1000;

/// Fails when the device that asks for the code is no longer paired.
pub(crate) fn pairing_add(
    conn: &Connection,
    code_hash: &str,
    access: Access,
    expires_at: Millis,
    created_by: Option<&DeviceId>,
) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO pairings (code_hash, access, expires_at, created_by) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (code_hash) DO UPDATE SET access = excluded.access,
            expires_at = excluded.expires_at, created_by = excluded.created_by",
    )?
    .execute(params![
        code_hash,
        tag(&access)?,
        expires_at,
        created_by.map(DeviceId::as_str)
    ])?;
    Ok(())
}

/// Consumes the code, and forgets the codes that expired.
pub(crate) fn pairing_take(
    conn: &mut Connection,
    code_hash: &str,
    now: Millis,
) -> Result<Option<Access>> {
    let tx = begin(conn)?;
    let taken: Option<(String, i64)> = tx
        .prepare_cached("DELETE FROM pairings WHERE code_hash = ?1 RETURNING access, expires_at")?
        .query_row([code_hash], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    tx.prepare_cached("DELETE FROM pairings WHERE expires_at <= ?1")?
        .execute([now])?;
    tx.commit()?;
    match taken {
        Some((access, expires_at)) if expires_at > now => Ok(Some(untag(&access)?)),
        _ => Ok(None),
    }
}

pub(crate) fn device_add(conn: &Connection, device: &Device, token_hash: &str) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO devices (id, name, access, created_at, last_seen_at, token_hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        device.id.as_str(),
        device.name,
        tag(&device.access)?,
        device.created_at,
        device.last_seen_at,
        token_hash
    ])?;
    Ok(())
}

const DEVICE_COLUMNS: &str = "id, name, access, created_at, last_seen_at";

/// A device as stored, access not yet decoded.
pub(crate) struct DeviceRow {
    id: String,
    name: String,
    access: String,
    created_at: i64,
    last_seen_at: i64,
}

impl DeviceRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            access: row.get(2)?,
            created_at: row.get(3)?,
            last_seen_at: row.get(4)?,
        })
    }

    pub fn decode(self) -> Result<Device> {
        Ok(Device {
            id: self.id.into(),
            name: self.name,
            access: untag(&self.access)?,
            created_at: self.created_at,
            last_seen_at: self.last_seen_at,
            current: false,
        })
    }
}

/// Finds the device and records that it was seen now.
pub(crate) fn device_by_token(
    conn: &mut Connection,
    token_hash: &str,
    now: Millis,
) -> Result<Option<DeviceRow>> {
    let tx = begin(conn)?;
    let sql = format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE token_hash = ?1");
    let Some(mut device) = tx
        .prepare_cached(&sql)?
        .query_row([token_hash], DeviceRow::read)
        .optional()?
    else {
        return Ok(None);
    };
    if now.saturating_sub(device.last_seen_at) > IDLE_LIMIT {
        return Ok(None);
    }
    if now > device.last_seen_at {
        tx.prepare_cached("UPDATE devices SET last_seen_at = ?2 WHERE id = ?1")?
            .execute(params![device.id, now])?;
        device.last_seen_at = now;
    }
    tx.commit()?;
    Ok(Some(device))
}

pub(crate) fn devices(conn: &Connection) -> Result<Vec<DeviceRow>> {
    let sql = format!("SELECT {DEVICE_COLUMNS} FROM devices ORDER BY created_at, seq");
    let mut stmt = conn.prepare_cached(&sql)?;
    Ok(stmt
        .query_map([], DeviceRow::read)?
        .collect::<rusqlite::Result<_>>()?)
}

/// The pairing codes it made go with it.
pub(crate) fn device_delete(conn: &Connection, id: &DeviceId) -> Result<()> {
    conn.prepare_cached("DELETE FROM devices WHERE id = ?1")?
        .execute([id.as_str()])?;
    Ok(())
}

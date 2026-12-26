//! Pairing codes and devices. Tokens and codes are stored as hashes only. The key made from a
//! code is stored as it is, because a handshake needs it, and goes when the code does.

use crate::Result;
use crate::codec::{tag, untag};
use crate::db::begin;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, types::Value};
use rustycrew_proto::{Access, Device, DeviceId, Millis};
use std::fmt;

/// A device that has not been seen for this long can no longer sign in.
pub(crate) const IDLE_LIMIT: Millis = 30 * 24 * 60 * 60 * 1000;

/// A code that one new device may use.
#[derive(Clone)]
pub struct PairingCode {
    /// Hex SHA-256 of the code.
    pub hash: String,
    /// The key that both ends of an encrypted pairing make from the code.
    pub psk: [u8; 32],
    pub access: Access,
    pub expires_at: Millis,
    /// The code is forgotten with the device that made it. `None` when this machine did.
    pub created_by: Option<DeviceId>,
}

impl fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingCode")
            .field("access", &self.access)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// What a device proves itself with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Credential {
    /// Hex SHA-256 of its session token.
    Token(String),
    /// Its public key.
    Key(Vec<u8>),
}

impl Credential {
    fn column(&self) -> &'static str {
        match self {
            Self::Token(_) => "token_hash",
            Self::Key(_) => "public_key",
        }
    }

    fn value(&self) -> Value {
        match self {
            Self::Token(hash) => Value::Text(hash.clone()),
            Self::Key(key) => Value::Blob(key.clone()),
        }
    }
}

/// A new device, with the access of the code it used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    pub device: Device,
    /// An older approval of the same key, which this one ended.
    pub replaced: Option<DeviceId>,
}

/// Fails when the device that asks for the code is no longer paired.
pub(crate) fn pairing_add(conn: &Connection, code: &PairingCode) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO pairings (code_hash, access, expires_at, created_by, psk)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (code_hash) DO UPDATE SET access = excluded.access, psk = excluded.psk,
            expires_at = excluded.expires_at, created_by = excluded.created_by",
    )?
    .execute(params![
        code.hash,
        tag(&code.access)?,
        code.expires_at,
        code.created_by.as_ref().map(DeviceId::as_str),
        code.psk,
    ])?;
    Ok(())
}

/// The hash and the key of every code that is valid now.
pub(crate) fn pairing_keys(conn: &Connection, now: Millis) -> Result<Vec<(String, [u8; 32])>> {
    let keys = conn
        .prepare_cached(
            "SELECT code_hash, psk FROM pairings WHERE psk IS NOT NULL AND expires_at > ?1",
        )?
        .query_map([now], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(keys)
}

fn forget_expired(tx: &Transaction<'_>, now: Millis) -> Result<()> {
    tx.prepare_cached("DELETE FROM pairings WHERE expires_at <= ?1")?
        .execute([now])?;
    Ok(())
}

/// Consumes the code and adds the device, both or neither. `device` gets the access of the code
/// and the name of who made it.
pub(crate) fn pair(
    conn: &mut Connection,
    code_hash: &str,
    mut device: Device,
    credential: &Credential,
    now: Millis,
) -> Result<Option<Paired>> {
    let tx = begin(conn)?;
    let taken: Option<(String, i64, Option<String>)> = tx
        .prepare_cached(
            "DELETE FROM pairings WHERE code_hash = ?1 RETURNING access, expires_at, created_by",
        )?
        .query_row([code_hash], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    forget_expired(&tx, now)?;
    let Some((access, _, created_by)) = taken.filter(|(_, expires_at, _)| *expires_at > now) else {
        tx.commit()?;
        return Ok(None);
    };
    device.access = untag(&access)?;
    device.approved_by = created_by.map(DeviceId::from);
    let replaced = forget_credential(&tx, credential)?;
    device_add(&tx, &device, credential)?;
    tx.commit()?;
    Ok(Some(Paired { device, replaced }))
}

fn forget_credential(tx: &Transaction<'_>, credential: &Credential) -> Result<Option<DeviceId>> {
    let sql = format!(
        "DELETE FROM devices WHERE {} = ?1 RETURNING id",
        credential.column()
    );
    let id: Option<String> = tx
        .prepare_cached(&sql)?
        .query_row([credential.value()], |row| row.get(0))
        .optional()?;
    Ok(id.map(DeviceId::from))
}

pub(crate) fn device_add(
    conn: &Connection,
    device: &Device,
    credential: &Credential,
) -> Result<()> {
    let sql = format!(
        "INSERT INTO devices
            (id, name, access, created_at, last_seen_at, client_kind, approved_by, {})
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        credential.column()
    );
    conn.prepare_cached(&sql)?.execute(params![
        device.id.as_str(),
        device.name,
        tag(&device.access)?,
        device.created_at,
        device.last_seen_at,
        tag(&device.client)?,
        device.approved_by.as_ref().map(DeviceId::as_str),
        credential.value(),
    ])?;
    Ok(())
}

const DEVICE_COLUMNS: &str = "id, name, access, created_at, last_seen_at, client_kind, approved_by";

/// A device as stored, access not yet decoded.
pub(crate) struct DeviceRow {
    id: String,
    name: String,
    access: String,
    created_at: i64,
    last_seen_at: i64,
    client_kind: String,
    approved_by: Option<String>,
}

impl DeviceRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            access: row.get(2)?,
            created_at: row.get(3)?,
            last_seen_at: row.get(4)?,
            client_kind: row.get(5)?,
            approved_by: row.get(6)?,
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
            client: untag(&self.client_kind)?,
            approved_by: self.approved_by.map(DeviceId::from),
        })
    }
}

/// Finds the device and records that it was seen now.
pub(crate) fn device_by(
    conn: &mut Connection,
    credential: &Credential,
    now: Millis,
) -> Result<Option<DeviceRow>> {
    let tx = begin(conn)?;
    let column = credential.column();
    let sql = format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE {column} = ?1");
    let Some(mut device) = tx
        .prepare_cached(&sql)?
        .query_row([credential.value()], DeviceRow::read)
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

//! The Connect server that this machine is linked to. Its token is in a file of its own.

use crate::Result;
use crate::codec::{tag, untag};
use crate::db::begin;
use rusqlite::{Connection, OptionalExtension};
use rustycrew_proto::{BrowserRule, ClientKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectAccount {
    pub url: String,
    /// The name of the account there.
    pub account: String,
    /// The id of this machine there.
    pub machine: String,
}

pub(crate) fn get(conn: &Connection) -> Result<Option<ConnectAccount>> {
    Ok(conn
        .prepare_cached("SELECT url, account, machine FROM connect")?
        .query_row([], |row| {
            Ok(ConnectAccount {
                url: row.get(0)?,
                account: row.get(1)?,
                machine: row.get(2)?,
            })
        })
        .optional()?)
}

pub(crate) fn set(conn: &Connection, link: Option<&ConnectAccount>) -> Result<()> {
    match link {
        Some(ConnectAccount {
            url,
            account,
            machine,
        }) => conn
            .prepare_cached(
                "INSERT OR REPLACE INTO connect (id, url, account, machine) VALUES (1, ?1, ?2, ?3)",
            )?
            .execute([url, account, machine])?,
        None => conn.prepare_cached("DELETE FROM connect")?.execute([])?,
    };
    Ok(())
}

pub(crate) fn browsers(conn: &Connection) -> Result<BrowserRule> {
    let stored: Option<String> = conn
        .prepare_cached("SELECT browsers FROM connect_rule")?
        .query_row([], |row| row.get(0))
        .optional()?;
    stored.map_or(Ok(BrowserRule::default()), |rule| untag(&rule))
}

/// Pairing codes that these browsers made under the old rule end with it.
pub(crate) fn set_browsers(conn: &mut Connection, rule: BrowserRule) -> Result<()> {
    let tx = begin(conn)?;
    tx.prepare_cached("INSERT OR REPLACE INTO connect_rule (id, browsers) VALUES (1, ?1)")?
        .execute([tag(&rule)?])?;
    tx.prepare_cached(
        "DELETE FROM pairings
         WHERE created_by IN (SELECT id FROM devices WHERE client_kind = ?1)",
    )?
    .execute([tag(&ClientKind::ConnectBrowser)?])?;
    tx.commit()?;
    Ok(())
}

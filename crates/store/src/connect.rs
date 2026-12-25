//! The Connect server that this machine is linked to. Its token is in a file of its own.

use crate::Result;
use rusqlite::{Connection, OptionalExtension};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectAccount {
    pub url: String,
    /// The name of the account there.
    pub account: String,
}

pub(crate) fn get(conn: &Connection) -> Result<Option<ConnectAccount>> {
    Ok(conn
        .prepare_cached("SELECT url, account FROM connect")?
        .query_row([], |row| {
            Ok(ConnectAccount {
                url: row.get(0)?,
                account: row.get(1)?,
            })
        })
        .optional()?)
}

pub(crate) fn set(conn: &Connection, link: Option<&ConnectAccount>) -> Result<()> {
    match link {
        Some(ConnectAccount { url, account }) => conn
            .prepare_cached("INSERT OR REPLACE INTO connect (id, url, account) VALUES (1, ?1, ?2)")?
            .execute([url, account])?,
        None => conn.prepare_cached("DELETE FROM connect")?.execute([])?,
    };
    Ok(())
}

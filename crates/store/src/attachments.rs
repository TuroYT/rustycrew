use crate::Result;
use crate::codec::{db_int, from_db_int};
use crate::db::begin;
use rusqlite::{Connection, OptionalExtension, params};
use rustycrew_proto::{Attachment, AttachmentId, Millis};

pub(crate) fn add(conn: &Connection, attachment: &Attachment, now: Millis) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO attachments (id, name, mime, size, created_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET
            name = excluded.name, mime = excluded.mime, size = excluded.size,
            created_at = excluded.created_at",
    )?
    .execute(params![
        attachment.id.as_str(),
        attachment.name,
        attachment.mime,
        db_int(attachment.size),
        now
    ])?;
    Ok(())
}

/// In the order asked. Unknown ids are left out.
pub(crate) fn get(conn: &Connection, ids: &[AttachmentId]) -> Result<Vec<Attachment>> {
    let mut stmt = conn.prepare_cached("SELECT name, mime, size FROM attachments WHERE id = ?1")?;
    let mut found = Vec::with_capacity(ids.len());
    for id in ids {
        let row = stmt
            .query_row([id.as_str()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)?))
            })
            .optional()?;
        if let Some((name, mime, size)) = row {
            found.push(Attachment {
                id: id.clone(),
                name,
                mime,
                size: from_db_int("attachment size", size)?,
            });
        }
    }
    Ok(found)
}

/// Deletes the uploads created before `before` that no item or queued message uses.
pub(crate) fn prune(conn: &mut Connection, before: Millis) -> Result<Vec<AttachmentId>> {
    let tx = begin(conn)?;
    let mut ids: Vec<(i64, String)> = tx
        .prepare_cached(
            "DELETE FROM attachments WHERE created_at < ?1
               AND NOT EXISTS (SELECT 1 FROM item_attachments WHERE attachment_id = attachments.id)
               AND NOT EXISTS (SELECT 1 FROM queue_attachments WHERE attachment_id = attachments.id)
             RETURNING created_at, id",
        )?
        .query_map([before], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    tx.commit()?;
    ids.sort();
    Ok(ids.into_iter().map(|(_, id)| id.into()).collect())
}

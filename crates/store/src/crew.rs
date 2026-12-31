//! Subagents and workflows of a thread. Each belongs to the row of the call that started it,
//! and goes with it.

use crate::Result;
use crate::codec::{from_json, pass_over, readable, to_json};
use crate::db::begin;
use crate::items::StoredItem;
use rusqlite::{Connection, OptionalExtension, params};
use rustycrew_proto::{Crew, CrewId, CrewMember, CrewRun, ItemId, Millis, ThreadId};
use std::collections::HashMap;

/// `position` of what is the row itself: a run, or a subagent called alone.
const ALONE: i64 = -1;

/// A row that was never followed has no data: its item tells the little that is known.
pub(crate) const LIST: &str = "SELECT c.data, c.run, i.id, i.turn_id, i.parent_id, i.ordinal, \
        i.created_at, i.ended_at, CASE WHEN c.data IS NULL THEN i.body ELSE 'null' END \
    FROM crew c JOIN items i ON i.thread_id = c.thread_id AND i.id = c.item_id \
    WHERE c.thread_id = ?1";

pub(crate) const OPEN: &str =
    "SELECT thread_id, item_id, position, run, data FROM crew WHERE open = 1";

/// What a subagent wrote and did, and those it started itself.
pub(crate) const WORK: &str = "WITH RECURSIVE inside (id) AS ( \
        SELECT id FROM items WHERE thread_id = ?1 AND parent_id = ?2 \
        UNION SELECT i.id FROM inside JOIN items i ON i.thread_id = ?1 AND i.parent_id = inside.id \
    ) SELECT id, turn_id, parent_id, ordinal, created_at, ended_at, body FROM items \
    WHERE thread_id = ?1 AND id IN (SELECT id FROM inside)";

const SAVE: &str = "INSERT INTO crew (thread_id, item_id, position, run, open, file, data) \
    SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7 \
        WHERE EXISTS (SELECT 1 FROM items WHERE thread_id = ?1 AND id = ?2) \
    ON CONFLICT (thread_id, item_id, position) DO UPDATE SET \
        run = excluded.run, open = excluded.open, data = excluded.data, \
        file = COALESCE(excluded.file, file)";

/// One run or member, ready to be written.
pub(crate) struct NewEntry {
    item_id: String,
    position: i64,
    run: bool,
    open: bool,
    file: Option<String>,
    data: String,
}

fn position(id: &CrewId) -> i64 {
    id.index.map_or(ALONE, i64::from)
}

impl NewEntry {
    fn run(run: &CrewRun) -> Result<Self> {
        Ok(Self {
            item_id: run.row.to_string(),
            position: ALONE,
            run: true,
            open: !run.state.is_over(),
            file: None,
            data: to_json(run)?,
        })
    }

    fn member(member: &CrewMember, file: Option<String>) -> Result<Self> {
        Ok(Self {
            item_id: member.id.row.to_string(),
            position: position(&member.id),
            run: false,
            open: !member.state.is_over(),
            file,
            data: to_json(member)?,
        })
    }

    pub fn all(crew: &Crew, files: &[(CrewId, String)]) -> Result<Vec<Self>> {
        let files: HashMap<&CrewId, &String> = files.iter().map(|(id, file)| (id, file)).collect();
        let members = crew.members.iter().map(|member| {
            let file = files.get(&member.id).map(|file| (*file).clone());
            Self::member(member, file)
        });
        crew.runs.iter().map(Self::run).chain(members).collect()
    }
}

/// What belongs to a row that is gone meanwhile is passed over.
pub(crate) fn save(conn: &mut Connection, thread: &ThreadId, entries: &[NewEntry]) -> Result<()> {
    let tx = begin(conn)?;
    for entry in entries {
        write(&tx, thread.as_str(), entry)?;
    }
    tx.commit()?;
    Ok(())
}

fn write(conn: &Connection, thread: &str, entry: &NewEntry) -> Result<()> {
    conn.prepare_cached(SAVE)?.execute(params![
        thread,
        entry.item_id,
        entry.position,
        entry.run,
        entry.open,
        entry.file,
        entry.data
    ])?;
    Ok(())
}

/// Makes a place for the agent behind a row, for as long as nothing more is told of it.
pub(crate) fn note_row(conn: &Connection, thread: &str, item: &str, run: bool) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO crew (thread_id, item_id, position, run, open) VALUES (?1, ?2, ?3, ?4, 0) \
         ON CONFLICT DO NOTHING",
    )?
    .execute(params![thread, item, ALONE, run])?;
    Ok(())
}

pub(crate) struct StoredEntry {
    data: Option<String>,
    run: bool,
    item: StoredItem,
}

pub(crate) fn list(conn: &Connection, thread: &ThreadId) -> Result<Vec<StoredEntry>> {
    let mut stmt = conn.prepare_cached(LIST)?;
    let entries = stmt.query_map([thread.as_str()], |row| {
        Ok(StoredEntry {
            data: row.get(0)?,
            run: row.get(1)?,
            item: StoredItem::read_from(row, 2)?,
        })
    })?;
    readable("crew", entries)
}

/// Without those that cannot be read.
pub(crate) fn decode(entries: Vec<StoredEntry>) -> Crew {
    let (mut runs, mut members) = (Vec::new(), Vec::new());
    for StoredEntry { data, run, item } in entries {
        let id = item.id.clone();
        let read = || -> Result<()> {
            match (data, run) {
                (Some(data), true) => runs.push(from_json(&data)?),
                (Some(data), false) => members.push(from_json(&data)?),
                (None, true) => runs.extend(CrewRun::of(&item.decode()?)),
                (None, false) => members.extend(CrewMember::of(&item.decode()?)),
            }
            Ok(())
        };
        if let Err(error) = read() {
            pass_over("crew", &id, &error);
        }
    }
    Crew::new(runs, members)
}

pub(crate) fn file(conn: &Connection, thread: &ThreadId, id: &CrewId) -> Result<Option<String>> {
    let file = conn
        .prepare_cached(
            "SELECT file FROM crew WHERE thread_id = ?1 AND item_id = ?2 AND position = ?3",
        )?
        .query_row(
            params![thread.as_str(), id.row.as_str(), position(id)],
            |row| row.get(0),
        )
        .optional()?;
    Ok(file.flatten())
}

pub(crate) fn work(conn: &Connection, thread: &ThreadId, row: &ItemId) -> Result<Vec<StoredItem>> {
    let mut stmt = conn.prepare_cached(WORK)?;
    readable(
        "items",
        stmt.query_map([thread.as_str(), row.as_str()], StoredItem::read)?,
    )
}

/// Nobody is at work after a restart. What cannot be read stays as it is.
pub(crate) fn stop_all(conn: &Connection, now: Millis) -> Result<()> {
    let open: Vec<(String, String, bool, String)> = readable(
        "crew",
        conn.prepare_cached(OPEN)?.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(3)?, row.get(4)?))
        })?,
    )?;
    for (thread, item, run, data) in open {
        match stopped(run, &data, now) {
            Ok(entry) => write(conn, &thread, &entry)?,
            Err(error) => pass_over("crew", &item, &error),
        }
    }
    Ok(())
}

fn stopped(run: bool, data: &str, now: Millis) -> Result<NewEntry> {
    if run {
        let mut run: CrewRun = from_json(data)?;
        run.stop(now);
        NewEntry::run(&run)
    } else {
        let mut member: CrewMember = from_json(data)?;
        member.stop(now);
        NewEntry::member(&member, None)
    }
}

/// Copies who belongs to the copied rows. `ids` leads from an old row to its copy.
pub(crate) fn copy(
    conn: &Connection,
    from: &str,
    to: &str,
    ids: &HashMap<&str, String>,
) -> Result<()> {
    type Copied = (String, bool, Option<String>, Option<String>);
    let entries: Vec<Copied> = conn
        .prepare_cached("SELECT item_id, run, file, data FROM crew WHERE thread_id = ?1")?
        .query_map([from], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (item, run, file, data) in entries {
        let Some(row) = ids.get(item.as_str()) else {
            continue;
        };
        let Some(data) = data else {
            note_row(conn, to, row, run)?;
            continue;
        };
        let entry = if run {
            NewEntry::run(&CrewRun {
                row: row.as_str().into(),
                ..from_json(&data)?
            })?
        } else {
            let mut member: CrewMember = from_json(&data)?;
            member.id.row = row.as_str().into();
            member.parent = member
                .parent
                .and_then(|parent| ids.get(parent.as_str()))
                .map(|parent| parent.as_str().into());
            NewEntry::member(&member, file)?
        };
        write(conn, to, &entry)?;
    }
    Ok(())
}

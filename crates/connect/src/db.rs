//! The database file, and the thread that owns its connection and runs what is sent to it.

use anyhow::{Context, bail};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use rustycrew_platform::private;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread::JoinHandle,
    time::Duration,
};

/// `reset-owner` writes to the file while the server runs.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// One script per version of the schema. Append, never edit a released one.
const MIGRATIONS: &[&str] = &[V1, V2, V3];

const V1: &str = "
CREATE TABLE accounts (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT NOT NULL,
    role          TEXT NOT NULL CHECK (role IN ('owner', 'member')),
    disabled_at   INTEGER,
    created_at    INTEGER NOT NULL
) STRICT;
CREATE UNIQUE INDEX accounts_owner ON accounts (role) WHERE role = 'owner';

CREATE TABLE sessions (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    token_hash   TEXT NOT NULL UNIQUE,
    account_id   TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL
) STRICT;
CREATE INDEX sessions_account ON sessions (account_id);

-- Browsers that signed in before. They stay known after the session.
CREATE TABLE browsers (
    token_hash   TEXT PRIMARY KEY,
    account_id   TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    last_used_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX browsers_account ON browsers (account_id);

CREATE TABLE machines (
    id           TEXT PRIMARY KEY,
    account_id   TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    public_key   BLOB NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE,
    version      TEXT NOT NULL,
    added_at     INTEGER NOT NULL,
    last_seen_at INTEGER,
    UNIQUE (account_id, public_key)
) STRICT;

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT, WITHOUT ROWID;
";

/// Links that make a member, or give one a new password. The code is kept as a hash.
const V2: &str = "
CREATE TABLE invitations (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    hash       TEXT NOT NULL UNIQUE,
    -- The member who gets a new password. Null for someone who is not a member yet.
    account_id TEXT REFERENCES accounts (id) ON DELETE CASCADE,
    created_by TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT;
CREATE INDEX invitations_account ON invitations (account_id);
";

/// When an account was last used, and on which days, for the numbers that the owner sees.
const V3: &str = "
ALTER TABLE accounts ADD COLUMN last_seen_at INTEGER;
UPDATE accounts SET last_seen_at =
    (SELECT max(last_seen_at) FROM sessions WHERE sessions.account_id = accounts.id);

-- One row for each account and day (UTC) that it was used. Kept for 30 days.
CREATE TABLE activity (
    day        INTEGER NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    PRIMARY KEY (day, account_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX activity_account ON activity (account_id);
";

/// Opens or creates the database and brings it to the current schema.
pub fn connect(path: &Path) -> anyhow::Result<Connection> {
    if let Some(folder) = path.parent() {
        private::create_dir(folder)
            .with_context(|| format!("cannot create {}", folder.display()))?;
    }
    private::create(path).with_context(|| {
        format!(
            "cannot write {}: the data folder must belong to the user that runs Connect",
            path.display()
        )
    })?;
    open(path).with_context(|| format!("cannot open {}", path.display()))
}

fn open(path: &Path) -> anyhow::Result<Connection> {
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn migrate(conn: &mut Connection) -> anyhow::Result<()> {
    let tx = begin(conn)?;
    let found: u32 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let found = found as usize;
    if found > MIGRATIONS.len() {
        bail!("it was written by a newer version of Connect. Start that version, or a newer one");
    }
    for script in &MIGRATIONS[found..] {
        tx.execute_batch(script)?;
    }
    tx.pragma_update(None, "user_version", MIGRATIONS.len() as i64)?;
    tx.commit()?;
    Ok(())
}

/// Takes the write lock at once, so that the timeout applies.
pub fn begin(conn: &mut Connection) -> rusqlite::Result<Transaction<'_>> {
    conn.transaction_with_behavior(TransactionBehavior::Immediate)
}

/// The database file with what SQLite keeps beside it.
pub fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// Handle to the thread. Dropping it lets the queued work finish and closes the file.
pub struct Db {
    jobs: Option<Sender<Job>>,
    worker: Option<JoinHandle<()>>,
}

impl Db {
    pub fn spawn(conn: Connection) -> anyhow::Result<Self> {
        let (jobs, queue) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("connect-store".into())
            .spawn(move || serve(conn, &queue))
            .context("cannot start the database thread")?;
        Ok(Self {
            jobs: Some(jobs),
            worker: Some(worker),
        })
    }

    /// Runs `work` in one transaction. It is done also if the caller stops waiting.
    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        const CLOSED: &str = "the database thread stopped";
        let (reply, answer) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move |conn| {
            let result = begin(conn).and_then(|tx| {
                let value = work(&tx)?;
                tx.commit()?;
                Ok(value)
            });
            let _ = reply.send(result);
        });
        let jobs = self.jobs.as_ref().context(CLOSED)?;
        jobs.send(job).ok().context(CLOSED)?;
        Ok(answer.await.context(CLOSED)??)
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        // Closing the channel ends the loop once the queue is empty.
        self.jobs = None;
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            tracing::error!("the database thread panicked");
        }
    }
}

fn serve(mut conn: Connection, queue: &Receiver<Job>) {
    while let Ok(job) = queue.recv() {
        job(&mut conn);
    }
    if let Err((_, error)) = conn.close() {
        tracing::warn!("closing the database failed: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_a_newer_version_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.sqlite");
        let conn = connect(&path).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        drop(conn);
        let error = connect(&path).unwrap_err();
        assert!(format!("{error:#}").contains("newer version"), "{error:#}");
    }

    #[test]
    fn a_file_that_is_no_database_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.sqlite");
        std::fs::write(&path, "only text ".repeat(500)).unwrap();
        let error = format!("{:#}", connect(&path).unwrap_err());
        assert!(
            error.contains("a.sqlite") && error.contains("not a database"),
            "{error}"
        );
    }

    #[test]
    fn a_database_of_version_0_2_keeps_its_data_and_stays_by_invitation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.sqlite");
        std::fs::File::create(&path).unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!(
            "{V1}{V2}
             INSERT INTO accounts (id, name, password_hash, role, created_at)
                 VALUES ('a', 'ada', 'h', 'owner', 1), ('b', 'bob', 'h', 'member', 2);
             INSERT INTO sessions (token_hash, account_id, name, created_at, last_seen_at)
                 VALUES ('t', 'b', 'Firefox', 3, 40), ('u', 'b', 'Chrome', 3, 50);
             INSERT INTO settings (key, value) VALUES ('machines_per_account', '7');
             PRAGMA user_version = 2;"
        ))
        .unwrap();
        drop(old);
        let conn = connect(&path).unwrap();
        let seen = |id: &str| -> Option<i64> {
            let sql = "SELECT last_seen_at FROM accounts WHERE id = ?1";
            conn.query_row(sql, [id], |row| row.get(0)).unwrap()
        };
        assert_eq!((seen("a"), seen("b")), (None, Some(50)));
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(count("SELECT count(*) FROM accounts"), 2);
        assert_eq!(count("SELECT count(*) FROM sessions"), 2);
        assert_eq!(count("SELECT count(*) FROM settings"), 1);
        assert_eq!(count("PRAGMA user_version"), 3);
    }

    #[test]
    fn opening_twice_keeps_the_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("a.sqlite");
        let conn = connect(&path).unwrap();
        conn.execute("INSERT INTO settings VALUES ('a', 'b')", [])
            .unwrap();
        drop(conn);
        let conn = connect(&path).unwrap();
        let kept: String = conn
            .query_row("SELECT value FROM settings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, "b");
    }
}

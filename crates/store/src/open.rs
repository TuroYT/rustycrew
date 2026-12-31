//! Creating the file, tuning the connection, migrating.

use crate::{Result, schema};
use rusqlite::{Connection, OpenFlags, ffi};
use rustycrew_platform::private;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a statement waits for a lock held by another process.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// How long opening waits. Another process may be creating or updating the same file, which
/// can take much longer than one statement on a large file or a slow disk.
const OPEN_TIMEOUT: Duration = Duration::from_secs(60);
/// Pause between two tries when SQLite does not wait for the lock by itself.
const BUSY_PAUSE: Duration = Duration::from_millis(5);
/// Most prepared statements kept per connection. The store uses about sixty.
const STATEMENT_CACHE: usize = 128;
/// The WAL file is cut back to this size after a checkpoint.
const WAL_SIZE_LIMIT: i64 = 64 * 1024 * 1024;

/// Opens the database for the writer thread.
pub(crate) fn connect(path: &Path) -> Result<Connection> {
    prepare_file(path)?;
    let mut conn = Connection::open_with_flags(
        path,
        // No URI flag: a path is a path, even one that starts with `file:`.
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    tune(&conn)?;
    schema::migrate(&mut conn, schema::MIGRATIONS)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    #[cfg(windows)]
    restrict_siblings(path)?;
    Ok(conn)
}

fn tune(conn: &Connection) -> Result<()> {
    conn.busy_timeout(OPEN_TIMEOUT)?;
    let mode = switch_to_wal(conn)?;
    if !mode.eq_ignore_ascii_case("wal") {
        tracing::warn!("the database cannot use WAL here, it runs in {mode} mode");
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update(None, "journal_size_limit", WAL_SIZE_LIMIT)?;
    conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE);
    Ok(())
}

/// Asks for WAL and returns the mode in use. When two programs switch the same new file at
/// once, SQLite answers "busy" to one of them without waiting, so the wait is done here.
fn switch_to_wal(conn: &Connection) -> Result<String> {
    let deadline = Instant::now() + OPEN_TIMEOUT;
    loop {
        match conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0)) {
            Err(err) if is_busy(&err) && Instant::now() < deadline => {
                std::thread::sleep(BUSY_PAUSE);
            }
            answer => return Ok(answer?),
        }
    }
}

fn is_busy(err: &rusqlite::Error) -> bool {
    err.sqlite_error_code() == Some(ffi::ErrorCode::DatabaseBusy)
}

/// Creates the folder and the file so that only the owner can read them.
fn prepare_file(path: &Path) -> Result<()> {
    let context = |what: &str| format!("cannot {what} {}", path.display());
    if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        private::create_dir(folder).map_err(|e| io_error(&context("create the folder of"), &e))?;
    }
    private::create(path).map_err(|e| io_error(&context("create"), &e))?;
    restrict_siblings(path)
}

/// SQLite gives `-wal` and `-shm` the mode of the main file, but on Windows the rules of
/// the folder.
fn restrict_siblings(path: &Path) -> Result<()> {
    for suffix in ["-wal", "-shm"] {
        let sibling = sibling(path, suffix);
        private::restrict_if_exists(&sibling)
            .map_err(|e| io_error(&format!("cannot restrict {}", sibling.display()), &e))?;
    }
    Ok(())
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// An I/O failure around the database file, shown like any other database error.
pub(crate) fn io_error(message: &str, err: &std::io::Error) -> crate::StoreError {
    crate::StoreError::Sqlite(rusqlite::Error::SqliteFailure(
        ffi::Error::new(ffi::SQLITE_CANTOPEN),
        Some(format!("{message}: {err}")),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Credential, Store, StoreError};
    use rustycrew_proto::{Access, ClientKind, ItemBody, MessageState, ThreadId, TurnOutcome};

    /// A file as the first release wrote it: the v1 script, then data through plain SQL.
    fn write_v1_file(path: &Path) {
        let conn = Connection::open(path).expect("create");
        conn.execute_batch(schema::MIGRATIONS[0])
            .expect("v1 schema");
        conn.pragma_update(None, "user_version", 1)
            .expect("version");
        conn.execute_batch(
            r#"
            INSERT INTO projects VALUES ('p', 'Old project', '/old', 1, 'main', 0, 0, 100, '{"default_config":null,"default_workspace":null,"actions":[]}');
            INSERT INTO threads (id, project_id, title, branch, status, pinned, unread, created_at, last_activity_at, queue_paused, data)
              VALUES ('t', 'p', 'Legacy thread', NULL, 'idle', 0, 0, 100, 200, 0,
                '{"config":{"agent":"claude","model":null,"effort":null,"mode":"supervised","plan":false},"workspace":{"kind":"local","path":"/old","branch":null,"base_branch":null},"origin":null,"pull_request":null,"context":null}');
            INSERT INTO items (id, thread_id, ordinal, created_at, kind, live, search_text, body)
              VALUES ('i1', 't', 1, 100, 'user', 0, 'remember the milk',
                '{"type":"user","text":"remember the milk","attachments":[],"comments":[],"steered":false}');
            INSERT INTO threads (id, project_id, title, branch, status, pinned, settled_at, unread, created_at, last_activity_at, queue_paused, data)
              SELECT 'done', project_id, 'Unread thread', branch, status, 1, 950, 1, 100, 900, 1, data FROM threads WHERE id = 't';
            INSERT INTO turns (id, thread_id, ordinal, status, started_at, ended_at, checkpoint, data)
              SELECT column1, 'done', column2, column3, column4, column5, 'unavailable',
                '{"config":{"agent":"claude","model":null,"effort":null,"mode":"supervised","plan":false},"usage":null}'
              FROM (VALUES ('u1', 1, 'interrupted', 300, 400), ('u2', 2, 'failed', 500, 800));
            INSERT INTO items (id, thread_id, turn_id, parent_id, ordinal, created_at, kind, live, body) VALUES
              ('q1', 'done', 'u1', NULL, 1, 300, 'user', 0, '{"type":"user","text":"a","attachments":[],"comments":[],"steered":false}'),
              ('a1', 'done', 'u1', NULL, 2, 310, 'assistant', 0, '{"type":"assistant","text":"b","streaming":false}'),
              ('q2', 'done', 'u2', NULL, 3, 500, 'user', 0, '{"type":"user","text":"c","attachments":[],"comments":[],"steered":false}'),
              ('r2', 'done', 'u2', NULL, 4, 510, 'reasoning', 0, '{"type":"reasoning","text":"d","streaming":false}'),
              ('s2', 'done', 'u2', NULL, 5, 520, 'user', 0, '{"type":"user","text":"e","attachments":[],"comments":[],"steered":true}'),
              ('c2', 'done', 'u2', NULL, 6, 530, 'tool', 0, '{"type":"tool","name":"Bash","kind":"command","title":"ls","status":"completed","ended_at":560}'),
              ('w2', 'done', 'u2', 'c2', 7, 540, 'user', 0, '{"type":"user","text":"f","attachments":[],"comments":[],"steered":false}'),
              ('k2', 'done', NULL, NULL, 8, 850, 'compacted', 0, '{"type":"compacted"}');
            "#,
        )
        .expect("rows");
    }

    #[tokio::test]
    async fn a_v1_file_gets_the_dates_the_interface_needs() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("v1.sqlite");
        write_v1_file(&path);
        let store = Store::open(&path).expect("open a v1 file");
        let thread = async |id: &str| {
            let thread = store.thread(&id.into()).await.expect("thread");
            thread.expect("exists")
        };

        let read = thread("t").await;
        assert_eq!(read.last_visited_at, Some(200));
        assert_eq!(read.last_user_message_at, Some(100));
        assert_eq!((read.turn_started_at, read.last_turn_outcome), (None, None));
        assert!(!read.is_unread() && read.auto_settle && !read.pinned);

        let unread = thread("done").await;
        assert_eq!(unread.last_visited_at, Some(799));
        assert_eq!(unread.last_user_message_at, Some(520));
        assert_eq!(unread.turn_started_at, Some(500));
        assert_eq!(unread.last_turn_ended_at, Some(800));
        assert_eq!(unread.last_turn_outcome, Some(TurnOutcome::Failed));
        assert!(unread.is_unread() && unread.pinned && unread.queue_paused);
        assert_eq!(unread.settled_at, Some(950));

        let (items, _) = store
            .items_before(&"done".into(), None, 20)
            .await
            .expect("items");
        let ends: Vec<_> = items.iter().map(|item| item.ended_at.unwrap()).collect();
        assert_eq!(ends, [300, 400, 500, 520, 520, 560, 540, 850]);
        let states: Vec<_> = items
            .iter()
            .filter_map(|item| match &item.body {
                ItemBody::User { state, .. } => Some(*state),
                _ => None,
            })
            .collect();
        let sent = MessageState::Sent;
        assert_eq!(states, [sent, sent, MessageState::Read, sent]);
        assert_eq!(store.turns(&"done".into()).await.expect("turns").len(), 2);
    }

    #[tokio::test]
    async fn devices_and_their_codes_survive_the_move_to_keys() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("v4.sqlite");
        {
            let mut conn = Connection::open(&path).expect("create");
            tune(&conn).expect("tune");
            schema::migrate(&mut conn, &schema::MIGRATIONS[..4]).expect("v4 schema");
            conn.execute_batch(
                "INSERT INTO devices VALUES (3, 'd', 'Phone', 'read_only', 1, 2, 'hash');
                 INSERT INTO pairings VALUES ('of-d', 'full', 100, 'd'), ('own', 'full', 100, NULL);",
            )
            .expect("rows");
        }
        let store = Store::open(&path).expect("open a v4 file");
        let token = |hash: &str| Credential::Token(hash.into());
        let device = store.device_by(token("hash"), 2).await.expect("read");
        let device = device.expect("still approved");
        assert_eq!(device.access, Access::ReadOnly);
        assert_eq!(device.client, ClientKind::Browser);
        // Made before codes had a key: they work in a browser only.
        assert_eq!(store.pairing_keys(1).await.expect("keys"), []);
        let mut new = device.clone();
        new.id = "new".into();
        let paired = store.pair("own", &new, token("n"), 1).await.expect("pair");
        assert!(paired.is_some());
        store.device_delete(&device.id).await.expect("delete");
        new.id = "late".into();
        let paired = store.pair("of-d", &new, token("l"), 1).await.expect("pair");
        assert_eq!(paired, None, "the reference still deletes the codes");
    }

    /// The model and the options of a saved configuration after the update.
    fn updated(place: &str, agent: &str, model: &str, options: &str) -> (Option<String>, String) {
        let mut conn = Connection::open_in_memory().expect("open");
        schema::migrate(&mut conn, &schema::MIGRATIONS[..9]).expect("v9 schema");
        let config =
            format!(r#"{{"agent":"{agent}","model":{model},"effort":"max","options":{options}}}"#);
        let own = if place == "kv" { &config } else { "null" };
        let settings = format!(
            r#"{{"default_config":{own},"agents":{{"work":{{"driver":"claude"}},"codex":{{"driver":"claude"}},"other":{{"driver":"acp"}}}}}}"#
        );
        conn.execute_batch(&format!(
            "INSERT INTO kv VALUES ('settings', '{settings}'), ('known_agents', '[]');
             INSERT INTO projects VALUES ('p', 'P', '/p', 1, 'main', 0, 0, 1, '{{\"default_config\":{config}}}');
             INSERT INTO threads (id, project_id, title, status, pinned, created_at, last_activity_at, queue_paused, data)
               VALUES ('t', 'p', 'T', 'idle', 0, 1, 1, 0, '{{\"config\":{config}}}');
             INSERT INTO schedules (id, data) VALUES ('s', '{{\"spec\":{{\"target\":{{\"type\":\"new_thread\",\"config\":{config}}}}}}}'),
               ('other', '{{\"spec\":{{\"target\":{{\"type\":\"thread\",\"thread_id\":\"t\"}}}}}}');"
        ))
        .expect("rows");
        schema::migrate(&mut conn, schema::MIGRATIONS).expect("update");
        let read = match place {
            "kv" => "SELECT value -> '$.default_config' FROM kv WHERE key = 'settings'",
            "projects" => "SELECT data -> '$.default_config' FROM projects",
            "threads" => "SELECT data -> '$.config' FROM threads",
            _ => "SELECT data -> '$.spec.target.config' FROM schedules WHERE id = 's'",
        };
        let read = format!(
            "SELECT c ->> '$.model', c -> '$.options', c ->> '$.effort' FROM (SELECT ({read}) AS c)"
        );
        conn.query_row(&read, [], |row| {
            assert_eq!(row.get::<_, String>(2)?, "max", "the rest stays");
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("configuration")
    }

    #[test]
    fn a_saved_choice_keeps_its_window() {
        let one = |model: &str| Some(model.to_owned());
        for place in ["threads", "projects", "schedules", "kv"] {
            for (model, options, expected, left) in [
                ("claude-opus-4-6", "{}", "claude-opus-4-6[1m]", "{}"),
                (
                    "claude-opus-4-6",
                    r#"{"context":"1m"}"#,
                    "claude-opus-4-6[1m]",
                    "{}",
                ),
                (
                    "claude-opus-4-6",
                    r#"{"context":"200k"}"#,
                    "claude-opus-4-6",
                    "{}",
                ),
                (
                    "Opus-4.6",
                    r#"{"fast":"on"}"#,
                    "claude-opus-4-6[1m]",
                    r#"{"fast":"on"}"#,
                ),
                (
                    "claude-sonnet-4-6",
                    r#"{"context":"1m"}"#,
                    "claude-sonnet-4-6[1m]",
                    "{}",
                ),
                (
                    "claude-sonnet-4-6",
                    r#"{"context":"200k"}"#,
                    "claude-sonnet-4-6",
                    "{}",
                ),
                ("claude-sonnet-4-6", "{}", "claude-sonnet-4-6", "{}"),
                (
                    "claude-opus-5-6",
                    r#"{"context":"1m"}"#,
                    "claude-opus-5-6",
                    "{}",
                ),
            ] {
                let quoted = format!("\"{model}\"");
                let found = updated(place, "claude", &quoted, options);
                assert_eq!(
                    found,
                    (one(expected), left.to_owned()),
                    "{place} {model} {options}"
                );
            }
        }
        let opus = r#""claude-opus-4-6""#;
        let found = |agent: &str, model: &str| updated("threads", agent, model, "{}").0;
        assert_eq!(found("work", opus), one("claude-opus-4-6[1m]"));
        // Not Claude Code: a built-in agent keeps its protocol whatever the settings say.
        for agent in ["other", "codex", "gone"] {
            assert_eq!(found(agent, opus), one("claude-opus-4-6"), "{agent}");
        }
        assert_eq!(found("claude", "null"), None);
    }

    #[test]
    fn the_connection_is_tuned() {
        let dir = tempfile::tempdir().expect("temp dir");
        let conn = connect(&dir.path().join("tuned.sqlite")).expect("open");
        let number = |pragma: &str| -> i64 {
            conn.query_row(&format!("PRAGMA {pragma}"), [], |r| r.get(0))
                .expect(pragma)
        };
        let journal: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .expect("journal_mode");
        assert_eq!(journal, "wal");
        assert_eq!(number("synchronous"), 1, "NORMAL");
        assert_eq!(number("foreign_keys"), 1);
        assert_eq!(number("busy_timeout"), 5_000);
        assert_eq!(number("temp_store"), 2, "memory");
        assert_eq!(number("journal_size_limit"), WAL_SIZE_LIMIT);
    }

    /// Opens `path` while another connection keeps it locked for longer than a statement
    /// would wait.
    fn open_while_locked(path: &Path, lock: &str) {
        let other = Connection::open(path).expect("other connection");
        other.execute_batch(lock).expect("lock");
        let holder = std::thread::spawn(move || {
            std::thread::sleep(BUSY_TIMEOUT + Duration::from_secs(1));
            other.execute_batch("COMMIT").expect("unlock");
        });
        connect(path).expect("opening waits for the other one");
        holder.join().expect("holder");
    }

    #[test]
    fn opening_waits_for_a_new_file_that_is_being_set_up() {
        let dir = tempfile::tempdir().expect("temp dir");
        // Not in WAL yet: the switch to it is what has to wait.
        open_while_locked(&dir.path().join("new.sqlite"), "BEGIN EXCLUSIVE");
    }

    #[test]
    fn opening_waits_for_a_long_update_of_the_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("old.sqlite");
        write_v1_file(&path);
        // Already in WAL: the update to the latest version is what has to wait.
        let conn = Connection::open(&path).expect("open");
        switch_to_wal(&conn).expect("wal");
        drop(conn);
        open_while_locked(&path, "BEGIN IMMEDIATE");
    }

    #[tokio::test]
    async fn a_v1_file_opens_with_its_data_intact_and_searchable() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("v1.sqlite");
        write_v1_file(&path);

        let store = Store::open(&path).expect("open a v1 file");
        let thread: ThreadId = "t".into();
        assert_eq!(
            store
                .thread(&thread)
                .await
                .expect("thread")
                .expect("exists")
                .title,
            "Legacy thread"
        );
        let (items, more) = store.items_before(&thread, None, 10).await.expect("items");
        assert_eq!((items.len(), more), (1, false));
        let hits = store.search("milk", 5).await.expect("search");
        assert_eq!(
            hits.len(),
            1,
            "the index built by the v1 triggers is readable"
        );
        assert_eq!(
            store
                .project_by_path("/old")
                .await
                .expect("project")
                .expect("exists")
                .name,
            "Old project"
        );

        drop(store);
        let conn = Connection::open(&path).expect("reopen");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("version");
        assert_eq!(
            version,
            schema::MIGRATIONS.len() as i64,
            "the file is at the latest version"
        );
    }

    #[test]
    fn a_file_from_the_future_is_refused_and_left_alone() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("future.sqlite");
        {
            let conn = Connection::open(&path).expect("create");
            conn.pragma_update(None, "user_version", 99)
                .expect("version");
        }
        let err = Store::open(&path).expect_err("too new");
        assert!(
            matches!(err, StoreError::TooNew { found: 99, supported } if supported >= 1),
            "{err}"
        );
        let conn = Connection::open(&path).expect("reopen");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("version");
        assert_eq!(version, 99);
        let tables: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))
            .expect("tables");
        assert_eq!(tables, 0, "nothing was created in it");
    }

    #[test]
    fn a_file_that_is_not_a_database_gives_a_clear_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("notes.sqlite");
        std::fs::write(
            &path,
            "this is just text, long enough to look like a header ".repeat(40),
        )
        .expect("write");
        let err = Store::open(&path).expect_err("not a database");
        assert!(err.to_string().contains("not a database"), "{err}");
    }

    #[test]
    fn a_folder_that_cannot_be_created_is_named_in_the_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("a-file");
        std::fs::write(&file, "x").expect("write");
        let err = Store::open(&file.join("inside").join("db.sqlite")).expect_err("no folder");
        let message = err.to_string();
        assert!(
            message.contains("cannot create the folder of") && message.contains("a-file"),
            "{message}"
        );
    }
}

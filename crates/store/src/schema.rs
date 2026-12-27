//! The schema and its migrations, versioned with `PRAGMA user_version`.
//!
//! Columns exist for whatever is filtered, joined or sorted on; the rest of an entity
//! sits in a JSON `data` column. Every `*_fts` table is an external-content index kept
//! current by triggers: it holds the tokens only and reads text back from its content
//! table. Message text is stored twice there (`items.body` for display, `items.search_text`
//! for the index), a copy the index would otherwise need anyway.

use crate::{Result, StoreError};
use rusqlite::{Connection, TransactionBehavior};

/// One script per schema version. Append, never edit a released one.
///
/// A script runs inside a transaction with foreign keys on, together with the version
/// bump. A script that rebuilds a table must therefore avoid `ON DELETE` actions
/// firing, e.g. by copying into a new table before dropping the old one.
pub(crate) const MIGRATIONS: &[&str] = &[V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12];

const V1: &str = r#"
CREATE TABLE projects (
    id             TEXT PRIMARY KEY,
    name           TEXT NOT NULL,
    path           TEXT NOT NULL UNIQUE,
    is_git         INTEGER NOT NULL,
    default_branch TEXT,
    missing        INTEGER NOT NULL,
    position       INTEGER NOT NULL,
    created_at     INTEGER NOT NULL,
    data           TEXT NOT NULL
);
CREATE INDEX projects_order ON projects (position, created_at, id);

-- `seq` is the rowid the search index refers to. A TEXT primary key would not do:
-- VACUUM may renumber the rowids of such tables and silently break external content.
CREATE TABLE threads (
    seq              INTEGER PRIMARY KEY,
    id               TEXT NOT NULL UNIQUE,
    project_id       TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    title            TEXT NOT NULL,
    branch           TEXT,
    status           TEXT NOT NULL,
    pinned           INTEGER NOT NULL,
    settled_at       INTEGER,
    archived_at      INTEGER,
    archived         INTEGER AS (archived_at IS NOT NULL) VIRTUAL,
    unread           INTEGER NOT NULL,
    created_at       INTEGER NOT NULL,
    last_activity_at INTEGER NOT NULL,
    queue_paused     INTEGER NOT NULL,
    data             TEXT NOT NULL
);
CREATE INDEX threads_recent ON threads (archived, last_activity_at DESC, id);
CREATE INDEX threads_project ON threads (project_id);
CREATE INDEX threads_busy ON threads (status) WHERE status NOT IN ('idle', 'failed');

CREATE TABLE sessions (
    thread_id TEXT PRIMARY KEY REFERENCES threads (id) ON DELETE CASCADE,
    agent     TEXT NOT NULL,
    native_id TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE turns (
    seq        INTEGER PRIMARY KEY,
    id         TEXT NOT NULL,
    thread_id  TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    ordinal    INTEGER NOT NULL,
    status     TEXT NOT NULL,
    error      TEXT,
    started_at INTEGER NOT NULL,
    ended_at   INTEGER,
    checkpoint TEXT NOT NULL,
    files      INTEGER,
    additions  INTEGER,
    deletions  INTEGER,
    data       TEXT NOT NULL,
    UNIQUE (thread_id, id),
    UNIQUE (thread_id, ordinal)
);
CREATE INDEX turns_running ON turns (thread_id) WHERE status = 'running';
CREATE INDEX turns_pending ON turns (thread_id) WHERE checkpoint = 'pending';

-- `live` marks a row still being written by an agent: streaming text, running tool.
-- `search_text` stays NULL while text streams, so a streaming save never touches the
-- search index; the row is indexed once, when it completes.
CREATE TABLE items (
    seq         INTEGER PRIMARY KEY,
    id          TEXT NOT NULL,
    thread_id   TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    turn_id     TEXT,
    parent_id   TEXT,
    ordinal     INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    kind        TEXT NOT NULL,
    live        INTEGER NOT NULL,
    search_text TEXT,
    body        TEXT NOT NULL,
    UNIQUE (thread_id, id),
    UNIQUE (thread_id, ordinal)
);
CREATE INDEX items_turn ON items (thread_id, turn_id) WHERE turn_id IS NOT NULL;
CREATE INDEX items_live ON items (seq) WHERE live = 1;
CREATE INDEX items_messages ON items (thread_id, ordinal) WHERE kind IN ('user', 'assistant');

CREATE TABLE requests (
    seq        INTEGER PRIMARY KEY,
    id         TEXT NOT NULL UNIQUE,
    thread_id  TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    turn_id    TEXT NOT NULL,
    item_id    TEXT,
    created_at INTEGER NOT NULL,
    body       TEXT NOT NULL
);
CREATE INDEX requests_thread ON requests (thread_id, seq);
CREATE INDEX requests_turn ON requests (thread_id, turn_id);

CREATE TABLE queue (
    seq        INTEGER PRIMARY KEY,
    id         TEXT NOT NULL,
    thread_id  TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    data       TEXT NOT NULL,
    UNIQUE (thread_id, id),
    UNIQUE (thread_id, position)
);

CREATE TABLE claims (
    thread_id TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    key       TEXT NOT NULL,
    at        INTEGER NOT NULL,
    PRIMARY KEY (thread_id, key)
) WITHOUT ROWID;
CREATE INDEX claims_age ON claims (at);

CREATE TABLE attachments (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    mime       TEXT NOT NULL,
    size       INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX attachments_age ON attachments (created_at);

-- Who uses an upload, so that pruning never scans message bodies.
CREATE TABLE item_attachments (
    item_seq      INTEGER NOT NULL REFERENCES items (seq) ON DELETE CASCADE,
    attachment_id TEXT NOT NULL,
    PRIMARY KEY (item_seq, attachment_id)
) WITHOUT ROWID;
CREATE INDEX item_attachments_by_attachment ON item_attachments (attachment_id);

CREATE TABLE queue_attachments (
    queue_seq     INTEGER NOT NULL REFERENCES queue (seq) ON DELETE CASCADE,
    attachment_id TEXT NOT NULL,
    PRIMARY KEY (queue_seq, attachment_id)
) WITHOUT ROWID;
CREATE INDEX queue_attachments_by_attachment ON queue_attachments (attachment_id);

CREATE TABLE kv (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE schedules (
    seq  INTEGER PRIMARY KEY,
    id   TEXT NOT NULL UNIQUE,
    data TEXT NOT NULL
);

CREATE TABLE pairings (
    code_hash  TEXT PRIMARY KEY,
    access     TEXT NOT NULL,
    expires_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX pairings_expiry ON pairings (expires_at);

CREATE TABLE devices (
    seq          INTEGER PRIMARY KEY,
    id           TEXT NOT NULL UNIQUE,
    name         TEXT NOT NULL,
    access       TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE
);

CREATE TABLE usage (
    at          INTEGER NOT NULL,
    agent       TEXT NOT NULL,
    model       TEXT NOT NULL,
    input       INTEGER NOT NULL,
    output      INTEGER NOT NULL,
    cache_read  INTEGER NOT NULL,
    cache_write INTEGER NOT NULL,
    cost_usd    REAL
);
CREATE INDEX usage_at ON usage (at);

CREATE TABLE limits (
    seq        INTEGER PRIMARY KEY,
    agent      TEXT NOT NULL,
    label      TEXT NOT NULL,
    used       REAL NOT NULL,
    resets_at  INTEGER,
    updated_at INTEGER NOT NULL,
    UNIQUE (agent, label)
);

CREATE VIRTUAL TABLE items_fts USING fts5(
    search_text, content = 'items', content_rowid = 'seq',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE threads_fts USING fts5(
    title, branch, content = 'threads', content_rowid = 'seq',
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER items_fts_insert AFTER INSERT ON items
WHEN new.search_text IS NOT NULL BEGIN
    INSERT INTO items_fts (rowid, search_text) VALUES (new.seq, new.search_text);
END;
CREATE TRIGGER items_fts_delete AFTER DELETE ON items
WHEN old.search_text IS NOT NULL BEGIN
    INSERT INTO items_fts (items_fts, rowid, search_text) VALUES ('delete', old.seq, old.search_text);
END;
CREATE TRIGGER items_fts_update AFTER UPDATE OF search_text ON items
WHEN old.search_text IS NOT new.search_text BEGIN
    INSERT INTO items_fts (items_fts, rowid, search_text)
        SELECT 'delete', old.seq, old.search_text WHERE old.search_text IS NOT NULL;
    INSERT INTO items_fts (rowid, search_text)
        SELECT new.seq, new.search_text WHERE new.search_text IS NOT NULL;
END;

CREATE TRIGGER threads_fts_insert AFTER INSERT ON threads BEGIN
    INSERT INTO threads_fts (rowid, title, branch) VALUES (new.seq, new.title, new.branch);
END;
CREATE TRIGGER threads_fts_delete AFTER DELETE ON threads BEGIN
    INSERT INTO threads_fts (threads_fts, rowid, title, branch)
        VALUES ('delete', old.seq, old.title, old.branch);
END;
CREATE TRIGGER threads_fts_update AFTER UPDATE OF title, branch ON threads
WHEN old.title IS NOT new.title OR old.branch IS NOT new.branch BEGIN
    INSERT INTO threads_fts (threads_fts, rowid, title, branch)
        VALUES ('delete', old.seq, old.title, old.branch);
    INSERT INTO threads_fts (rowid, title, branch) VALUES (new.seq, new.title, new.branch);
END;
"#;

/// Dates and states the interface labels, sorts and snoozes threads with, the end of every
/// row, and how far a message sent into a running turn got.
const V2: &str = r#"
ALTER TABLE items ADD COLUMN ended_at INTEGER;
-- The end of older text was not kept: the next row of the turn, or the turn's end, is close.
UPDATE items SET ended_at = CASE
    WHEN live = 1 THEN NULL
    WHEN kind = 'tool' THEN COALESCE(json_extract(body, '$.ended_at'), created_at)
    WHEN kind IN ('assistant', 'reasoning') THEN MAX(created_at, COALESCE(
        (SELECT CASE WHEN n.turn_id IS items.turn_id THEN n.created_at END FROM items n
          WHERE n.thread_id = items.thread_id AND n.ordinal > items.ordinal
          ORDER BY n.ordinal LIMIT 1),
        (SELECT t.ended_at FROM turns t
          WHERE t.thread_id = items.thread_id AND t.id = items.turn_id),
        created_at))
    ELSE created_at
END;

UPDATE items SET body = json_set(json_remove(body, '$.steered'), '$.state',
    CASE json_extract(body, '$.steered') WHEN 1 THEN 'read' ELSE 'sent' END)
WHERE kind = 'user';

-- A thread that was unread was last seen before its latest turn ended.
WITH latest AS (
    SELECT thread_id, status, started_at, ended_at, MAX(ordinal) FROM turns GROUP BY thread_id
), finished AS (
    SELECT thread_id, status, ended_at, MAX(ordinal) FROM turns
    WHERE ended_at IS NOT NULL AND status <> 'running' GROUP BY thread_id
), written AS (
    SELECT thread_id, MAX(created_at) AS at FROM items
    WHERE kind = 'user' AND parent_id IS NULL GROUP BY thread_id
), known AS (
    SELECT th.id, json_object(
        'last_visited_at', CASE th.unread
            WHEN 0 THEN MAX(th.last_activity_at, COALESCE(finished.ended_at, 0))
            ELSE finished.ended_at - 1 END,
        'last_user_message_at', written.at,
        'turn_started_at', latest.started_at,
        'last_turn_ended_at', finished.ended_at,
        'last_turn_outcome', finished.status) AS extra
    FROM threads th
    LEFT JOIN latest ON latest.thread_id = th.id
    LEFT JOIN finished ON finished.thread_id = th.id
    LEFT JOIN written ON written.thread_id = th.id
)
UPDATE threads SET data = json_set(data, '$.extra', json(known.extra))
FROM known WHERE known.id = threads.id;
ALTER TABLE threads DROP COLUMN unread;
"#;

/// A pairing code goes with the device that made it, NULL for this machine itself.
const V3: &str = r#"
ALTER TABLE pairings ADD COLUMN created_by TEXT REFERENCES devices (id) ON DELETE CASCADE;
"#;

/// The thread whose agent made a schedule and the mode it had, NULL for a person's.
const V4: &str = r#"
ALTER TABLE schedules ADD COLUMN maker TEXT;
"#;

/// Devices that hold a key instead of a token, and who approved each one. A code also has the
/// key that both ends of its handshake need, NULL for one made before.
///
/// `pairings` is moved first: dropping a table it refers to would delete the codes of devices.
const V5: &str = r#"
CREATE TABLE new_devices (
    seq          INTEGER PRIMARY KEY,
    id           TEXT NOT NULL UNIQUE,
    name         TEXT NOT NULL,
    access       TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    client_kind  TEXT NOT NULL,
    -- Not a reference: it still tells what a device approved after that one is gone.
    approved_by  TEXT,
    token_hash   TEXT UNIQUE,
    public_key   BLOB UNIQUE,
    CHECK ((token_hash IS NULL) <> (public_key IS NULL))
);
INSERT INTO new_devices (seq, id, name, access, created_at, last_seen_at, client_kind, token_hash)
    SELECT seq, id, name, access, created_at, last_seen_at, 'browser', token_hash FROM devices;

CREATE TABLE new_pairings (
    code_hash  TEXT PRIMARY KEY,
    access     TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    created_by TEXT REFERENCES new_devices (id) ON DELETE CASCADE,
    psk        BLOB
) WITHOUT ROWID;
INSERT INTO new_pairings (code_hash, access, expires_at, created_by)
    SELECT code_hash, access, expires_at, created_by FROM pairings;

DROP TABLE pairings;
DROP TABLE devices;
ALTER TABLE new_devices RENAME TO devices;
ALTER TABLE new_pairings RENAME TO pairings;
CREATE INDEX pairings_expiry ON pairings (expires_at);
CREATE INDEX pairings_maker ON pairings (created_by);
"#;

/// The Connect server that this machine is linked to, one row at most.
const V6: &str = r#"
CREATE TABLE connect (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    url     TEXT NOT NULL,
    account TEXT NOT NULL
);
"#;

/// How the Connect server calls this machine, and what its browsers may do here. The rule stays
/// when the machine is unlinked, for the next link.
const V7: &str = r#"
ALTER TABLE connect ADD COLUMN machine TEXT NOT NULL DEFAULT '';
CREATE TABLE connect_rule (
    id       INTEGER PRIMARY KEY CHECK (id = 1),
    browsers TEXT NOT NULL
);
"#;

/// Sessions that agents keep on disk. A deleted thread forgets its import, so that the session
/// can be imported again.
const V8: &str = r#"
CREATE TABLE session_files (
    path     TEXT PRIMARY KEY,
    size     INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    data     TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE imports (
    thread_id TEXT PRIMARY KEY REFERENCES threads (id) ON DELETE CASCADE,
    agent     TEXT NOT NULL,
    native_id TEXT NOT NULL,
    last_turn INTEGER NOT NULL,
    seen_at   INTEGER NOT NULL,
    UNIQUE (agent, native_id)
) WITHOUT ROWID;
"#;

/// Native conversations that began here, which stay known after their thread left them.
const V9: &str = r#"
CREATE TABLE own_sessions (native_id TEXT PRIMARY KEY) WITHOUT ROWID;
INSERT OR IGNORE INTO own_sessions SELECT native_id FROM sessions
    WHERE native_id NOT IN (SELECT native_id FROM imports);
"#;

/// Where a table keeps the configuration of a turn: its name, the column and the path.
macro_rules! name_the_window {
    ($table:literal, $data:literal, $config:literal) => {
        concat!(
            "UPDATE ",
            $table,
            " SET ",
            $data,
            " = json_remove(json_set(",
            $data,
            ", '",
            $config,
            ".model', CASE
                WHEN lower(",
            $data,
            " ->> '",
            $config,
            ".model') IN (SELECT name FROM opus)
                    AND coalesce(",
            $data,
            " ->> '",
            $config,
            ".options.context', '') <> '200k'
                    THEN 'claude-opus-4-6[1m]'
                WHEN lower(",
            $data,
            " ->> '",
            $config,
            ".model') IN (SELECT name FROM sonnet)
                    AND ",
            $data,
            " ->> '",
            $config,
            ".options.context' = '1m'
                    THEN 'claude-sonnet-4-6[1m]'
                ELSE ",
            $data,
            " ->> '",
            $config,
            ".model'
            END), '",
            $config,
            ".options.context')
            WHERE ",
            $data,
            " ->> '",
            $config,
            ".agent' IN (SELECT id FROM claude)
                AND (",
            $data,
            " ->> '",
            $config,
            ".options.context' IS NOT NULL
                    OR lower(",
            $data,
            " ->> '",
            $config,
            ".model') IN (SELECT name FROM opus));
            "
        )
    };
}

/// The size of the context window was an option, with 1M as the default of Opus 4.6. Now it is
/// part of the model, as Claude Code writes it.
const V10: &str = concat!(
    "
CREATE TEMP TABLE claude AS
    SELECT 'claude' AS id UNION
    SELECT own.key FROM kv, json_each(kv.value, '$.agents') AS own
        WHERE kv.key = 'settings' AND own.value ->> '$.driver' = 'claude'
            AND own.key NOT IN ('codex', 'opencode', 'gemini');
CREATE TEMP TABLE opus (name);
INSERT INTO opus VALUES ('claude-opus-4-6'), ('claude-opus-4.6'), ('opus-4.6'),
    ('claude-opus-4-6-20251117');
CREATE TEMP TABLE sonnet (name);
INSERT INTO sonnet VALUES ('claude-sonnet-4-6'), ('claude-sonnet-4.6'), ('sonnet-4.6'),
    ('claude-sonnet-4-6-20251117');
",
    name_the_window!("threads", "data", "$.config"),
    name_the_window!("projects", "data", "$.default_config"),
    name_the_window!("schedules", "data", "$.spec.target.config"),
    name_the_window!("kv", "value", "$.default_config"),
    "
DROP TABLE temp.claude;
DROP TABLE temp.opus;
DROP TABLE temp.sonnet;
"
);

/// Who worked in a thread: runs and members, by the row of the call that started them.
/// `position` is the number of a member in its run, -1 for a run and for a subagent called
/// alone. `file` is where the agent writes down what a member does.
const V11: &str = r#"
CREATE TABLE crew (
    thread_id TEXT NOT NULL,
    item_id   TEXT NOT NULL,
    position  INTEGER NOT NULL,
    run       INTEGER NOT NULL,
    open      INTEGER NOT NULL,
    file      TEXT,
    data      TEXT,
    PRIMARY KEY (thread_id, item_id, position),
    FOREIGN KEY (thread_id, item_id) REFERENCES items (thread_id, id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX crew_open ON crew (thread_id) WHERE open = 1;
CREATE INDEX items_inside ON items (thread_id, parent_id) WHERE parent_id IS NOT NULL;
INSERT INTO crew (thread_id, item_id, position, run, open)
    SELECT thread_id, id, -1, 0, 0 FROM items
        WHERE kind = 'tool' AND json_type(body, '$.agent') = 'object';
"#;

/// Usage read from the files of the agents, one row per request. `recorded` holds the times
/// that turns of RustyCrew already account for; `ours` marks the requests made in them.
/// Imported turns have no usage, so their times are not among them.
const V12: &str = r#"
CREATE TABLE counted (
    key         TEXT PRIMARY KEY,
    at          INTEGER NOT NULL,
    agent       TEXT NOT NULL,
    model       TEXT NOT NULL,
    session     TEXT NOT NULL,
    input       INTEGER NOT NULL,
    output      INTEGER NOT NULL,
    cache_read  INTEGER NOT NULL,
    cache_write INTEGER NOT NULL,
    cost_usd    REAL,
    turns       INTEGER NOT NULL,
    ours        INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX counted_at ON counted (at) WHERE ours = 0;
CREATE INDEX counted_session ON counted (session, at);

CREATE TABLE counted_files (
    path     TEXT PRIMARY KEY,
    size     INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    cursor   TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE recorded (session TEXT NOT NULL, since INTEGER NOT NULL, until INTEGER NOT NULL);
CREATE INDEX recorded_session ON recorded (session, since);
INSERT INTO recorded
    SELECT s.native_id, t.started_at, t.ended_at FROM turns t JOIN sessions s USING (thread_id)
    WHERE t.ended_at IS NOT NULL AND t.data ->> '$.usage' IS NOT NULL;
-- Conversations that began here and whose turns are gone: all of them until now was recorded.
INSERT INTO recorded
    SELECT native_id, 0, CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM own_sessions
    WHERE native_id NOT IN (SELECT session FROM recorded)
        AND native_id NOT IN (SELECT native_id FROM sessions);
"#;

/// Brings the database to the last version of `steps`.
///
/// Another process may open the same file at the same time, so the version is read
/// again once the write lock is held.
pub(crate) fn migrate(conn: &mut Connection, steps: &[&str]) -> Result<()> {
    let supported = steps.len() as i64;
    if version(conn)? == supported {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found = version(&tx)?;
    if found > supported {
        return Err(StoreError::TooNew { found, supported });
    }
    for (index, script) in steps.iter().enumerate() {
        if index as i64 >= found {
            tx.execute_batch(script)?;
        }
    }
    tx.pragma_update(None, "user_version", supported)?;
    tx.commit()?;
    Ok(())
}

fn version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        Connection::open_in_memory().expect("in-memory database")
    }

    fn user_version(conn: &Connection) -> i64 {
        version(conn).expect("user_version")
    }

    #[test]
    fn a_fresh_database_gets_every_step() {
        let mut conn = memory();
        migrate(&mut conn, &["CREATE TABLE a (x)", "CREATE TABLE b (y)"]).expect("migrate");
        assert_eq!(user_version(&conn), 2);
        conn.execute("INSERT INTO b VALUES (1)", [])
            .expect("table b exists");
    }

    #[test]
    fn an_old_database_only_gets_the_new_steps() {
        let mut conn = memory();
        migrate(&mut conn, &["CREATE TABLE a (x)"]).expect("v1");
        conn.execute("INSERT INTO a VALUES (7)", [])
            .expect("insert");
        migrate(
            &mut conn,
            &[
                "CREATE TABLE a (x)",
                "ALTER TABLE a ADD COLUMN y DEFAULT 'new'",
            ],
        )
        .expect("v2");
        let row: (i64, String) = conn
            .query_row("SELECT x, y FROM a", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .expect("row");
        assert_eq!(row, (7, "new".into()));
        assert_eq!(user_version(&conn), 2);
    }

    #[test]
    fn a_failing_step_changes_nothing() {
        let mut conn = memory();
        migrate(&mut conn, &["CREATE TABLE a (x)"]).expect("v1");
        let steps = [
            "CREATE TABLE a (x)",
            "CREATE TABLE b (y); SELECT nope FROM missing;",
        ];
        assert!(migrate(&mut conn, &steps).is_err());
        assert_eq!(user_version(&conn), 1);
        assert!(
            conn.execute("INSERT INTO b VALUES (1)", []).is_err(),
            "b was rolled back"
        );
    }

    #[test]
    fn a_newer_database_is_refused() {
        let mut conn = memory();
        conn.pragma_update(None, "user_version", 9).expect("set");
        let err = migrate(&mut conn, &["CREATE TABLE a (x)"]).expect_err("too new");
        assert!(
            matches!(
                err,
                StoreError::TooNew {
                    found: 9,
                    supported: 1
                }
            ),
            "{err}"
        );
        assert!(err.to_string().contains("newer RustyCrew"));
    }
}

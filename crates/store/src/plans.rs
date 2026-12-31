//! The statements behind the hot paths must be answered by an index, never by a scan
//! or a sort. Each test runs `EXPLAIN QUERY PLAN` on the very text the store executes,
//! against a database with enough rows for the planner to have a choice.

use crate::{crew, items, keys, open, recovery, search, threads, turns, usage};
use rusqlite::{Connection, Params};

const THREADS: i64 = 20;
const ITEMS_PER_THREAD: i64 = 50;

fn database() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = open::connect(&dir.path().join("plans.sqlite")).expect("open");
    conn.execute_batch("BEGIN").expect("begin");
    conn.execute_batch("INSERT INTO projects VALUES ('p', 'P', '/p', 1, NULL, 0, 0, 0, '{}');")
        .expect("project");
    for t in 0..THREADS {
        conn.execute(
            "INSERT INTO threads (id, project_id, title, status, pinned, created_at, \
             last_activity_at, queue_paused, data) VALUES (?1, 'p', 'title', ?2, 0, 0, ?3, 0, '{}')",
            rusqlite::params![format!("t{t}"), if t % 5 == 0 { "running" } else { "idle" }, t],
        )
        .expect("thread");
        for n in 0..ITEMS_PER_THREAD {
            conn.execute(
                "INSERT INTO items (id, thread_id, ordinal, created_at, kind, live, search_text, body) \
                 VALUES (?1, ?2, ?3, 0, ?4, 0, ?5, '{}')",
                rusqlite::params![
                    format!("i{t}-{n}"),
                    format!("t{t}"),
                    n,
                    if n % 3 == 0 { "user" } else { "tool" },
                    format!("text {n}")
                ],
            )
            .expect("item");
        }
    }
    conn.execute_batch("COMMIT; ANALYZE").expect("analyze");
    (dir, conn)
}

/// The plan of `sql`, one line per step.
fn plan(conn: &Connection, sql: &str, args: impl Params) -> String {
    let mut stmt = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .expect("explain");
    let rows = stmt
        .query_map(args, |row| row.get::<_, String>(3))
        .expect("plan rows");
    rows.map(|r| r.expect("plan row"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_indexed(plan: &str, index: &str) {
    assert!(plan.contains(index), "expected {index} in:\n{plan}");
    assert!(!plan.contains("TEMP B-TREE"), "a sort in:\n{plan}");
    assert!(
        !plan
            .lines()
            .any(|l| l.trim_start().starts_with("SCAN") && !l.contains("INDEX")),
        "a table scan in:\n{plan}"
    );
}

#[test]
fn items_before_walks_the_ordinal_index_backwards() {
    let (_dir, conn) = database();
    for before in [i64::MAX, 25] {
        let plan = plan(&conn, items::BEFORE, rusqlite::params!["t3", before, 21]);
        assert_indexed(
            &plan,
            "USING INDEX sqlite_autoindex_items_2 (thread_id=? AND ordinal<?)",
        );
    }
}

#[test]
fn the_crew_of_a_thread_is_found_by_index() {
    let (_dir, conn) = database();
    let list = plan(&conn, crew::LIST, ["t3"]);
    assert_indexed(&list, "SEARCH c USING PRIMARY KEY (thread_id=?)");
    assert_indexed(&list, "SEARCH i USING INDEX sqlite_autoindex_items_1");
    assert_indexed(&plan(&conn, crew::OPEN, []), "INDEX crew_open");
    let work = plan(&conn, crew::WORK, ["t3", "i3-1"]);
    assert!(
        work.contains("INDEX items_inside (thread_id=? AND parent_id=?)"),
        "{work}"
    );
    assert!(!work.contains("SCAN items"), "{work}");
}

#[test]
fn messages_use_the_partial_index() {
    let (_dir, conn) = database();
    let plan = plan(&conn, items::MESSAGES, ["t3"]);
    assert_indexed(&plan, "items_messages");
}

#[test]
fn the_last_ordinal_is_one_index_probe() {
    let (_dir, conn) = database();
    let plan = plan(&conn, items::LAST_ORDINAL, ["t3"]);
    assert_indexed(&plan, "sqlite_autoindex_items_2");
}

#[test]
fn a_streaming_save_finds_its_row_by_id() {
    let (_dir, conn) = database();
    let args = rusqlite::params![
        0,
        "x",
        "{}",
        5,
        "t3",
        "i3-1",
        1,
        0,
        "user",
        None::<String>,
        None::<String>
    ];
    let plan = plan(&conn, items::REWRITE, args);
    assert_indexed(
        &plan,
        "SEARCH items USING INDEX sqlite_autoindex_items_2 (thread_id=? AND ordinal=?)",
    );
}

#[test]
fn the_sidebar_list_is_one_ordered_index_scan() {
    let (_dir, conn) = database();
    for archived in [false, true] {
        let plan = plan(&conn, threads::LIST, [archived]);
        assert_indexed(&plan, "threads_recent (archived=?)");
    }
}

#[test]
fn turns_of_a_thread_come_from_the_ordinal_index() {
    let (_dir, conn) = database();
    let sql = format!(
        "SELECT {} FROM turns WHERE thread_id = ?1 ORDER BY ordinal",
        turns::COLUMNS
    );
    assert_indexed(&plan(&conn, &sql, ["t3"]), "sqlite_autoindex_turns_2");
}

#[test]
fn recovery_finds_its_candidates_through_partial_indexes() {
    let (_dir, conn) = database();
    assert_indexed(&plan(&conn, recovery::RUNNING_THREADS, []), "turns_running");
    assert_indexed(
        &plan(&conn, recovery::INTERRUPT_TURNS, [0]),
        "turns_running",
    );
    assert_indexed(
        &plan(&conn, recovery::DROP_PENDING_CHECKPOINTS, []),
        "turns_pending",
    );
    assert_indexed(&plan(&conn, recovery::LIVE_ITEMS, []), "items_live");
    let sign = plan(&conn, recovery::LAST_SIGN, ["t3", "u"]);
    assert!(
        sign.contains("items_turn (thread_id=? AND turn_id=?)")
            && sign.contains("sqlite_autoindex_items_2 (thread_id=?)")
            && !sign.contains("SCAN items"),
        "{sign}"
    );
    let unread = plan(&conn, recovery::UNREAD_MESSAGES, []);
    assert!(
        unread.contains("turns_running") && unread.contains("items_turn"),
        "{unread}"
    );
    assert_indexed(&plan(&conn, recovery::IDLE_THREADS, []), "threads_busy");
    let pause = plan(&conn, recovery::PAUSE_QUEUES, []);
    assert!(pause.contains("sqlite_autoindex_queue"), "{pause}");
}

#[test]
fn expiring_keys_pairings_and_usage_use_their_time_indexes() {
    let (_dir, conn) = database();
    assert_indexed(&plan(&conn, keys::FORGET_OLD, [0]), "claims_age");
    assert_indexed(
        &plan(&conn, "DELETE FROM pairings WHERE expires_at <= ?1", [0]),
        "pairings_expiry",
    );
    let by_day = plan(&conn, usage::BY_DAY, [0, 0]);
    assert!(by_day.contains("usage_at"), "{by_day}");
    assert!(by_day.contains("counted_at"), "{by_day}");
}

#[test]
fn search_goes_through_the_full_text_index() {
    let (_dir, conn) = database();
    let hits = plan(&conn, search::MESSAGE_HITS, ["\"text\"", "10"]);
    assert!(hits.contains("VIRTUAL TABLE INDEX"), "{hits}");
    let titles = plan(&conn, search::TITLE_HITS, ["\"title\"", "10"]);
    assert!(titles.contains("VIRTUAL TABLE INDEX"), "{titles}");
}

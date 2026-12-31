//! One row that cannot be read must not hide the others, nor be lost.

mod common;

use common::*;
use rustycrew_proto::*;
use rustycrew_store::Store;

/// Not JSON, JSON of something else, and a value of the wrong type.
const DAMAGE: [&str; 4] = ["'{'", "'{}'", "''", "CAST(x'ff00' AS TEXT)"];

fn damage(fx: &Fixture, table: &str, column: &str, value: &str, row: &str) {
    let sql = format!("UPDATE {table} SET {column} = {value} WHERE {row}");
    assert_eq!(raw(&fx.path()).execute(&sql, []).unwrap(), 1, "{sql}");
}

/// The bytes of a column.
fn bytes(fx: &Fixture, table: &str, column: &str, row: &str) -> Vec<u8> {
    let sql = format!("SELECT CAST({column} AS BLOB) FROM {table} WHERE {row}");
    raw(&fx.path())
        .query_row(&sql, [], |row| row.get(0))
        .unwrap()
}

fn queued(id: &str) -> QueuedMessage {
    QueuedMessage {
        id: id.into(),
        text: id.into(),
        attachments: vec![],
        comments: vec![],
        fresh: false,
        created_at: 1,
    }
}

/// Threads `a`, `b` and `c`, each in a turn with streaming text, an unread message, and one
/// message in the queue.
async fn busy() -> Fixture {
    let fx = fixture();
    let s = &fx.store;
    s.project_save(&project("p", "/work/p")).await.unwrap();
    for id in ["a", "b", "c"] {
        let mut busy = thread(id, "p");
        busy.status = ThreadStatus::Running;
        s.thread_save(&busy).await.unwrap();
        let mut last = turn(id, "u", 1);
        (last.status, last.ended_at) = (TurnStatus::Running, None);
        s.turn_save(&last).await.unwrap();
        let mut unread = user("unread", Some("u"), 2, "unread");
        let ItemBody::User { state, .. } = &mut unread.body else {
            unreachable!()
        };
        *state = MessageState::Pending;
        let rows = vec![assistant("text", Some("u"), 1, "words", true), unread];
        s.items_save(&id.into(), rows).await.unwrap();
        s.queue_set(&id.into(), vec![queued("later")])
            .await
            .unwrap();
    }
    fx
}

async fn names(store: &Store, thread: &str) -> Vec<String> {
    let queue = store.queue(&thread.into()).await.unwrap();
    queue.iter().map(|message| message.id.to_string()).collect()
}

/// Everything about this thread was closed.
async fn is_at_rest(store: &Store, id: &str) {
    let id = id.into();
    let thread = store.thread(&id).await.unwrap().unwrap();
    assert_eq!(thread.status, ThreadStatus::Idle);
    assert!(thread.auto_resume.is_some_and(|plan| plan.restart));
    let turns = store.turns(&id).await.unwrap();
    assert_eq!(turns[0].status, TurnStatus::Interrupted);
    let (items, _) = store.items_before(&id, None, 9).await.unwrap();
    assert!(items.iter().all(|item| !item.body.is_open()), "{items:?}");
    assert_eq!(names(store, id.as_str()).await, ["unread", "later"]);
}

#[tokio::test]
async fn a_damaged_thread_neither_stops_the_start_nor_hides_the_others() {
    for value in DAMAGE {
        let fx = busy().await;
        damage(&fx, "threads", "data", value, "id = 'b'");
        let before = bytes(&fx, "threads", "data", "id = 'b'");
        // Twice: it is still there at the next start.
        for _ in 0..2 {
            let recovery = fx.store.recover(9_000).await.unwrap();
            assert!(recovery.interrupted.len() <= 3);
            let listed = fx.store.threads(false).await.unwrap();
            let listed: Vec<_> = listed.iter().map(|thread| thread.id.as_str()).collect();
            assert_eq!(listed, ["a", "c"], "{value}");
            is_at_rest(&fx.store, "a").await;
            is_at_rest(&fx.store, "c").await;
            assert_eq!(bytes(&fx, "threads", "data", "id = 'b'"), before);
        }
        // Asked for by name, it is an error and not a thread that never was.
        assert!(fx.store.thread(&"b".into()).await.is_err());
        assert!(fx.store.threads_strict().await.is_err());
    }
}

#[tokio::test]
async fn a_status_of_a_newer_version_hides_only_its_thread() {
    let fx = busy().await;
    damage(&fx, "threads", "status", "'sleeping'", "id = 'b'");
    assert_eq!(fx.store.threads(false).await.unwrap().len(), 2);
    fx.store.recover(9_000).await.unwrap();
    is_at_rest(&fx.store, "a").await;
}

#[tokio::test]
async fn a_damaged_item_is_passed_over_and_kept() {
    for value in DAMAGE {
        for item in ["text", "unread"] {
            let fx = busy().await;
            let row = format!("thread_id = 'b' AND id = '{item}'");
            damage(&fx, "items", "body", value, &row);
            let before = bytes(&fx, "items", "body", &row);
            for _ in 0..2 {
                fx.store.recover(9_000).await.unwrap();
                is_at_rest(&fx.store, "a").await;
                is_at_rest(&fx.store, "c").await;
                let thread = fx.store.thread(&"b".into()).await.unwrap().unwrap();
                assert_eq!(thread.status, ThreadStatus::Idle);
                let (items, older) = fx.store.items_before(&"b".into(), None, 1).await.unwrap();
                assert_eq!((items.len(), older), (usize::from(item == "text"), true));
                assert_eq!(bytes(&fx, "items", "body", &row), before, "{value}");
            }
        }
    }
}

#[tokio::test]
async fn a_damaged_message_survives_every_change_of_the_queue() {
    for value in DAMAGE {
        let fx = busy().await;
        let id = "b".into();
        let store = &fx.store;
        let three = ["one", "two", "three"].map(queued).to_vec();
        store.queue_set(&id, three).await.unwrap();
        let row = "thread_id = 'b' AND id = 'two'";
        damage(&fx, "queue", "data", value, row);
        let before = bytes(&fx, "queue", "data", row);
        assert_eq!(names(store, "b").await, ["one", "three"]);
        store.recover(9_000).await.unwrap();
        assert_eq!(names(store, "b").await, ["unread", "one", "three"]);
        for left in [vec![queued("three"), queued("one")], vec![]] {
            store.queue_set(&id, left.clone()).await.unwrap();
            assert_eq!(store.queue(&id).await.unwrap(), left);
            assert_eq!(bytes(&fx, "queue", "data", row), before, "{value}");
        }
    }
}

#[tokio::test]
async fn a_damaged_turn_still_counts() {
    let fx = with_thread().await;
    let id = "t".into();
    assert_eq!(fx.store.last_turn_ordinal(&id).await.unwrap(), 0);
    for (name, at) in [("u1", 1), ("u2", 2)] {
        fx.store.turn_save(&turn("t", name, at)).await.unwrap();
    }
    damage(&fx, "turns", "data", "'{'", "id = 'u2'");
    assert_eq!(fx.store.turns(&id).await.unwrap().len(), 1);
    assert_eq!(fx.store.last_turn_ordinal(&id).await.unwrap(), 2);
}

#[tokio::test]
async fn a_damaged_agent_or_project_is_passed_over() {
    let fx = busy().await;
    let mut agent = CrewMember::new(
        CrewId {
            row: "text".into(),
            index: None,
        },
        "Look around",
        1,
    );
    agent.state = CrewState::Running;
    let crew = Crew::new(vec![], vec![agent]);
    fx.store.crew_save(&"b".into(), &crew, &[]).await.unwrap();
    damage(&fx, "crew", "data", "'{'", "thread_id = 'b'");
    fx.store.recover(9_000).await.unwrap();
    is_at_rest(&fx.store, "a").await;
    assert!(fx.store.crew(&"b".into()).await.unwrap().is_empty());
    assert_eq!(bytes(&fx, "crew", "data", "thread_id = 'b'"), b"{".to_vec());

    let other = project("q", "/work/q");
    fx.store.project_save(&other).await.unwrap();
    damage(&fx, "projects", "data", "'{'", "id = 'p'");
    assert_eq!(fx.store.projects().await.unwrap(), [other]);
}

/// A database that fails is not a row that cannot be read.
#[tokio::test]
async fn a_missing_table_is_still_an_error() {
    let fx = busy().await;
    let conn = raw(&fx.path());
    conn.execute_batch("PRAGMA foreign_keys = OFF; ALTER TABLE threads RENAME TO gone;")
        .unwrap();
    assert!(fx.store.threads(false).await.is_err());
    assert!(fx.store.recover(9_000).await.is_err());
}

#[tokio::test]
async fn a_turn_is_cut_off_at_its_last_sign_and_not_at_its_beginning() {
    const HOUR: Millis = 60 * 60_000;
    let began = 1_000 * HOUR;
    let now = began + 40 * HOUR;
    /// When the row was made and ended, and the turn it belongs to.
    type Row = (Millis, Option<Millis>, Option<&'static str>);
    let cases: [(Option<Row>, Millis); 6] = [
        (None, began),
        (
            Some((began + 30 * HOUR, None, Some("u"))),
            began + 30 * HOUR,
        ),
        (
            Some((began + HOUR, Some(began + 31 * HOUR), Some("u"))),
            began + 31 * HOUR,
        ),
        // Written after the turn, by what it left running.
        (Some((began + 32 * HOUR, None, None)), began + 32 * HOUR),
        // Never earlier than what the thread knows, and never in the future.
        (Some((began - HOUR, None, Some("u"))), began),
        (Some((now + HOUR, None, Some("u"))), now),
    ];
    for (row, expected) in cases {
        let fx = fixture();
        let s = &fx.store;
        s.project_save(&project("p", "/work/p")).await.unwrap();
        let mut busy = thread("t", "p");
        (busy.status, busy.last_activity_at) = (ThreadStatus::Running, began);
        s.thread_save(&busy).await.unwrap();
        let mut last = turn("t", "u", 1);
        (last.status, last.started_at, last.ended_at) = (TurnStatus::Running, began, None);
        s.turn_save(&last).await.unwrap();
        if let Some((created_at, ended_at, turn)) = row {
            let item = Item {
                created_at,
                ended_at,
                ..assistant("i", turn, 1, "words", false)
            };
            s.items_save(&"t".into(), vec![item]).await.unwrap();
        }
        s.recover(now).await.unwrap();
        let thread = s.thread(&"t".into()).await.unwrap().unwrap();
        assert_eq!(thread.auto_resume.unwrap().at, Some(expected), "{row:?}");
    }
}

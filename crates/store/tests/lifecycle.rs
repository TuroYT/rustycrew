mod common;

use common::*;
use rustycrew_proto::*;
use rustycrew_store::Store;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777
}

fn sibling(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn assert_send_sync_clone<T: Send + Sync + Clone + 'static>() {}

#[test]
fn the_handle_can_be_shared_between_tasks() {
    assert_send_sync_clone::<Store>();
}

#[tokio::test]
async fn the_database_and_its_wal_files_are_private() {
    let fx = with_thread().await;
    let path = fx.path();
    fx.store
        .items_save(&"t".into(), vec![user("i", None, 1, "x")])
        .await
        .unwrap();
    assert_eq!(mode(&path), 0o600);
    for suffix in ["-wal", "-shm"] {
        let side = sibling(&path, suffix);
        assert!(side.exists(), "{suffix} exists while the store is open");
        assert_eq!(mode(&side), 0o600, "{suffix}");
    }
}

#[tokio::test]
async fn an_existing_open_file_is_made_private() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    drop(Store::open(&path).unwrap());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(mode(&path), 0o600);
    store.project_save(&project("p", "/p")).await.unwrap();
}

#[tokio::test]
async fn missing_folders_are_created_private_and_existing_ones_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let nested = dir.path().join("a").join("b");
    let store = Store::open(&nested.join("db.sqlite")).unwrap();
    assert_eq!(mode(&dir.path().join("a")), 0o700);
    assert_eq!(mode(&nested), 0o700);
    assert_eq!(
        mode(dir.path()),
        0o755,
        "a folder that existed is not touched"
    );
    assert!(store.projects().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_pragmas_are_set() {
    let fx = fixture();
    let conn = raw(&fx.path());
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal", "WAL is stored in the file");
    drop(fx.store.projects().await.unwrap());
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert!(version >= 1);
}

#[tokio::test]
async fn dropping_the_last_handle_checkpoints_the_wal() {
    let fx = with_thread().await;
    let path = fx.path();
    let items: Vec<_> = (1..=300)
        .map(|n| user(&format!("i{n}"), None, n, &"lorem ipsum ".repeat(50)))
        .collect();
    fx.store.items_save(&"t".into(), items).await.unwrap();
    let wal = sibling(&path, "-wal");
    assert!(
        std::fs::metadata(&wal).unwrap().len() > 0,
        "the wal holds the writes while open"
    );

    let clone = fx.store.clone();
    let Fixture { dir: _dir, store } = fx;
    drop(store);
    assert_eq!(
        clone.last_ordinal(&"t".into()).await.unwrap(),
        300,
        "a clone keeps the thread alive"
    );
    assert!(
        std::fs::metadata(&wal).unwrap().len() > 0,
        "no checkpoint while a handle remains"
    );
    drop(clone);

    let left = std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
    assert_eq!(left, 0, "the last drop checkpointed and removed the wal");
    let conn = raw(&path);
    let count: i64 = conn
        .query_row("SELECT count(*) FROM items", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 300, "everything is in the main file");
}

#[tokio::test]
async fn data_survives_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let store = Store::open(&path).unwrap();
    store.project_save(&project("p", "/p")).await.unwrap();
    store.thread_save(&thread("t", "p")).await.unwrap();
    store
        .items_save(
            &"t".into(),
            vec![assistant("a", None, 1, "persisted words", false)],
        )
        .await
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.threads(false).await.unwrap().len(), 1);
    assert_eq!(store.search("persisted", 5).await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_tasks_use_one_store_at_once() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let mut tasks = Vec::new();
    for n in 1..=60i64 {
        let store = fx.store.clone();
        let t = t.clone();
        tasks.push(tokio::spawn(async move {
            store
                .items_save(
                    &t,
                    vec![user(&format!("i{n}"), None, n, &format!("word{n}"))],
                )
                .await
                .unwrap();
            store.items_before(&t, None, 5).await.unwrap();
            store
                .claim_key(&t, &format!("k{}", n % 10), n)
                .await
                .unwrap()
        }));
    }
    let mut claimed = 0;
    for task in tasks {
        claimed += usize::from(task.await.unwrap());
    }
    assert_eq!(
        claimed, 10,
        "each of ten keys was claimed by exactly one task"
    );
    let (items, _) = fx.store.items_before(&t, None, 100).await.unwrap();
    assert_eq!(items.len(), 60);
    assert!(items.windows(2).all(|w| w[0].ordinal < w[1].ordinal));
    assert_eq!(fx.store.search("word42", 3).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_call_that_stops_waiting_still_completes() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    // Another connection holds the write lock, so the save cannot finish while we wait.
    let blocker = raw(&fx.path());
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    let save = fx.store.items_save(&t, vec![user("i", None, 1, "x")]);
    let waited = tokio::time::timeout(std::time::Duration::from_millis(200), save).await;
    assert!(waited.is_err(), "the save was still waiting for its answer");
    blocker.execute_batch("COMMIT").unwrap();
    // Jobs run in order, so this one is answered after the abandoned save.
    assert_eq!(fx.store.last_ordinal(&t).await.unwrap(), 1);
    let (items, _) = fx.store.items_before(&t, None, 5).await.unwrap();
    assert_eq!(ids(&items), ["i"]);
}

#[test]
fn two_stores_may_open_the_same_file_at_once() {
    // The race is on the very first open of a file, so it takes many new files to meet it.
    for _ in 0..25 {
        open_one_new_file_four_times();
    }
}

fn open_one_new_file_four_times() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let opened: Vec<Store> = (0..4)
        .map(|_| {
            let path = path.clone();
            std::thread::spawn(move || Store::open(&path).expect("open"))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect();
    runtime.block_on(async {
        for (n, store) in opened.iter().enumerate() {
            store
                .project_save(&project(&format!("p{n}"), &format!("/p{n}")))
                .await
                .unwrap();
        }
        assert_eq!(
            opened[0].projects().await.unwrap().len(),
            4,
            "each writer saw the others' rows"
        );
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_stores_writing_to_one_file_wait_for_each_other_instead_of_failing() {
    let fx = fixture();
    let second = Store::open(&fx.path()).unwrap();
    fx.store
        .device_add(
            &Device {
                id: "d".into(),
                name: "Phone".into(),
                access: Access::Full,
                created_at: 1,
                last_seen_at: 1,
                current: false,
            },
            "token",
        )
        .await
        .unwrap();
    let mut tasks = Vec::new();
    for store in [fx.store.clone(), second.clone(), fx.store.clone(), second] {
        tasks.push(tokio::spawn(async move {
            for n in 0..100 {
                // Reads, then writes: the shape that fails at once on a stale snapshot.
                store.device_by_token("token", 10 + n).await.unwrap();
                store.pairing_take("nothing", n).await.unwrap();
            }
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    let device = fx.store.device_by_token("token", 0).await.unwrap().unwrap();
    assert_eq!(device.last_seen_at, 109);
}

#[tokio::test]
async fn a_large_message_round_trips_and_text_is_never_cut() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let text = "héllo wörld 🎉 ".repeat(40_000);
    fx.store
        .items_save(&t, vec![assistant("a", None, 1, &text, false)])
        .await
        .unwrap();
    let messages = fx.store.messages(&t).await.unwrap();
    match &messages[0].body {
        ItemBody::Assistant { text: back, .. } => assert_eq!(back, &text),
        other => panic!("{other:?}"),
    }
    let hits = fx.store.search("wörld", 3).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert!(
        hits[0].snippet.chars().count() < 400,
        "a snippet is a few words, not the message"
    );
    assert!(hits[0].snippet.contains("wörld"));
}

#[tokio::test]
async fn streaming_saves_stay_cheap() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let mut text = String::new();
    let started = std::time::Instant::now();
    for n in 0..2_000 {
        text.push_str("streamed words ");
        fx.store
            .items_save(&t, vec![assistant("a", None, 1, &text, n < 1_999)])
            .await
            .unwrap();
    }
    let elapsed = started.elapsed();
    let conn = raw(&fx.path());
    let indexed: i64 = conn
        .query_row("SELECT count(*) FROM items_fts_docsize", [], |r| r.get(0))
        .unwrap();
    assert_eq!(indexed, 1, "one document in the index after 2000 saves");
    // Wall time depends on the machine, so it is reported, not asserted.
    println!(
        "2000 streaming saves of up to {} bytes: {elapsed:?}",
        text.len()
    );
}

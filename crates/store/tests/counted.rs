//! What past conversations used, beside what was recorded here.

mod common;

use common::with_thread;
use rustycrew_proto::*;
use rustycrew_store::{CountedFile, CountedRequest, NativeSession};

fn request(key: &str, at: Millis, session: &str, output: u64) -> CountedRequest {
    CountedRequest {
        key: key.into(),
        at,
        model: "claude-invented".into(),
        session: session.into(),
        usage: TokenUsage {
            output,
            ..TokenUsage::default()
        },
        turn: true,
    }
}

fn file(path: &str) -> CountedFile {
    CountedFile {
        path: path.into(),
        size: 1,
        modified: 2,
        cursor: "{}".into(),
    }
}

/// 2026-12-20 23:30 UTC.
const LATE: Millis = 1_797_809_400_000;

#[tokio::test]
async fn a_request_counts_once_and_on_the_day_of_the_person() {
    let fx = with_thread().await;
    let store = &fx.store;
    let claude: AgentId = "claude".into();
    let first = vec![request("m1", LATE, "a", 5), request("m2", LATE, "a", 1)];
    store
        .counted_save(&claude, first, file("/a"))
        .await
        .unwrap();
    // The same message in a copy, written whole there.
    let copy = vec![request("m1", LATE, "b", 90), request("m1", LATE, "b", 2)];
    store.counted_save(&claude, copy, file("/b")).await.unwrap();
    let rows = store.usage(0, 0).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].day.as_str(), rows[0].turns), ("2026-12-20", 2));
    assert_eq!(rows[0].usage.output, 91);
    assert!(rows[0].unpriced);
    assert_eq!(store.usage(0, 60).await.unwrap()[0].day, "2026-12-21");
    assert_eq!(
        store.usage_by_hour(LATE, 60).await.unwrap()[0].day,
        "2026-12-21T00"
    );
    assert!(store.usage(LATE + 1, 0).await.unwrap().is_empty());
    let files = store.counted_files().await.unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files["/a"], file("/a"));
}

#[tokio::test]
async fn what_was_recorded_here_is_not_counted_again() {
    let fx = with_thread().await;
    let store = &fx.store;
    let claude: AgentId = "claude".into();
    let thread: ThreadId = "t".into();
    let session = NativeSession {
        agent: claude.clone(),
        native_id: "own".into(),
    };
    store.session_set(&thread, Some(session)).await.unwrap();
    let output = async || {
        let rows = store.usage(0, 0).await.unwrap();
        rows.iter().map(|row| row.usage.output).sum::<u64>()
    };
    // Read while the first turn runs: counted until the turn is recorded.
    let running = vec![request("m1", LATE, "own", 1)];
    store
        .counted_save(&claude, running, file("/o"))
        .await
        .unwrap();
    assert_eq!(
        output().await,
        1,
        "a turn that never reports is counted from its file"
    );

    let usage = TokenUsage {
        output: 10,
        ..TokenUsage::default()
    };
    store
        .usage_add(LATE + 5_000, &claude, "opus", &usage)
        .await
        .unwrap();
    store
        .usage_recorded(&thread, LATE, LATE + 5_000)
        .await
        .unwrap();
    // A subagent of it, a fork that copied it, and what was said later in a terminal.
    let later = vec![
        request("m2", LATE + 6_000, "own", 100),
        request("m1", LATE, "fork", 1),
        request("m3", LATE + 60_000, "own", 7),
        request("m4", LATE, "elsewhere", 1_000),
    ];
    store
        .counted_save(&claude, later, file("/p"))
        .await
        .unwrap();
    assert_eq!(output().await, 10 + 7 + 1_000);

    // Read before the turn was recorded, and marked when it was.
    let early = vec![request("m5", LATE + 90_000, "own", 3)];
    store
        .counted_save(&claude, early, file("/q"))
        .await
        .unwrap();
    assert_eq!(output().await, 1_020);
    store
        .usage_recorded(&thread, LATE + 80_000, LATE + 95_000)
        .await
        .unwrap();
    assert_eq!(output().await, 1_017);
    // The thread goes; its usage and what it covers stay.
    store.thread_delete(&thread).await.unwrap();
    assert_eq!(output().await, 1_017);
}

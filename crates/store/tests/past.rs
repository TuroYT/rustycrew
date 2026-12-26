mod common;

use common::*;
use rustycrew_store::{Import, KnownFile, NativeSession};

fn file(path: &str, size: i64) -> KnownFile {
    KnownFile {
        path: path.into(),
        size,
        modified: 7,
        data: "{}".into(),
    }
}

#[tokio::test]
async fn files_are_replaced_and_forgotten() {
    let fx = fixture();
    let store = &fx.store;
    store.session_files_save(vec![], vec![]).await.unwrap();
    assert!(store.session_files().await.unwrap().is_empty());
    let both = vec![file("/a", 1), file("/é", 2)];
    store.session_files_save(both, vec![]).await.unwrap();
    store
        .session_files_save(vec![file("/a", 3)], vec!["/é".into(), "/never".into()])
        .await
        .unwrap();
    assert_eq!(store.session_files().await.unwrap(), [file("/a", 3)]);
}

#[tokio::test]
async fn a_session_is_imported_once_until_its_thread_is_deleted() {
    let fx = with_thread().await;
    let store = &fx.store;
    let import = |thread: &str, seen_at| Import {
        thread_id: thread.into(),
        agent: "claude".into(),
        native_id: "s1".into(),
        last_turn: 2,
        seen_at,
    };
    store.import_save(&import("t", 1)).await.unwrap();
    store.import_save(&import("t", 9)).await.unwrap();
    assert_eq!(
        store.import(&"t".into()).await.unwrap(),
        Some(import("t", 9))
    );
    store.thread_save(&thread("u", "p")).await.unwrap();
    assert!(store.import_save(&import("u", 1)).await.is_err());
    store.thread_delete(&"t".into()).await.unwrap();
    assert!(store.imports().await.unwrap().is_empty());
    store.import_save(&import("u", 1)).await.unwrap();
}

#[tokio::test]
async fn native_conversations_of_all_threads() {
    let fx = with_thread().await;
    assert!(fx.store.sessions().await.unwrap().is_empty());
    let session = NativeSession {
        agent: "claude".into(),
        native_id: "s1".into(),
    };
    let thread = "t".into();
    let saved = fx.store.session_set(&thread, Some(session.clone()));
    saved.await.unwrap();
    assert_eq!(fx.store.sessions().await.unwrap(), [(thread, session)]);
}

#[tokio::test]
async fn what_began_here_stays_known_and_an_import_did_not() {
    let fx = with_thread().await;
    let store = &fx.store;
    let thread = "t".into();
    let session = |id: &str| {
        Some(NativeSession {
            agent: "claude".into(),
            native_id: id.into(),
        })
    };
    for next in [session("own"), session("next"), session("own"), None] {
        store.session_set(&thread, next).await.unwrap();
    }
    let import = Import {
        thread_id: "t".into(),
        agent: "claude".into(),
        native_id: "past".into(),
        last_turn: 1,
        seen_at: 1,
    };
    store.import_save(&import).await.unwrap();
    store.session_set(&thread, session("past")).await.unwrap();
    store.thread_delete(&thread).await.unwrap();
    let known = store.own_sessions().await.unwrap();
    assert_eq!(known, ["own", "next"].map(String::from).into());
}

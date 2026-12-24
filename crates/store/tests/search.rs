mod common;

use common::*;
use rustycrew_proto::rpc::{MessageHit, MessageRole};
use rustycrew_proto::*;
use rustycrew_store::SearchHit;

async fn corpus() -> Fixture {
    let fx = fixture();
    let s = &fx.store;
    s.project_save(&project("p", "/work/p")).await.unwrap();
    s.project_save(&project("q", "/work/q")).await.unwrap();
    for (id, title, project) in [
        ("auth", "Fix the login flow", "p"),
        ("db", "Migrate the database", "p"),
        ("ui", "Polish buttons", "q"),
    ] {
        let mut t = thread(id, project);
        t.title = title.into();
        s.thread_save(&t).await.unwrap();
    }
    s.items_save(
        &"auth".into(),
        vec![
            user("a1", None, 1, "The session cookie expires too early"),
            assistant(
                "a2",
                None,
                2,
                "I raised the cookie lifetime to thirty days.\nThen I added a test.",
                false,
            ),
        ],
    )
    .await
    .unwrap();
    s.items_save(
        &"db".into(),
        vec![
            user("d1", None, 1, "Add an index on the cookie table"),
            assistant("d2", None, 2, "Added the index and ran EXPLAIN", false),
        ],
    )
    .await
    .unwrap();
    s.items_save(
        &"ui".into(),
        vec![user("u1", None, 1, "Crème brûlée café menu")],
    )
    .await
    .unwrap();
    fx
}

fn found(hits: &[SearchHit]) -> Vec<&str> {
    hits.iter().map(|h| h.thread_id.as_str()).collect()
}

#[tokio::test]
async fn a_message_hit_says_where_it_is() {
    let fx = corpus().await;
    for (query, item, ordinal, role) in [
        ("expires", "a1", 1, MessageRole::User),
        ("lifetime", "a2", 2, MessageRole::Assistant),
    ] {
        let hits = fx.store.search(query, 5).await.unwrap();
        let hit = MessageHit {
            item_id: item.into(),
            ordinal,
            role,
            created_at: 4_000 + ordinal,
        };
        assert_eq!(hits[0].message.as_ref(), Some(&hit), "{query}");
    }
}

#[tokio::test]
async fn one_hit_per_thread_with_a_snippet() {
    let fx = corpus().await;
    let hits = fx.store.search("cookie", 10).await.unwrap();
    let mut ids = found(&hits);
    ids.sort_unstable();
    assert_eq!(
        ids,
        ["auth", "db"],
        "auth has two matching messages and one hit"
    );
    for hit in &hits {
        assert!(hit.snippet.to_lowercase().contains("cookie"), "{hit:?}");
        assert!(!hit.snippet.contains('\n'));
    }
    let auth = hits
        .iter()
        .find(|h| h.thread_id.as_str() == "auth")
        .unwrap();
    assert_eq!(auth.title, "Fix the login flow");
    assert_eq!(auth.project_id.as_str(), "p");
}

#[tokio::test]
async fn every_word_must_match_in_any_case() {
    let fx = corpus().await;
    assert_eq!(
        found(&fx.store.search("COOKIE index", 10).await.unwrap()),
        ["db"]
    );
    assert_eq!(
        found(&fx.store.search("cookie lifetime", 10).await.unwrap()),
        ["auth"]
    );
    assert!(
        fx.store
            .search("cookie lifetime nowhere", 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        fx.store.search("cooki", 10).await.unwrap().is_empty(),
        "words match whole"
    );
}

#[tokio::test]
async fn quotes_make_a_phrase() {
    let fx = corpus().await;
    assert_eq!(
        found(&fx.store.search("\"cookie lifetime\"", 10).await.unwrap()),
        ["auth"]
    );
    assert!(
        fx.store
            .search("\"lifetime cookie\"", 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        found(&fx.store.search("\"cookie lifetime", 10).await.unwrap()),
        ["auth"],
        "an open quote is closed for you"
    );
}

#[tokio::test]
async fn titles_match_and_come_first_without_a_snippet() {
    let fx = corpus().await;
    let mut t = thread("cook", "p");
    t.title = "Cookie banner".into();
    fx.store.thread_save(&t).await.unwrap();
    let hits = fx.store.search("cookie", 10).await.unwrap();
    assert_eq!(hits[0].thread_id.as_str(), "cook");
    assert_eq!(hits[0].snippet, "");
    assert_eq!(hits[0].message, None);
    assert_eq!(hits.len(), 3);

    let by_title = fx.store.search("login", 10).await.unwrap();
    assert_eq!(
        (found(&by_title), by_title[0].snippet.as_str()),
        (vec!["auth"], "")
    );
}

#[tokio::test]
async fn a_thread_found_by_title_and_text_appears_once() {
    let fx = corpus().await;
    let hits = fx.store.search("login", 10).await.unwrap();
    assert_eq!(hits.len(), 1);
    fx.store
        .items_save(
            &"auth".into(),
            vec![user("a3", None, 3, "the login page is slow")],
        )
        .await
        .unwrap();
    assert_eq!(fx.store.search("login", 10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn branches_are_searched() {
    let fx = corpus().await;
    let mut t = thread("auth", "p");
    t.title = "Fix the login flow".into();
    t.workspace.branch = Some("crew/session-hardening".into());
    fx.store.thread_save(&t).await.unwrap();
    assert_eq!(
        found(&fx.store.search("hardening", 10).await.unwrap()),
        ["auth"]
    );
    t.workspace.branch = Some("crew/other".into());
    fx.store.thread_save(&t).await.unwrap();
    assert!(
        fx.store.search("hardening", 10).await.unwrap().is_empty(),
        "the old branch left the index"
    );
    assert_eq!(
        found(&fx.store.search("other", 10).await.unwrap()),
        ["auth"]
    );
}

#[tokio::test]
async fn accents_and_unicode_fold() {
    let fx = corpus().await;
    assert_eq!(
        found(&fx.store.search("creme brulee cafe", 10).await.unwrap()),
        ["ui"]
    );
    assert_eq!(found(&fx.store.search("CRÈME", 10).await.unwrap()), ["ui"]);
}

#[tokio::test]
async fn hostile_input_is_never_a_syntax_error() {
    let fx = corpus().await;
    for query in [
        "",
        " ",
        "\"",
        "\"\"",
        "\"\"\"",
        "AND",
        "OR",
        "NOT",
        "NEAR(",
        "NEAR(a b, 2)",
        "title:login",
        "{title}: x",
        "cookie*",
        "^cookie",
        "cookie -index",
        "(",
        ")",
        "'",
        "\\",
        "%",
        "--",
        "/*",
        "a OR",
        "*",
        "\u{0}",
        "cookie\u{0}index",
        "🎉",
        "\"cookie\" OR \"index\"",
        "col:",
        "-",
        "+",
    ] {
        fx.store
            .search(query, 10)
            .await
            .unwrap_or_else(|e| panic!("{query:?}: {e}"));
    }
    assert_eq!(
        found(&fx.store.search("cookie -index", 10).await.unwrap()),
        ["db"],
        "punctuation is not an operator"
    );
}

#[tokio::test]
async fn limits() {
    let fx = corpus().await;
    assert!(fx.store.search("cookie", 0).await.unwrap().is_empty());
    assert_eq!(fx.store.search("cookie", 1).await.unwrap().len(), 1);
    assert_eq!(fx.store.search("cookie", 2).await.unwrap().len(), 2);
    assert_eq!(fx.store.search("cookie", u32::MAX).await.unwrap().len(), 2);
}

#[tokio::test]
async fn limit_is_exact_when_titles_and_texts_overlap() {
    let fx = fixture();
    fx.store.project_save(&project("p", "/w")).await.unwrap();
    for n in 0..6 {
        let mut t = thread(&format!("t{n}"), "p");
        t.title = "alpha".into();
        fx.store.thread_save(&t).await.unwrap();
        fx.store
            .items_save(&t.id, vec![user("m", None, 1, "alpha again")])
            .await
            .unwrap();
    }
    for limit in 1..=8u32 {
        let hits = fx.store.search("alpha", limit).await.unwrap();
        let mut ids = found(&hits);
        let len = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(len, ids.len(), "no thread twice");
        assert_eq!(len, (limit as usize).min(6), "limit {limit}");
    }
}

#[tokio::test]
async fn archived_threads_are_hidden_and_come_back() {
    let fx = corpus().await;
    let mut t = fx.store.thread(&"db".into()).await.unwrap().unwrap();
    t.archived_at = Some(5);
    fx.store.thread_save(&t).await.unwrap();
    assert_eq!(
        found(&fx.store.search("cookie", 10).await.unwrap()),
        ["auth"]
    );
    assert!(fx.store.search("database", 10).await.unwrap().is_empty());
    t.archived_at = None;
    fx.store.thread_save(&t).await.unwrap();
    assert_eq!(fx.store.search("cookie", 10).await.unwrap().len(), 2);
    assert_eq!(
        found(&fx.store.search("database", 10).await.unwrap()),
        ["db"]
    );
}

#[tokio::test]
async fn the_index_follows_edits_renames_and_deletes() {
    let fx = corpus().await;
    let s = &fx.store;
    s.items_save(
        &"auth".into(),
        vec![user("a1", None, 1, "The session token expires too early")],
    )
    .await
    .unwrap();
    let hits = s.search("cookie", 10).await.unwrap();
    assert!(
        found(&hits).contains(&"auth"),
        "the lifetime message still says cookie"
    );
    s.items_save(
        &"auth".into(),
        vec![assistant(
            "a2",
            None,
            2,
            "I raised the lifetime to thirty days.",
            false,
        )],
    )
    .await
    .unwrap();
    assert_eq!(
        found(&s.search("cookie", 10).await.unwrap()),
        ["db"],
        "both cookie messages were edited"
    );
    assert_eq!(found(&s.search("token", 10).await.unwrap()), ["auth"]);

    let mut t = s.thread(&"ui".into()).await.unwrap().unwrap();
    t.title = "Polish dialogs".into();
    s.thread_save(&t).await.unwrap();
    assert!(s.search("buttons", 10).await.unwrap().is_empty());
    assert_eq!(found(&s.search("dialogs", 10).await.unwrap()), ["ui"]);

    s.items_save(&"ui".into(), vec![user("u1", None, 1, "   ")])
        .await
        .unwrap();
    assert!(
        s.search("creme", 10).await.unwrap().is_empty(),
        "a blank text leaves the index"
    );
    s.thread_delete(&"db".into()).await.unwrap();
    assert!(s.search("database", 10).await.unwrap().is_empty());
    assert!(s.search("explain", 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn streaming_text_is_indexed_when_it_completes() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let s = &fx.store;
    for text in ["The", "The quick", "The quick brown fox"] {
        s.items_save(&t, vec![assistant("a", None, 1, text, true)])
            .await
            .unwrap();
        assert!(
            s.search("quick", 5).await.unwrap().is_empty(),
            "{text}: not indexed while streaming"
        );
    }
    s.items_save(
        &t,
        vec![assistant("a", None, 1, "The quick brown fox", false)],
    )
    .await
    .unwrap();
    assert_eq!(s.search("quick fox", 5).await.unwrap().len(), 1);
    s.items_save(
        &t,
        vec![assistant("a", None, 1, "The quick brown fox jumps", true)],
    )
    .await
    .unwrap();
    assert!(
        s.search("quick", 5).await.unwrap().is_empty(),
        "streaming again takes it out"
    );
}

#[tokio::test]
async fn the_index_stays_consistent_with_its_content() {
    let fx = corpus().await;
    let s = &fx.store;
    s.items_save(
        &"auth".into(),
        vec![assistant("a2", None, 2, "changed text", false)],
    )
    .await
    .unwrap();
    s.turn_save(&turn("auth", "u1", 1)).await.unwrap();
    s.items_save(&"auth".into(), vec![user("a9", Some("u1"), 9, "gone soon")])
        .await
        .unwrap();
    s.truncate(&"auth".into(), 1, 9).await.unwrap();
    s.thread_delete(&"ui".into()).await.unwrap();
    let mut t = s.thread(&"db".into()).await.unwrap().unwrap();
    t.title = "renamed".into();
    s.thread_save(&t).await.unwrap();

    // A project holding two threads: deleting it cascades through threads to items.
    s.project_save(&project("r", "/work/r")).await.unwrap();
    for id in ["r1", "r2"] {
        s.thread_save(&thread(id, "r")).await.unwrap();
        s.items_save(&id.into(), vec![user("m", None, 1, "doomed words")])
            .await
            .unwrap();
    }
    s.project_delete(&"r".into()).await.unwrap();

    // Recovery closes streaming text, which indexes it.
    s.items_save(
        &"db".into(),
        vec![assistant("s", None, 5, "recovered words", true)],
    )
    .await
    .unwrap();
    s.recover(1).await.unwrap();

    // Copies are indexed under their own rows.
    s.turn_save(&turn("db", "u1", 1)).await.unwrap();
    s.items_save(&"db".into(), vec![user("c", Some("u1"), 6, "copied words")])
        .await
        .unwrap();
    s.thread_save(&thread("fork", "p")).await.unwrap();
    s.copy_history(&"db".into(), &"fork".into(), 1)
        .await
        .unwrap();
    assert!(s.search("doomed", 5).await.unwrap().is_empty());
    // The fork also holds the recovered note, which sits before the copied turn.
    assert_eq!(s.search("recovered", 5).await.unwrap().len(), 2);
    assert_eq!(s.search("copied", 5).await.unwrap().len(), 2);

    let conn = raw(&fx.path());
    for table in ["items_fts", "threads_fts"] {
        conn.execute(
            &format!("INSERT INTO {table} ({table}, rank) VALUES ('integrity-check', 1)"),
            [],
        )
        .unwrap_or_else(|e| panic!("{table} disagrees with its content: {e}"));
    }
}

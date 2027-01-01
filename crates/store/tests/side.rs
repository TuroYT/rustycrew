//! Side conversations in the store.

mod common;

use common::*;
use rustycrew_proto::*;

#[tokio::test]
async fn a_search_does_not_find_side_conversations() {
    let fx = fixture();
    let s = &fx.store;
    s.project_save(&project("p", "/work/p")).await.unwrap();
    for (id, kind) in [
        ("main", None),
        ("fork", Some(OriginKind::Fork)),
        ("side", Some(OriginKind::Side)),
    ] {
        let mut t = thread(id, "p");
        t.title = "cookie".into();
        t.origin = kind.map(|kind| ThreadOrigin {
            kind,
            thread_id: Some("main".into()),
        });
        s.thread_save(&t).await.unwrap();
        let said = vec![user(&format!("{id}-1"), None, 1, "lifetime")];
        s.items_save(&id.into(), said).await.unwrap();
        assert_eq!(s.thread(&id.into()).await.unwrap(), Some(t));
    }
    for query in ["cookie", "lifetime"] {
        let hits = s.search(query, 5).await.unwrap();
        let mut found: Vec<&str> = hits.iter().map(|hit| hit.thread_id.as_str()).collect();
        found.sort_unstable();
        assert_eq!(found, ["fork", "main"], "{query}");
    }
}

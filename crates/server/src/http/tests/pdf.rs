//! `GET /api/threads/{id}/pdf`, over a real port.

use super::*;
use crate::pdf::tests::sample;

/// A thread `t` whose workspace is the returned folder.
async fn workspace(server: &TestServer) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let work = rustycrew_platform::path::canonicalize(dir.path()).unwrap();
    std::fs::write(work.join("é a.pdf"), sample(2)).unwrap();
    std::fs::write(work.join("page.pdf"), "<script>alert(1)</script>").unwrap();
    let project = server.project(&work).await;
    let workspace = Workspace {
        kind: WorkspaceKind::Local,
        path: work.to_str().unwrap().into(),
        branch: None,
        base_branch: None,
        borrowed: false,
    };
    let config = Settings::default().default_config;
    let thread = Thread::new("t".into(), project.id, "T", config, workspace, 0);
    server.app.store.thread_save(&thread).await.unwrap();
    dir
}

const PDF: &str = "GET /api/threads/t/pdf?path=%C3%A9%20a.pdf";

#[tokio::test]
async fn pages_come_as_pictures_and_the_file_as_a_download() {
    let server = TestServer::start().await;
    let _dir = workspace(&server).await;
    assert_eq!(server.send(PDF, &[], b"").await.status, 401);
    let watcher = server.cookie(Access::ReadOnly).await;
    let answer = server.send(PDF, &[("Cookie", &watcher)], b"").await;
    assert_eq!(answer.status, 403);

    let cookie = server.cookie(Access::Full).await;
    let cookie = [("Cookie", cookie.as_str())];
    let page = server
        .send(&format!("{PDF}&page=2&width=300"), &cookie, b"")
        .await;
    assert_eq!(page.status, 200);
    assert_eq!(page.header("content-type"), Some("image/png"));
    assert_eq!(page.header("x-content-type-options"), Some("nosniff"));
    assert!(page.body.starts_with(b"\x89PNG"));

    let saved = server.send(PDF, &cookie, b"").await;
    assert_eq!(saved.status, 200);
    assert!(saved.body == sample(2));
    assert_eq!(
        saved.header("content-type"),
        Some("application/octet-stream")
    );
    assert!(
        saved
            .header("content-disposition")
            .unwrap()
            .starts_with("attachment; filename*=UTF-8''%C3%A9%20a.pdf")
    );

    for (path, status) in [
        ("%C3%A9%20a.pdf&page=3", 404),
        ("%C3%A9%20a.pdf&page=0", 404),
        ("page.pdf&page=1", 400),
        ("page.pdf", 400),
        ("..%2Fa.pdf", 400),
        ("gone.pdf", 404),
    ] {
        let line = format!("GET /api/threads/t/pdf?path={path}");
        let answer = server.send(&line, &cookie, b"").await;
        assert_eq!(answer.status, status, "{path}");
    }
}

//! `GET /api/threads/{id}/media`, over a real port and over `/peer`.

use super::*;
use rustycrew_platform::testing::link_file;

/// The start of an MP4, then 4000 bytes that tell their place.
fn video() -> Vec<u8> {
    let mut bytes = b"\0\0\0\x18ftypisom\0\0\x02\0isommp41".to_vec();
    bytes.extend((0..4000_u32).map(|n| n as u8));
    bytes
}

/// A thread `t` whose workspace is `work` inside the returned folder, with a file beside it.
async fn workspace(server: &TestServer) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let base = rustycrew_platform::path::canonicalize(dir.path()).unwrap();
    let work = base.join("work");
    std::fs::create_dir_all(work.join("out")).unwrap();
    std::fs::write(work.join("out/é a.mp4"), video()).unwrap();
    std::fs::write(work.join("page.mp4"), "<html><script>alert(1)</script>").unwrap();
    std::fs::write(work.join("draw.svg"), "<svg onload=\"alert(1)\"/>").unwrap();
    std::fs::write(work.join("empty.mp4"), "").unwrap();
    std::fs::write(base.join("secret.mp4"), video()).unwrap();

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
    (dir, work)
}

const VIDEO: &str = "GET /api/threads/t/media?path=out%2F%C3%A9%20a.mp4";

#[tokio::test]
async fn a_video_comes_whole_or_in_parts() {
    let server = TestServer::start().await;
    let (_dir, _) = workspace(&server).await;
    let cookie = server.cookie(Access::Full).await;
    let file = video();
    let size = file.len();
    let cookie = ("Cookie", cookie.as_str());
    let encodings = ("Accept-Encoding", "gzip, br");

    let whole = server.send(VIDEO, &[cookie, encodings], b"").await;
    assert_eq!(whole.status, 200);
    assert!(whole.body == file);
    assert_eq!(whole.header("content-type"), Some("video/mp4"));
    assert_eq!(whole.header("content-encoding"), None);
    assert_eq!(whole.header("accept-ranges"), Some("bytes"));
    assert_eq!(whole.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(
        whole.header("content-security-policy"),
        Some("default-src 'none'; sandbox; frame-ancestors 'none'")
    );
    assert!(
        whole
            .header("content-disposition")
            .unwrap()
            .starts_with("inline; ")
    );

    for (range, from, to) in [
        ("bytes=0-1", 0, 1),
        ("bytes=100-", 100, size - 1),
        ("bytes=-10", size - 10, size - 1),
        ("bytes=4000-999999", 4000, size - 1),
    ] {
        let headers = [cookie, encodings, ("Range", range)];
        let part = server.send(VIDEO, &headers, b"").await;
        assert_eq!(part.status, 206, "{range}");
        assert!(part.body == file[from..=to], "{range}");
        assert_eq!(part.header("content-encoding"), None);
        let expected = format!("bytes {from}-{to}/{size}");
        assert_eq!(part.header("content-range"), Some(expected.as_str()));
    }

    let past = format!("bytes={size}-");
    let headers = [cookie, ("Range", past.as_str())];
    let past = server.send(VIDEO, &headers, b"").await;
    assert_eq!(past.status, 416);
    let expected = format!("bytes */{size}");
    assert_eq!(past.header("content-range"), Some(expected.as_str()));

    let saved = format!("{VIDEO}&v=1&download=1");
    let saved = server.send(&saved, &[cookie], b"").await;
    assert!(
        saved
            .header("content-disposition")
            .unwrap()
            .starts_with("attachment; filename*=UTF-8''%C3%A9%20a.mp4")
    );
}

#[tokio::test]
async fn only_media_of_the_workspace_for_a_device_that_may_see_files() {
    let server = TestServer::start().await;
    let (dir, work) = workspace(&server).await;
    let base = rustycrew_platform::path::canonicalize(dir.path()).unwrap();
    assert_eq!(server.send(VIDEO, &[], b"").await.status, 401);
    let watcher = server.cookie(Access::ReadOnly).await;
    let answer = server.send(VIDEO, &[("Cookie", &watcher)], b"").await;
    assert_eq!(answer.status, 403);

    let cookie = server.cookie(Access::Full).await;
    let cookie = [("Cookie", cookie.as_str())];
    let get = async |path: &str| {
        let line = format!(
            "GET /api/threads/t/media?path={}",
            path.replace('%', "%25").replace(' ', "%20")
        );
        server.send(&line, &cookie, b"").await
    };
    let secret = base.join("secret.mp4");
    let secret = secret.to_str().unwrap().replace('\\', "/");
    for path in [
        "../secret.mp4",
        "out/../../secret.mp4",
        "out/../page.mp4",
        &secret,
    ] {
        let answer = get(path).await;
        assert_eq!(answer.status, 400, "{path}");
    }
    if link_file(base.join("secret.mp4"), work.join("link.mp4")) {
        assert_eq!(get("link.mp4").await.status, 400);
    }
    assert_eq!(get("gone.mp4").await.status, 404);
    assert_eq!(get("out").await.status, 400);
    for path in ["page.mp4", "draw.svg", "empty.mp4"] {
        let answer = get(path).await;
        assert_eq!(answer.status, 415, "{path}");
        assert_eq!(
            answer.header("content-type"),
            Some("application/json"),
            "{path}"
        );
    }
    let other = "GET /api/threads/nope/media?path=page.mp4";
    assert_eq!(server.send(other, &cookie, b"").await.status, 404);
}

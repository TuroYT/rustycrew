use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

fn release(tag: &str) -> Vec<u8> {
    format!(r#"{{"tag_name":"{tag}","assets":[]}}"#).into_bytes()
}

#[test]
fn only_a_newer_version_is_told() {
    let told = |tag: &str, current: &str| newer(&release(tag), current).unwrap();
    let found = told("v0.5.0", "0.4.5").unwrap();
    assert_eq!(found.version, "0.5.0");
    assert!(found.url.ends_with("/releases/tag/v0.5.0"));
    assert!(told("0.10.0", "0.9.9").is_some());
    assert!(told("v0.5.0", "0.5.0-rc.1").is_some());
    for current in ["0.5.0", "0.5.0+build", "0.5.1", "1.0.0"] {
        assert_eq!(told("v0.5.0", current), None, "{current}");
    }
}

#[test]
fn another_answer_is_refused() {
    for answer in ["", "{}", "[]", "é", r#"{"tag_name":"nightly"}"#] {
        assert!(newer(answer.as_bytes(), "0.4.5").is_err(), "{answer}");
    }
    assert!(newer(&release("v1.0.0/../x"), "0.4.5").is_err());
}

/// Answers one request with `answer`, and gives back what was asked.
async fn github(status: &str, body: &[u8]) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let mut answer = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    answer.extend_from_slice(body);
    let served = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut asked = Vec::new();
        let mut piece = [0; 1024];
        while !asked.ends_with(b"\r\n\r\n") {
            let read = stream.read(&mut piece).await.unwrap();
            assert!(read > 0);
            asked.extend_from_slice(&piece[..read]);
        }
        // The client may hang up before an answer that is too long is through.
        let _ = stream.write_all(&answer).await;
        String::from_utf8(asked).unwrap()
    });
    (address, served)
}

#[tokio::test]
async fn the_request_says_nothing_about_this_machine() {
    let (address, served) = github("200 OK", &release("v9.0.0")).await;
    let status = look(&address, "0.4.5").await.unwrap();
    assert_eq!(status.newer.unwrap().version, "9.0.0");
    assert!(status.checked_at.is_some());
    let asked = served.await.unwrap().to_lowercase();
    assert!(asked.starts_with("get /repos/turoyt/rustycrew/releases/latest http/1.1\r\n"));
    let headers: Vec<&str> = asked
        .lines()
        .skip(1)
        .filter_map(|line| Some(line.split_once(':')?.0))
        .collect();
    assert_eq!(headers, ["host", "user-agent", "accept"]);
    assert!(asked.contains("user-agent: rustycrew\r\n"));
    assert!(!asked.contains("0.4.5"));
}

#[tokio::test]
async fn failures_say_what_to_do() {
    for (code, words) in [
        ("403 Forbidden", "Try again later"),
        ("429 Too Many Requests", "Try again later"),
        ("500 Oops", "HTTP 500"),
    ] {
        let (address, _served) = github(code, b"").await;
        let why = look(&address, "0.4.5").await.unwrap_err();
        assert!(why.contains(words), "{why}");
    }
    let (address, _served) = github("404 Not Found", b"{}").await;
    assert_eq!(look(&address, "0.4.5").await.unwrap().newer, None);
    let (address, _served) = github("200 OK", &vec![b' '; MAX_ANSWER + 1]).await;
    assert!(
        look(&address, "0.4.5")
            .await
            .unwrap_err()
            .contains("cannot be read")
    );
    assert!(look("", "0.4.5").await.is_err());
    // Nothing listens on port 0.
    assert!(look("http://127.0.0.1:0", "0.4.5").await.is_err());
}

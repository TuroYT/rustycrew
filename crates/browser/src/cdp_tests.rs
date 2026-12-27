use super::*;
use tokio::io::{DuplexStream, duplex, split};

/// The far end of the pipes: what the browser would read and write.
struct Fake {
    read: BufReader<tokio::io::ReadHalf<DuplexStream>>,
    write: tokio::io::WriteHalf<DuplexStream>,
}

impl Fake {
    fn new() -> (Self, Cdp, mpsc::Receiver<Event>) {
        let (ours, theirs) = duplex(1 << 20);
        let (from, to) = split(ours);
        let (cdp, events) = Cdp::new(from, to);
        let (read, write) = split(theirs);
        let read = BufReader::new(read);
        (Self { read, write }, cdp, events)
    }

    async fn command(&mut self) -> Value {
        let mut bytes = Vec::new();
        self.read.read_until(0, &mut bytes).await.unwrap();
        assert_eq!(bytes.pop(), Some(0));
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn say(&mut self, message: &Value) {
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        self.write.write_all(&bytes).await.unwrap();
    }
}

#[tokio::test]
async fn answers_find_their_command_in_any_order() {
    let (mut fake, cdp, _events) = Fake::new();
    let first = {
        let cdp = cdp.clone();
        tokio::spawn(async move { cdp.call(None, "A", json!({ "x": "é\0" })).await })
    };
    let a = fake.command().await;
    assert_eq!(
        (&a["method"], &a["params"]["x"]),
        (&json!("A"), &json!("é\0"))
    );
    assert!(a.get("sessionId").is_none());
    let second = {
        let cdp = cdp.clone();
        tokio::spawn(async move { cdp.call(Some("S"), "B", json!({})).await })
    };
    let b = fake.command().await;
    assert_eq!(b["sessionId"], "S");
    fake.say(&json!({ "id": b["id"], "error": { "code": -1, "message": "no" } }))
        .await;
    fake.say(&json!({ "id": 999, "result": {} })).await;
    fake.say(&json!({ "id": a["id"], "result": { "y": 1 } }))
        .await;
    assert_eq!(first.await.unwrap(), Ok(json!({ "y": 1 })));
    assert_eq!(second.await.unwrap(), Err(CdpError::Refused("no".into())));
}

#[tokio::test]
async fn events_come_with_their_page_and_noise_is_passed_over() {
    let (mut fake, _cdp, mut events) = Fake::new();
    fake.write.write_all(b"not json\0{}\0[]\0").await.unwrap();
    // One message in two pieces.
    let event = json!({ "method": "M", "params": { "a": 1 }, "sessionId": "S" }).to_string();
    let (head, tail) = event.as_bytes().split_at(9);
    fake.write.write_all(head).await.unwrap();
    tokio::task::yield_now().await;
    fake.write.write_all(tail).await.unwrap();
    fake.write.write_all(b"\0").await.unwrap();
    let expected = Event {
        session: Some("S".into()),
        method: "M".into(),
        params: json!({ "a": 1 }),
    };
    assert_eq!(events.recv().await, Some(expected));
}

#[tokio::test]
async fn the_end_of_the_browser_is_told_to_everyone() {
    let (mut fake, cdp, mut events) = Fake::new();
    let waiting = {
        let cdp = cdp.clone();
        tokio::spawn(async move { cdp.call(None, "A", json!({})).await })
    };
    fake.command().await;
    drop(fake);
    assert_eq!(waiting.await.unwrap(), Err(CdpError::Closed));
    assert_eq!(events.recv().await, None);
    assert!(cdp.is_closed());
    assert_eq!(cdp.call(None, "B", json!({})).await, Err(CdpError::Closed));
}

#[tokio::test(start_paused = true)]
async fn a_page_that_hangs_is_not_waited_for_for_ever() {
    let (mut fake, cdp, _events) = Fake::new();
    let asked = cdp.call(None, "A", json!({}));
    assert_eq!(asked.await, Err(CdpError::Late));
    assert!(
        cdp.waiting().as_ref().unwrap().is_empty(),
        "and is forgotten"
    );
    let late = fake.command().await;
    fake.say(&json!({ "id": late["id"], "result": {} })).await;
    assert!(!cdp.is_closed());
}

#[tokio::test]
async fn a_message_that_is_too_large_is_passed_over_and_told() {
    let (mut fake, cdp, mut events) = Fake::new();
    let asked = {
        let cdp = cdp.clone();
        tokio::spawn(async move { cdp.call(Some("S"), "A", json!({})).await })
    };
    let id = fake.command().await["id"].clone();
    let far = "x".repeat(MAX_MESSAGE);
    // A page that writes like the browser: its quotes come with a backslash.
    let text = format!("{far}\"sessionId\":\"T\"}}");
    let log = format!(
        "{{\"method\":\"Runtime.consoleAPICalled\",\"params\":{{\"a\":{}}},\"sessionId\":\"S\"}}\0",
        Value::from(text)
    );
    fake.write.write_all(log.as_bytes()).await.unwrap();
    let event = events.recv().await.unwrap();
    assert_eq!(event.method, TOO_LARGE);
    assert_eq!(event.session.as_deref(), Some("S"));
    assert_eq!(event.params["method"], "Runtime.consoleAPICalled");

    let long = format!("{{\"id\":{id},\"result\":{{\"a\":\"{far}\"}},\"sessionId\":\"S\"}}\0");
    fake.write.write_all(long.as_bytes()).await.unwrap();
    assert!(matches!(asked.await.unwrap(), Err(CdpError::Refused(_))));
    // The next one is read as before.
    fake.say(&json!({ "method": "M", "params": {} })).await;
    assert_eq!(events.recv().await.unwrap().method, "M");
}

#[tokio::test]
async fn the_limit_of_a_message_is_exact_however_it_arrives() {
    for piece in [1, 3, 64] {
        for (text, fits) in [
            ("", true),
            ("1234567", true),
            ("12345678", true),
            ("123456789", false),
        ] {
            let stream = format!("{text}\0next\0cut");
            let mut from = BufReader::with_capacity(piece, stream.as_bytes());
            let mut message = Vec::new();
            let first = read_message(&mut from, &mut message, 8).await.unwrap();
            match first {
                Ok(()) => assert!(fits && message == text.as_bytes(), "{text} by {piece}"),
                Err(passed) => {
                    assert!(!fits, "{text} by {piece}");
                    assert_eq!(
                        (passed.head.is_empty(), &*passed.tail),
                        (false, text.as_bytes())
                    );
                    assert_eq!((passed.id(), passed.event()), (None, None));
                }
            }
            assert!(
                read_message(&mut from, &mut message, 8)
                    .await
                    .unwrap()
                    .is_ok()
            );
            assert_eq!(message, b"next");
            // One that is cut off by the end is none.
            assert!(read_message(&mut from, &mut message, 8).await.is_none());
        }
    }
}

#[tokio::test]
async fn a_large_message_leaves_no_large_memory() {
    let stream = [vec![b'x'; 4 * KEPT], vec![0, b'y', 0]].concat();
    let mut from = BufReader::new(&stream[..]);
    let mut message = Vec::new();
    let _ = read_message(&mut from, &mut message, MAX_MESSAGE).await;
    assert_eq!(message.len(), 4 * KEPT);
    let _ = read_message(&mut from, &mut message, MAX_MESSAGE).await;
    assert!(message.capacity() <= KEPT && message == b"y");
}

/// What Chrome 156 said while it opened a page that asks a question, offers a file and crashes.
const RECORDED: &str = include_str!("recorded.jsonl");

#[tokio::test]
async fn a_recorded_visit_is_read_in_its_order() {
    let (mut fake, cdp, mut events) = Fake::new();
    let messages: Vec<Value> = RECORDED
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let session = messages[0]["sessionId"].as_str().unwrap().to_owned();
    let visit = tokio::spawn({
        let session = session.clone();
        async move {
            let to = json!({ "url": "http://127.0.0.1:36515/" });
            cdp.call(Some(&session), "Page.navigate", to).await
        }
    });
    let command = fake.command().await;
    assert_eq!(command["sessionId"], session.as_str());
    let mut told = Vec::new();
    for mut message in messages {
        if message["id"].is_null() {
            told.push(message["method"].as_str().unwrap().to_owned());
        } else {
            message["id"] = command["id"].clone();
        }
        fake.say(&message).await;
    }
    let answer = visit.await.unwrap().unwrap();
    assert_eq!(answer["isDownload"], false);
    let mut heard = Vec::new();
    for _ in &told {
        let event = events.recv().await.unwrap();
        // Downloads and crashes are told for the whole browser, the rest by the page.
        let of_page = event.method.starts_with("Page.") || event.method.starts_with("Inspector.");
        assert_eq!(event.session.is_some(), of_page, "{}", event.method);
        heard.push(event.method);
    }
    assert_eq!(heard, told);
}

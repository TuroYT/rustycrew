use super::*;
use tokio::io::{DuplexStream, duplex, split};

/// The far end of the pipes: what the browser would read and write.
struct Fake {
    read: BufReader<tokio::io::ReadHalf<DuplexStream>>,
    write: tokio::io::WriteHalf<DuplexStream>,
}

impl Fake {
    fn new() -> (Self, Cdp, mpsc::UnboundedReceiver<Event>) {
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

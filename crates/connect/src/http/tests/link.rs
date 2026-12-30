//! `/link/*` over a real port.

use super::{
    serving::{Patience, serve},
    *,
};
use futures_util::{SinkExt, StreamExt};
use rustycrew_connect_api::link::*;
use rustycrew_peer::{CloseCode, Frame, Greeting, MachineSecret, OpenRequest, Purpose, Versions};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{sleep, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error as WsError, Message, client::IntoClientRequest},
};

const SOON: Duration = Duration::from_secs(20);

pub(super) struct Socket(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Site {
    /// Listens on a real port.
    pub(super) async fn listen(&self) -> SocketAddr {
        self.listen_with(Patience::default()).await
    }

    async fn listen_with(&self, patience: Patience) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (router, stopping) = (router(self.app.clone()), self.app.stopping.clone());
        tokio::spawn(serve(listener, router, patience, stopping));
        address
    }

    /// Adds a machine as its user does, and returns its token.
    pub(super) async fn add(&self, at: SocketAddr, owner: &mut Browser, name: &str) -> String {
        let token = format!("token of {name}");
        let (mut socket, code) = ask(at, &token, name, name.len() as u8).await;
        let path = format!("/api/links/{code}");
        let form = json!({"browser": "Firefox on Linux"});
        let answer = owner.send("POST", &path, Some(form)).await;
        assert!(answer.status.is_success(), "{}", answer.message());
        assert!(matches!(socket.hear().await, ToMachine::Asked { .. }));
        socket.say(&FromMachine::Answer { accept: true }).await;
        assert!(matches!(socket.hear().await, ToMachine::Linked { .. }));
        token
    }
}

pub(super) async fn dial(
    at: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
) -> Result<Socket, u16> {
    let mut request = format!("ws://{at}{path}").into_client_request().unwrap();
    for (name, value) in headers {
        let name: axum::http::HeaderName = name.parse().unwrap();
        request.headers_mut().insert(name, value.parse().unwrap());
    }
    match connect_async(request).await {
        Ok((socket, _)) => Ok(Socket(socket)),
        Err(WsError::Http(answer)) => Err(answer.status().as_u16()),
        Err(error) => panic!("{error}"),
    }
}

fn secret(key: u8) -> MachineSecret {
    MachineSecret::from_bytes([key; 32])
}

fn public(key: u8) -> String {
    to_hex(secret(key).public().as_bytes())
}

async fn ask(at: SocketAddr, token: &str, name: &str, key: u8) -> (Socket, String) {
    let mut socket = introduce(at, token, name, key).await;
    let question = socket.question().await;
    socket.prove(key, &question, ORIGIN).await;
    match socket.hear().await {
        ToMachine::Code { code } => (socket, code),
        other => panic!("{other:?}"),
    }
}

/// A machine that has said which key it has, and not shown it yet.
async fn introduce(at: SocketAddr, token: &str, name: &str, key: u8) -> Socket {
    let bearer = format!("Bearer {token}");
    let mut socket = dial(at, "/link/new", &[("authorization", &bearer)])
        .await
        .ok()
        .unwrap();
    let ask = FromMachine::Ask {
        name: name.into(),
        system: "Linux".into(),
        version: "0.1.0".into(),
        key: public(key),
    };
    socket.say(&ask).await;
    socket
}

pub(super) async fn machine(at: SocketAddr, token: &str, instance: u8) -> Socket {
    let headers = [
        ("authorization", &*format!("Bearer {token}")),
        ("user-agent", "rustycrew/9.9.9"),
    ];
    let mut socket = dial(at, "/link/machine", &headers).await.ok().unwrap();
    socket.greet(instance).await;
    socket
}

pub(super) async fn client(at: SocketAddr, browser: &Browser) -> Result<Socket, u16> {
    let pairs = browser.cookies.iter().map(|(k, v)| format!("{k}={v}"));
    let cookies = pairs.collect::<Vec<_>>().join("; ");
    let headers = [("origin", ORIGIN), ("cookie", &*cookies)];
    let mut socket = dial(at, "/link/client", &headers).await?;
    socket.greet(200).await;
    Ok(socket)
}

pub(super) fn open(circuit: u32, target: &str) -> Vec<u8> {
    let payload = &OpenRequest {
        versions: Versions::CURRENT,
        purpose: Purpose::Connect,
        target: target.into(),
        more: Vec::new(),
    }
    .encode();
    Frame::Open { circuit, payload }.encode()
}

pub(super) fn close(circuit: u32, code: CloseCode) -> Vec<u8> {
    Frame::Close { circuit, code }.encode()
}

impl Socket {
    async fn next(&mut self) -> Option<Message> {
        timeout(SOON, self.0.next()).await.unwrap()?.ok()
    }

    async fn say(&mut self, message: &FromMachine) {
        let text = serde_json::to_string(message).unwrap();
        self.0.send(Message::text(text)).await.unwrap();
    }

    async fn hear(&mut self) -> ToMachine {
        match self.next().await {
            Some(Message::Text(text)) => serde_json::from_str(&text).unwrap(),
            other => panic!("{other:?}"),
        }
    }

    async fn question(&mut self) -> Vec<u8> {
        match self.hear().await {
            ToMachine::Prove { question } => from_hex(&question).unwrap(),
            other => panic!("{other:?}"),
        }
    }

    async fn prove(&mut self, key: u8, question: &[u8], origin: &str) {
        let answer = secret(key).answer_check(question, &key_check_context(origin));
        let answer = to_hex(&answer.unwrap_or_default());
        self.say(&FromMachine::Proof { answer }).await;
    }

    pub(super) async fn send(&mut self, frame: Vec<u8>) {
        self.0.send(Message::binary(frame)).await.unwrap();
    }

    pub(super) async fn frame(&mut self) -> Vec<u8> {
        match self.next().await {
            Some(Message::Binary(frame)) => frame.into(),
            other => panic!("{other:?}"),
        }
    }

    async fn greet(&mut self, instance: u8) {
        let hello = Frame::Hello(Greeting {
            versions: Versions::CURRENT,
            instance: [instance; 16],
            ping_every: 20,
        });
        self.send(hello.encode()).await;
        let welcome = self.frame().await;
        assert!(matches!(Frame::decode(&welcome), Ok(Frame::Welcome(_))));
    }

    pub(super) async fn close_code(&mut self) -> Option<u16> {
        loop {
            if let Message::Close(frame) = self.next().await? {
                return frame.map(|frame| frame.code.into());
            }
        }
    }
}

pub(super) async fn list(browser: &mut Browser, known: &str) -> MachineList {
    let answer = browser.get(&format!("/api/machines?known={known}")).await;
    serde_json::from_slice(&answer.body).unwrap_or_else(|_| panic!("{}", answer.message()))
}

#[tokio::test]
async fn a_machine_is_added_comes_online_and_is_removed() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let empty = list(&mut ada, "").await;
    assert!(empty.machines.is_empty());

    let (mut socket, code) = ask(at, "secret", "de\u{7}sk", 1).await;
    let path = format!("/api/links/{}", code.to_lowercase());
    let offer = ada.get(&path).await.json();
    assert_eq!(
        (&offer["name"], &offer["step"]["at"]),
        (&json!("desk"), &json!("waiting"))
    );
    assert_eq!(offer["address"], "127.0.0.1");
    // The page waits for the list while the machine is being added.
    let mut waiting = ada.clone();
    let tag = empty.tag.clone();
    let added = tokio::spawn(async move { list(&mut waiting, &tag).await });
    let form = json!({"browser": "Firefox\u{202e} on Linux"});
    let asked = ada.send("POST", &path, Some(form)).await;
    assert_eq!(asked.status, StatusCode::NO_CONTENT);
    let question = ToMachine::Asked {
        account: "ada".into(),
        browser: "Firefox on Linux".into(),
        address: "203.0.113.1".into(),
    };
    assert_eq!(socket.hear().await, question);
    assert_eq!(ada.get(&path).await.json()["step"]["at"], "asked");
    socket.say(&FromMachine::Answer { accept: true }).await;
    let ToMachine::Linked { machine: known } = socket.hear().await else {
        panic!("not linked")
    };
    let added = added.await.unwrap();
    assert!(!added.machines[0].online && added.machines[0].last_seen_at.is_none());
    let id = added.machines[0].id.clone();
    assert_eq!((&known, &added.machines[0].key), (&id, &public(1)));
    while ada.get(&path).await.json()["step"]["at"] != "linked" {}

    let mut desk = machine(at, "secret", 1).await;
    let online = list(&mut ada, &added.tag).await;
    assert!(online.machines[0].online && online.machines[0].last_seen_at.is_some());
    assert_eq!(online.machines[0].version, "9.9.9");

    let mut phone = client(at, &ada).await.ok().unwrap();
    phone.send(open(1, &id)).await;
    assert_eq!(desk.frame().await, open(1, ""));
    let data = Frame::Data {
        circuit: 1,
        payload: b"sealed",
    }
    .encode();
    desk.send(data.clone()).await;
    assert_eq!(phone.frame().await, data);

    let removed = ada.status("DELETE", &format!("/api/machines/{id}")).await;
    assert_eq!(removed, StatusCode::NO_CONTENT);
    assert_eq!(desk.close_code().await, Some(CLOSE_NOT_ALLOWED));
    assert_eq!(phone.frame().await, close(1, CloseCode::Offline));
    phone.send(open(2, &id)).await;
    assert_eq!(phone.frame().await, close(2, CloseCode::NotFound));
    let refused = dial(at, "/link/machine", &[("authorization", "Bearer secret")]).await;
    assert_eq!(refused.err(), Some(401));
    assert!(list(&mut ada, &online.tag).await.machines.is_empty());
}

#[tokio::test]
async fn nothing_is_added_without_a_yes() {
    let site = Site::new().await;
    let at = site.listen().await;
    let (mut ada, mut bob) = (site.owner().await, site.member("bob").await);
    let form = || Some(json!({"browser": "Firefox"}));

    let (mut socket, code) = ask(at, "a", "desk", 1).await;
    let path = format!("/api/links/{code}");
    assert!(ada.send("POST", &path, form()).await.status.is_success());
    // From now on it is hers alone.
    let missing = bob.get("/api/links/0000-0000").await;
    let theirs = bob.get(&path).await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);
    assert_eq!(theirs.body, missing.body);
    let theirs = bob.send("POST", &path, form()).await;
    assert_eq!(theirs.body, missing.body);
    assert!(matches!(socket.hear().await, ToMachine::Asked { .. }));
    socket.say(&FromMachine::Answer { accept: false }).await;
    assert!(matches!(socket.hear().await, ToMachine::Refused { .. }));
    let step = ada.get(&path).await.json()["step"].clone();
    assert_eq!(step["message"], "The answer on the machine was no.");

    // Signed out before the answer.
    let (mut socket, code) = ask(at, "b", "desk", 1).await;
    bob.send("POST", &format!("/api/links/{code}"), form())
        .await;
    socket.hear().await;
    bob.status("POST", "/api/sign-out").await;
    socket.say(&FromMachine::Answer { accept: true }).await;
    let ToMachine::Refused { message } = socket.hear().await else {
        panic!("added")
    };
    assert!(message.contains("signed out"));

    // An answer without a question, and a first word that is none.
    let (mut socket, _) = ask(at, "c", "desk", 1).await;
    socket.say(&FromMachine::Answer { accept: true }).await;
    assert!(matches!(socket.hear().await, ToMachine::Refused { .. }));
    let new = dial(at, "/link/new", &[("authorization", "Bearer d")]).await;
    let mut socket = new.ok().unwrap();
    socket.say(&FromMachine::Answer { accept: true }).await;
    assert!(matches!(socket.hear().await, ToMachine::Refused { .. }));
    assert!(list(&mut ada, "").await.machines.is_empty());
}

#[tokio::test]
async fn the_key_of_another_machine_adds_nothing() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let token = site.add(at, &mut ada, "desk").await;
    let mut desk = machine(at, &token, 1).await;

    // It knows the public key of the desk (4: the length of its name), and has another.
    let mut impostor = introduce(at, "theirs", "impostor", 4).await;
    let question = impostor.question().await;
    impostor.prove(5, &question, ORIGIN).await;
    let refused = |said| match said {
        ToMachine::Refused { message } => message,
        other => panic!("{other:?}"),
    };
    let message = refused(impostor.hear().await);
    assert!(message.contains("did not prove"), "{message}");
    // The desk itself, asked for its proof by another server.
    let mut passed_on = introduce(at, "theirs", "impostor", 4).await;
    let question = passed_on.question().await;
    passed_on
        .prove(4, &question, "https://evil.example.com")
        .await;
    let message = refused(passed_on.hear().await);
    assert!(message.contains(ORIGIN), "{message}");
    // Without waiting for the question to be answered.
    let mut hasty = introduce(at, "theirs", "impostor", 4).await;
    hasty.question().await;
    hasty.say(&FromMachine::Answer { accept: true }).await;
    refused(hasty.hear().await);

    // The desk is as it was, and may be added again under the same id.
    let before = list(&mut ada, "").await.machines;
    assert_eq!((before.len(), before[0].name.as_str()), (1, "desk"));
    assert!(before[0].online);
    let mut phone = client(at, &ada).await.ok().unwrap();
    phone.send(open(1, &before[0].id)).await;
    assert_eq!(desk.frame().await, open(1, ""));
    site.add(at, &mut ada, "desk").await;
    let after = list(&mut ada, "").await.machines;
    assert_eq!((after.len(), &after[0].id), (1, &before[0].id));
}

#[tokio::test]
async fn codes_of_machines_are_not_guessed_and_the_limit_holds() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let one = json!({"machines_per_account": 1});
    ada.send("PUT", "/api/settings", Some(one)).await;
    site.add(at, &mut ada, "desk").await;
    let (mut socket, code) = ask(at, "new", "attic", 9).await;
    let form = json!({"browser": ""});
    ada.send("POST", &format!("/api/links/{code}"), Some(form))
        .await;
    socket.hear().await;
    socket.say(&FromMachine::Answer { accept: true }).await;
    let ToMachine::Refused { message } = socket.hear().await else {
        panic!("added")
    };
    assert!(message.contains("1 machines already"), "{message}");

    for _ in 0..30 {
        let status = ada.status("GET", "/api/links/0000-0000").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let status = ada.status("GET", "/api/links/0000-0000").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn the_machine_of_another_account_does_not_exist() {
    let site = Site::new().await;
    let at = site.listen().await;
    let (mut ada, mut bob) = (site.owner().await, site.member("bob").await);
    let token = site.add(at, &mut ada, "desk").await;
    let id = list(&mut ada, "").await.machines[0].id.clone();
    let (mut hers, mut his) = (
        client(at, &ada).await.ok().unwrap(),
        client(at, &bob).await.ok().unwrap(),
    );
    hers.send(open(1, &id)).await;
    assert_eq!(hers.frame().await, close(1, CloseCode::Offline));
    let mut desk = machine(at, &token, 1).await;
    for (circuit, target) in [(1, &*id), (2, "mac_0")] {
        his.send(open(circuit, target)).await;
        assert_eq!(his.frame().await, close(circuit, CloseCode::NotFound));
    }
    assert!(list(&mut bob, "").await.machines.is_empty());
    hers.send(open(2, &id)).await;
    assert_eq!(desk.frame().await, open(1, ""));
}

#[tokio::test]
async fn sockets_need_the_right_page_or_token() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let token = format!("Bearer {}", site.add(at, &mut ada, "desk").await);
    let cookie = format!("{}={}", ada.cookies[0].0, ada.cookies[0].1);
    let cookie = ("cookie", &*cookie);
    let bearer = ("authorization", &*token);
    for (path, headers, status) in [
        ("/link/client", vec![cookie], 403),
        (
            "/link/client",
            vec![cookie, ("origin", "https://evil.example")],
            403,
        ),
        ("/link/client", vec![("origin", ORIGIN)], 401),
        ("/link/client", vec![bearer], 403),
        ("/link/machine", vec![], 401),
        ("/link/machine", vec![("authorization", "Bearer x")], 401),
        ("/link/machine", vec![bearer, ("origin", ORIGIN)], 401),
        ("/link/new", vec![], 401),
        ("/link/new", vec![bearer, ("origin", ORIGIN)], 401),
        ("/link/other", vec![bearer], 404),
    ] {
        let refused = dial(at, path, &headers).await.err();
        assert_eq!(refused, Some(status), "{path} {headers:?}");
    }
    let mut desk = dial(at, "/link/machine", &[bearer]).await.ok().unwrap();
    desk.send(vec![9; 9]).await;
    assert_eq!(desk.close_code().await, Some(1002));
}

#[tokio::test]
async fn sockets_end_with_what_allowed_them() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let mut phone = site.browser("203.0.113.5");
    phone.sign_in("ada", PASSWORD).await;
    let mut first = client(at, &ada).await.ok().unwrap();
    let mut second = client(at, &phone).await.ok().unwrap();
    let change = json!({"current": PASSWORD, "new": "another long password"});
    ada.send("POST", "/api/password", Some(change)).await;
    assert_eq!(second.close_code().await, Some(CLOSE_NOT_ALLOWED));
    first.send(open(1, "mac_0")).await;
    assert_eq!(first.frame().await, close(1, CloseCode::NotFound));

    // Someone who waits for the list learns it too.
    let tag = list(&mut ada, "").await.tag;
    let mut waiting = ada.clone();
    let waits = tokio::spawn(async move {
        waiting
            .status("GET", &format!("/api/machines?known={tag}"))
            .await
    });
    ada.status("POST", "/api/sign-out").await;
    assert_eq!(first.close_code().await, Some(CLOSE_NOT_ALLOWED));
    assert_eq!(waits.await.unwrap(), StatusCode::UNAUTHORIZED);

    ada.sign_in("ada", "another long password").await;
    let mut old = client(at, &ada).await.ok().unwrap();
    ada.sign_in("ada", "another long password").await;
    assert_eq!(old.close_code().await, Some(CLOSE_NOT_ALLOWED));
    let mut last = client(at, &ada).await.ok().unwrap();
    site.stop.send_replace(true);
    assert_eq!(last.close_code().await, Some(1001));
}

#[tokio::test]
async fn a_machine_reconnects_and_unlinks_itself() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let token = site.add(at, &mut ada, "desk").await;
    let mut desk = machine(at, &token, 1).await;
    for _ in 0..10 {
        let newer = machine(at, &token, 1).await;
        assert_eq!(desk.close_code().await, Some(4408));
        desk = newer;
    }
    let online = list(&mut ada, "").await;
    assert!(online.machines.len() == 1 && online.machines[0].online);
    let mut copy = machine(at, &token, 2).await;
    assert_eq!(desk.close_code().await, Some(CLOSE_REPLACED));

    let mut waiting = ada.clone();
    let tag = list(&mut ada, "").await.tag;
    let gone = tokio::spawn(async move {
        let mut now = list(&mut waiting, &tag).await;
        while !now.machines.is_empty() {
            now = list(&mut waiting, &now.tag).await;
        }
    });
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
    let bye = CloseFrame {
        code: CLOSE_UNLINKED.into(),
        reason: "".into(),
    };
    copy.0.send(Message::Close(Some(bye))).await.unwrap();
    timeout(SOON, gone).await.unwrap().unwrap();
}

#[tokio::test]
async fn one_network_cannot_open_sockets_without_end_to_add_machines() {
    let site = Site::new().await;
    let at = site.listen().await;
    let knock = async |from: &str| {
        let headers = [("authorization", "Bearer x"), ("x-forwarded-for", from)];
        dial(at, "/link/new", &headers).await.err()
    };
    for _ in 0..20 {
        assert_eq!(knock("203.0.113.7").await, None);
    }
    assert_eq!(knock("203.0.113.7").await, Some(429));
    assert_eq!(knock("203.0.113.8").await, None);
    // Another address of the same home, then another home.
    for _ in 0..20 {
        assert_eq!(knock("2001:db8:1:1::1").await, None);
    }
    assert_eq!(knock("2001:db8:1:1::2").await, Some(429));
    assert_eq!(knock("2001:db8:1:2::1").await, None);
    // It is an allowance of its own: codes can still be typed there.
    let mut browser = site.browser("203.0.113.7");
    assert_eq!(browser.sign_in("ada", "x").await.status, 401);
}

#[tokio::test]
async fn a_flood_of_pings_ends_the_socket_and_some_pings_do_not() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let token = site.add(at, &mut ada, "desk").await;
    let mut desk = machine(at, &token, 1).await;
    let mut phone = client(at, &ada).await.ok().unwrap();
    let ended = async |socket: &mut Socket| {
        for _ in 0..200 {
            if socket.0.send(Message::Ping("".into())).await.is_err() {
                break;
            }
        }
        socket.close_code().await
    };
    assert_eq!(ended(&mut phone).await, Some(1008));
    // The quiet one stays, with a few pings.
    for _ in 0..20 {
        desk.0.send(Message::Ping("".into())).await.unwrap();
    }
    desk.send(Frame::Ping { every: None }.encode()).await;
    loop {
        match desk.next().await {
            Some(Message::Pong(_)) => {}
            Some(Message::Binary(frame)) => break assert_eq!(frame, Frame::Pong.encode()),
            other => panic!("{other:?}"),
        }
    }

    let (mut adding, _) = ask(at, "new", "attic", 9).await;
    for _ in 0..61 {
        let _ = adding.0.send(Message::Ping("".into())).await;
    }
    loop {
        match adding.next().await {
            Some(Message::Pong(_)) => {}
            Some(Message::Text(text)) => break assert!(text.contains("too many messages")),
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn a_machine_beyond_the_limit_writes_nothing() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let token = site.add(at, &mut ada, "desk").await;
    let account = site.app.store.account_by_name("ada".into()).await;
    let keys = [Key::Sockets(account.unwrap().unwrap().id)];
    // Until well after now, so that none comes back during the test.
    while site.app.limits.take(&keys, now() + 60_000).is_ok() {}
    let bearer = format!("Bearer {token}");
    let headers = [
        ("authorization", &*bearer),
        ("user-agent", "rustycrew/9.9.9"),
    ];
    let before = list(&mut ada, "").await.machines;
    let refused = dial(at, "/link/machine", &headers).await.err();
    assert_eq!(refused, Some(429));
    let after = list(&mut ada, "").await.machines;
    assert_eq!((after[0].last_seen_at, &*after[0].version), (None, "0.1.0"));
    assert_eq!(before, after);
    // Once there is room again, both are written.
    site.app.limits.give_back(&vec![keys[0].clone(); 90]);
    machine(at, &token, 1).await;
    let after = list(&mut ada, "").await.machines;
    assert!(after[0].last_seen_at.is_some() && after[0].version == "9.9.9");
}

const QUICK: Patience = Patience {
    first: Duration::from_millis(400),
    next: Duration::from_millis(1_200),
};
const REQUEST: &[u8] = b"GET /healthz HTTP/1.1\r\nhost: x\r\n\r\n";

/// Reads one answer of `/healthz`.
async fn healthy(stream: &mut TcpStream) {
    let mut text = String::new();
    while !text.ends_with("\r\n\r\nok") {
        let mut part = [0; 1024];
        let read = timeout(SOON, stream.read(&mut part))
            .await
            .unwrap()
            .unwrap();
        assert!(read > 0, "ended after {text}");
        text += std::str::from_utf8(&part[..read]).unwrap();
    }
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
}

/// Waits until the server closes, and says how long that took.
async fn closed(stream: &mut TcpStream) -> Duration {
    let start = Instant::now();
    let mut rest = Vec::new();
    let _ = timeout(SOON, stream.read_to_end(&mut rest)).await.unwrap();
    start.elapsed()
}

#[tokio::test]
async fn slow_headers_end_the_connection() {
    let site = Site::new().await;
    let at = site.listen_with(QUICK).await;
    // Nothing at all, a part, and one byte after the other.
    let mut silent = TcpStream::connect(at).await.unwrap();
    let mut partial = TcpStream::connect(at).await.unwrap();
    partial.write_all(&REQUEST[..20]).await.unwrap();
    closed(&mut silent).await;
    closed(&mut partial).await;
    let mut dripping = TcpStream::connect(at).await.unwrap();
    let start = Instant::now();
    while dripping.write_all(b"G").await.is_ok() {
        assert!(start.elapsed() < SOON);
        sleep(Duration::from_millis(50)).await;
    }

    // A later request has its own, longer time.
    let mut kept = TcpStream::connect(at).await.unwrap();
    kept.write_all(REQUEST).await.unwrap();
    healthy(&mut kept).await;
    kept.write_all(&REQUEST[..20]).await.unwrap();
    assert!(closed(&mut kept).await > QUICK.first);
}

#[tokio::test]
async fn slow_headers_do_not_end_what_is_only_quiet() {
    let site = Site::new().await;
    let at = site.listen_with(QUICK).await;
    let mut ada = site.owner().await;
    // In two parts, then again after the time of the first request.
    let mut kept = TcpStream::connect(at).await.unwrap();
    kept.write_all(&REQUEST[..20]).await.unwrap();
    sleep(Duration::from_millis(100)).await;
    kept.write_all(&REQUEST[20..]).await.unwrap();
    healthy(&mut kept).await;
    sleep(QUICK.first + Duration::from_millis(100)).await;
    kept.write_all(REQUEST).await.unwrap();
    healthy(&mut kept).await;

    // An open socket, and a page that waits for the list, outlive both.
    let mut phone = client(at, &ada).await.ok().unwrap();
    let tag = list(&mut ada, "").await.tag;
    let cookies = ada.cookies.iter().map(|(k, v)| format!("{k}={v}"));
    let cookies = cookies.collect::<Vec<_>>().join("; ");
    let request = format!(
        "GET /api/machines?known={tag} HTTP/1.1\r\nhost: x\r\ncookie: {cookies}\r\nconnection: close\r\n\r\n"
    );
    let mut waiting = TcpStream::connect(at).await.unwrap();
    waiting.write_all(request.as_bytes()).await.unwrap();
    sleep(QUICK.next + Duration::from_millis(300)).await;
    phone.send(open(1, "mac_0")).await;
    assert_eq!(phone.frame().await, close(1, CloseCode::NotFound));
    site.add(at, &mut ada, "desk").await;
    let mut answer = String::new();
    let read = waiting.read_to_string(&mut answer);
    timeout(SOON, read).await.unwrap().unwrap();
    assert!(
        answer.starts_with("HTTP/1.1 200") && answer.contains("desk"),
        "{answer}"
    );
}

#[tokio::test]
async fn open_requests_end_before_the_server_and_nothing_new_is_taken() {
    let site = Site::new().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let (router, stopping) = (router(site.app.clone()), site.app.stopping.clone());
    let serving = tokio::spawn(serve(listener, router, Patience::default(), stopping));
    let mut kept = TcpStream::connect(at).await.unwrap();
    kept.write_all(REQUEST).await.unwrap();
    healthy(&mut kept).await;
    site.stop.send_replace(true);
    timeout(SOON, serving).await.unwrap().unwrap();
    closed(&mut kept).await;
    assert!(TcpStream::connect(at).await.is_err());
}

#[tokio::test]
async fn a_body_that_does_not_arrive_fails() {
    let time = Duration::from_millis(50);
    let whole = in_time(Body::from("abc"), time);
    assert_eq!(to_bytes(whole, 9).await.unwrap(), "abc");
    assert!(
        to_bytes(in_time(Body::empty(), time), 9)
            .await
            .unwrap()
            .is_empty()
    );
    let start = stream::iter([Ok::<_, std::io::Error>("abc")]);
    let stuck = Body::from_stream(start.chain(stream::pending()));
    let read = timeout(SOON, to_bytes(in_time(stuck, time), 9)).await;
    assert!(read.unwrap().is_err());
}

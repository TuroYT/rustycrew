//! `/link/*` over a real port.

use super::*;
use futures_util::{SinkExt, StreamExt};
use rustycrew_connect_api::link::*;
use rustycrew_peer::{CloseCode, Frame, Greeting, MachineSecret, OpenRequest, Purpose, Versions};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error as WsError, Message, client::IntoClientRequest},
};

const SOON: Duration = Duration::from_secs(20);

pub(super) struct Socket(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Site {
    /// Listens on a real port.
    pub(super) async fn listen(&self) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let service = router(self.app.clone()).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, service).await });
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

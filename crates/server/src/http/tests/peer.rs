//! `/peer` over a real port, with a client that speaks the protocol of the app.

use super::*;
use crate::http::peer::MAX_THROUGH_PROXY;
use crate::util::{now, sha256_hex};
use futures_util::FutureExt;
use p256::ecdsa::{self, SigningKey, signature::Signer};
use rustycrew_peer::{Side, *};
use rustycrew_store::PairingCode;
use std::collections::VecDeque;
use tokio::time::Instant;

struct Phone {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    link: Link,
    key: SigningKey,
    about: &'static str,
    seen: VecDeque<(u32, Event)>,
}

impl Phone {
    async fn dial(server: &TestServer, seed: u8) -> Self {
        let socket = dial(server, None).await.unwrap();
        let greeting = Greeting {
            versions: Versions::CURRENT,
            instance: [1; 16],
            ping_every: 20,
        };
        Self {
            socket,
            link: Link::dial(Side::Client, greeting),
            key: SigningKey::from_slice(&[seed; 32]).unwrap(),
            about: "Pixel\u{7} de Zoé",
            seen: VecDeque::new(),
        }
    }

    /// Approved with a new code, and connected.
    async fn paired(server: &TestServer, seed: u8, access: Access) -> (Self, u32) {
        let mut phone = Self::dial(server, seed).await;
        let code = server.code(access).await;
        let circuit = phone.enter(pairing(&code)).await.unwrap();
        (phone, circuit)
    }

    fn device_key(&self) -> DeviceKey {
        let point = self.key.verifying_key().to_sec1_point(false);
        DeviceKey::from_bytes(point.as_bytes()).unwrap()
    }

    fn open(&mut self, goal: Goal) -> u32 {
        self.link.open(goal, "").unwrap()
    }

    fn circuit(&mut self, circuit: u32) -> &mut Circuit {
        self.link.circuit(circuit).unwrap()
    }

    async fn flush(&mut self) {
        while let Some(frame) = self.link.poll_frame() {
            // The server may have closed already; what it said is still to be read.
            let _ = self.socket.send(Message::binary(frame)).await;
        }
    }

    /// Sends what it can and hears one message. `None` once the socket is closed.
    async fn step(&mut self) -> Option<()> {
        self.flush().await;
        match timeout(SOON, self.socket.next()).await.unwrap()? {
            Ok(Message::Binary(frame)) => self.link.receive(&frame).unwrap(),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
        while let Some(event) = self.link.poll_event() {
            if let LinkEvent::Circuit { circuit, event } = event {
                self.seen.push_back((circuit, event));
            }
        }
        Some(())
    }

    fn seen(&mut self, circuit: u32) -> Option<Event> {
        let at = self.seen.iter().position(|(of, _)| *of == circuit)?;
        self.seen.remove(at).map(|(_, event)| event)
    }

    /// The next event of a circuit, or `None` once the socket is closed.
    async fn next(&mut self, circuit: u32) -> Option<Event> {
        loop {
            if let Some(event) = self.seen(circuit) {
                return Some(event);
            }
            self.step().await?;
        }
    }

    /// Up to the challenge that the device has to sign.
    async fn challenge(&mut self, circuit: u32) -> Challenge {
        match self.next(circuit).await {
            Some(Event::Sign { challenge, .. }) => challenge,
            other => panic!("{other:?}"),
        }
    }

    fn prove(&mut self, circuit: u32, challenge: &[u8]) {
        let signature: ecdsa::Signature = self.key.sign(challenge);
        let proof = Proof {
            device: self.device_key(),
            signature: Signature::from_raw(&signature.to_bytes()).unwrap(),
            about: self.about.as_bytes().to_vec(),
        };
        self.circuit(circuit).prove(&proof).unwrap();
    }

    /// A whole handshake: the open circuit, or how it ended.
    async fn enter(&mut self, goal: Goal) -> Result<u32, Event> {
        let circuit = self.open(goal);
        loop {
            match self.next(circuit).await.expect("the socket stays") {
                Event::Sign { challenge, .. } => self.prove(circuit, challenge.message()),
                Event::Open { about, .. } => {
                    assert!(!about.is_empty(), "the machine says its name");
                    return Ok(circuit);
                }
                end => return Err(end),
            }
        }
    }

    async fn frame(&mut self, circuit: u32) -> (Lane, ServerFrame) {
        loop {
            match self.next(circuit).await {
                Some(Event::Message { lane, bytes }) => {
                    return (lane, serde_json::from_slice(&bytes).unwrap());
                }
                Some(Event::Head { .. } | Event::Body { .. } | Event::End { .. }) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    fn call(&mut self, circuit: u32, id: u64, call: impl Rpc) {
        let call = call.into_call();
        let bytes = serde_json::to_vec(&ClientFrame { id, call }).unwrap();
        self.circuit(circuit).send(Lane::Main, bytes).unwrap();
    }

    async fn reply(&mut self, circuit: u32) -> (Lane, u64, Outcome) {
        loop {
            if let (lane, ServerFrame::Reply { id, outcome }) = self.frame(circuit).await {
                return (lane, id, outcome);
            }
        }
    }

    /// How the machine ended a circuit, whatever it says before.
    async fn end(&mut self, circuit: u32) -> Option<Event> {
        loop {
            let event = self.next(circuit).await?;
            if matches!(
                event,
                Event::Refused(_) | Event::Closed(_) | Event::Failed(_)
            ) {
                return Some(event);
            }
        }
    }

    /// Sends nearly all of the longest message, and returns how the machine ended the circuit.
    async fn send_unfinished(&mut self, circuit: u32) -> Option<Event> {
        let message = vec![b' '; MAX_CLIENT_MESSAGE];
        self.circuit(circuit).send(Lane::Main, message).unwrap();
        loop {
            while let Some(event) = self.seen(circuit) {
                if matches!(event, Event::Closed(_)) {
                    return Some(event);
                }
            }
            if self.circuit(circuit).waiting(Lane::Main) <= 2 * MAX_CHUNK {
                return None;
            }
            if let Some(frame) = self.link.poll_frame() {
                self.socket.send(Message::binary(frame)).await.unwrap();
            } else {
                self.step().await.expect("the socket stays");
            }
        }
    }

    async fn close_code(&mut self) -> Option<u16> {
        loop {
            match timeout(SOON, self.socket.next()).await.unwrap()? {
                Ok(Message::Close(frame)) => return frame.map(|frame| frame.code.into()),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }

    /// One request, answered whole.
    async fn ask(&mut self, circuit: u32, head: &str, body: &[u8]) -> (Value, Vec<u8>) {
        let stream = self.circuit(circuit).request(head.as_bytes()).unwrap();
        let mut left = body;
        let mut ended = false;
        let mut answer = (Value::Null, Vec::new());
        loop {
            if !ended {
                let sent = self.circuit(circuit).body(stream, left).unwrap();
                left = &left[sent..];
                if left.is_empty() {
                    self.circuit(circuit).end(stream).unwrap();
                    ended = true;
                } else if sent > 0 {
                    self.flush().await;
                    continue;
                }
            }
            let Some(event) = self.seen(circuit) else {
                self.step().await.expect("the socket stays");
                continue;
            };
            match event {
                Event::Head { stream: of, bytes } if of == stream => {
                    answer.0 = serde_json::from_slice(&bytes).unwrap();
                }
                Event::Body { stream: of, bytes } if of == stream => {
                    self.circuit(circuit).take(stream, bytes.len());
                    answer.1.extend(bytes);
                }
                Event::End { stream: of } if of == stream => return answer,
                Event::Reset { stream: of, code } if of == stream => {
                    return (json!({ "reset": format!("{code:?}") }), answer.1);
                }
                Event::Message { .. } => {}
                other => panic!("{other:?}"),
            }
        }
    }
}

async fn dial(
    server: &TestServer,
    origin: Option<&str>,
) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, u16> {
    dial_with(server, origin.map(|origin| ("Origin", origin))).await
}

/// As a proxy on this machine passes a visitor on.
async fn dial_for(
    server: &TestServer,
    forwarded: &str,
) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, u16> {
    dial_with(server, Some(("X-Forwarded-For", forwarded))).await
}

async fn dial_with(
    server: &TestServer,
    header: Option<(&'static str, &str)>,
) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, u16> {
    let url = format!("ws://{}/peer", server.address);
    let mut request = url.into_client_request().unwrap();
    if let Some((name, value)) = header {
        request.headers_mut().insert(name, value.parse().unwrap());
    }
    match connect_async(request).await {
        Ok((socket, _)) => Ok(socket),
        Err(WsError::Http(response)) => Err(response.status().as_u16()),
        Err(error) => panic!("{error}"),
    }
}

fn pairing(code: &str) -> Goal {
    Goal::Pair(PairingKey::from_code(code).unwrap())
}

fn to(server: &TestServer) -> Goal {
    Goal::Connect(server.app.machine.public())
}

async fn devices(server: &TestServer) -> Vec<Device> {
    server.app.store.devices().await.unwrap()
}

async fn with_handshake(handshake: Duration) -> TestServer {
    let mut timing = socket::Timing::default();
    timing.peer.handshake = handshake;
    TestServer::with(timing, &[]).await
}

#[tokio::test]
async fn a_phone_pairs_with_a_code_and_comes_back_with_its_key() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let (lane, hello) = phone.frame(circuit).await;
    assert_eq!(lane, Lane::Main);
    assert!(matches!(hello, ServerFrame::Hello(hello) if hello.access == Access::Full));
    phone.call(circuit, 1, Ping {});
    let (_, id, outcome) = phone.reply(circuit).await;
    assert_eq!((id, outcome), (1, Outcome::Ok(Value::Null)));

    let known = devices(&server).await;
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].name, "Pixel de Zoé");
    assert_eq!(known[0].client, ClientKind::App);
    assert!(server.app.auth.is_connected(&known[0].id));
    // The test runs on the same machine, but the phone is not a browser of it.
    assert!((0..5).all(|id| !server.app.hub.is_local(ClientId(id))));

    drop(phone);
    until_true(|| server.app.auth.no_open_sockets()).await;
    let mut phone = Phone::dial(&server, 1).await;
    let circuit = phone.enter(to(&server)).await.unwrap();
    phone.call(circuit, 2, DevicesList {});
    let (_, _, outcome) = phone.reply(circuit).await;
    let Outcome::Ok(listed) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(listed[0]["id"], known[0].id.as_str());
    assert_eq!(devices(&server).await.len(), 1);
}

#[tokio::test]
async fn web_pages_are_refused_even_our_own() {
    let server = TestServer::start().await;
    for origin in [&server.origin(), "https://evil.example", "null", ""] {
        assert_eq!(
            dial(&server, Some(origin)).await.err(),
            Some(403),
            "{origin}"
        );
    }
    let plain = server.send("GET /peer", &[], b"").await;
    assert!((400..500).contains(&plain.status), "{}", plain.status);
}

#[tokio::test]
async fn codes_that_are_wrong_used_or_expired_are_refused_alike() {
    let server = TestServer::start().await;
    let refused = Err(Event::Closed(CloseCode::Handshake));
    let mut phone = Phone::dial(&server, 1).await;
    assert_eq!(phone.enter(pairing("0000-0000-0000")).await, refused);

    let code = server.code(Access::Full).await;
    assert_eq!(phone.enter(pairing("0000-0000-0000")).await, refused);
    phone.enter(pairing(&code)).await.unwrap();
    assert_eq!(phone.enter(pairing(&code)).await, refused, "used");

    let old = "1111-2222-3333";
    let expired = PairingCode {
        hash: sha256_hex("111122223333"),
        psk: *PairingKey::from_code(old).unwrap().expose(),
        access: Access::Full,
        expires_at: now(),
        created_by: None,
    };
    server.app.store.pairing_add(expired).await.unwrap();
    assert_eq!(phone.enter(pairing(old)).await, refused, "expired");
    assert_eq!(devices(&server).await.len(), 1);
}

#[tokio::test]
async fn a_code_used_during_the_handshake_approves_nobody_else() {
    let server = TestServer::start().await;
    let code = server.code(Access::Full).await;
    let mut phone = Phone::dial(&server, 1).await;
    let circuit = phone.open(pairing(&code));
    let challenge = phone.challenge(circuit).await;
    assert_eq!(server.pair(&code, &[]).await.status, 200);
    phone.prove(circuit, challenge.message());
    let end = phone.end(circuit).await;
    assert_eq!(end, Some(Event::Refused(Refusal::CodeGone)));
    let known = devices(&server).await;
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].client, ClientKind::Browser);
}

#[tokio::test]
async fn keys_that_are_unknown_or_prove_nothing_are_refused() {
    let server = TestServer::start().await;
    let mut phone = Phone::dial(&server, 9).await;
    let not_approved = Event::Refused(Refusal::NotApproved);
    assert_eq!(phone.enter(to(&server)).await, Err(not_approved));

    let (mut phone, _) = Phone::paired(&server, 1, Access::Full).await;
    // The signature of another connection.
    let circuit = phone.open(to(&server));
    phone.challenge(circuit).await;
    phone.prove(circuit, b"something else");
    let handshake = Event::Closed(CloseCode::Handshake);
    assert_eq!(phone.end(circuit).await, Some(handshake.clone()));
    // Another machine at the address of the one that was pinned.
    let other = MachineSecret::generate().unwrap().public();
    assert_eq!(phone.enter(Goal::Connect(other)).await, Err(handshake));
    // None of this harmed the socket.
    phone.enter(to(&server)).await.unwrap();
}

#[tokio::test]
async fn the_same_key_paired_again_replaces_its_first_approval() {
    let server = TestServer::start().await;
    let (mut first, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let (mut second, watching) = Phone::paired(&server, 1, Access::ReadOnly).await;
    let end = first.end(circuit).await;
    assert_eq!(end, Some(Event::Refused(Refusal::NotApproved)));
    let known = devices(&server).await;
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].access, Access::ReadOnly);
    second.call(watching, 1, DevicesList {});
    let (_, _, outcome) = second.reply(watching).await;
    assert!(refused(&outcome, ErrorCode::Forbidden), "{outcome:?}");
}

/// The access that a circuit starts with.
async fn granted(client: &mut Phone, circuit: u32) -> Access {
    match client.frame(circuit).await {
        (_, ServerFrame::Hello(hello)) => hello.access,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_rule_for_browsers_through_connect_spares_the_app() {
    let server = TestServer::start().await;
    let (mut phone, on_phone) = Phone::paired(&server, 1, Access::Full).await;
    let mut browser = Phone::dial(&server, 2).await;
    browser.about = "Firefox on Linux\nbrowser";
    let code = server.code(Access::Full).await;
    let circuit = browser.enter(pairing(&code)).await.unwrap();
    assert_eq!(granted(&mut browser, circuit).await, Access::Full);
    let known = devices(&server).await;
    assert_eq!(known[1].name, "Firefox on Linux");
    assert_eq!(known[1].client, ClientKind::ConnectBrowser);
    // A code that it made with the access that it is about to lose.
    let (origin, maker) = (server.origin(), Some(&known[1].id));
    let made = Auth::create_pairing(&server.app, &origin, Access::Full, maker);
    let made = made.await.unwrap();

    let limit = async |rule| {
        let status = crate::connect::set_browsers(&server.app, rule).await;
        assert_eq!(status.unwrap().browsers, rule);
    };
    limit(BrowserRule::Watch).await;
    let done = Some(Event::Closed(CloseCode::Done));
    assert_eq!(browser.end(circuit).await, done, "it may come back");
    let circuit = browser.enter(to(&server)).await.unwrap();
    assert_eq!(granted(&mut browser, circuit).await, Access::ReadOnly);
    browser.call(circuit, 1, DevicesList {});
    let (_, _, outcome) = browser.reply(circuit).await;
    assert!(refused(&outcome, ErrorCode::Forbidden), "{outcome:?}");
    let mut stranger = Phone::dial(&server, 3).await;
    let handshake = Err(Event::Closed(CloseCode::Handshake));
    assert_eq!(stranger.enter(pairing(&made.code)).await, handshake);

    limit(BrowserRule::Off).await;
    assert_eq!(browser.end(circuit).await, done);
    let not_allowed = Err(Event::Refused(Refusal::NotAllowed));
    assert_eq!(browser.enter(to(&server)).await, not_allowed);
    // Refused before the code is used, which then still works for the app.
    let code = server.code(Access::Full).await;
    assert_eq!(browser.enter(pairing(&code)).await, not_allowed);
    stranger.enter(pairing(&code)).await.unwrap();

    limit(BrowserRule::Full).await;
    let circuit = browser.enter(to(&server)).await.unwrap();
    assert_eq!(granted(&mut browser, circuit).await, Access::Full);
    phone.call(on_phone, 1, DevicesList {});
    let (_, _, outcome) = phone.reply(on_phone).await;
    assert!(matches!(outcome, Outcome::Ok(_)), "never cut: {outcome:?}");
}

#[tokio::test]
async fn revoking_cuts_a_live_circuit_and_leaves_the_others() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let (mut other, open) = Phone::paired(&server, 2, Access::Full).await;
    let id = &devices(&server).await[0].id;
    // Two connections of the device, one of them in the middle of a call and of an upload.
    let second = phone.enter(to(&server)).await.unwrap();
    phone.call(circuit, 1, message("t", 60_000));
    let head = br#"{"method":"POST","path":"/api/attachments?name=a"}"#;
    let stream = phone.circuit(circuit).request(head).unwrap();
    phone.circuit(circuit).body(stream, b"half").unwrap();
    phone.flush().await;
    until_true(|| files(&server) == 1).await;

    Auth::revoke(&server.app, id).await.unwrap();
    let end = Some(Event::Refused(Refusal::NotApproved));
    assert_eq!(phone.end(circuit).await, end);
    assert_eq!(phone.end(second).await, end);
    until_true(|| files(&server) == 0).await;
    let again = phone.enter(to(&server)).await;
    assert_eq!(again, Err(Event::Refused(Refusal::NotApproved)));
    other.call(open, 1, Ping {});
    assert_eq!(other.reply(open).await.1, 1);
}

#[tokio::test]
async fn revoking_during_the_handshake_wins() {
    let server = TestServer::start().await;
    let (mut phone, _) = Phone::paired(&server, 1, Access::Full).await;
    let circuit = phone.open(to(&server));
    let challenge = phone.challenge(circuit).await;
    let id = &devices(&server).await[0].id;
    Auth::revoke(&server.app, id).await.unwrap();
    phone.prove(circuit, challenge.message());
    let end = phone.end(circuit).await;
    assert_eq!(end, Some(Event::Refused(Refusal::NotApproved)));
}

#[tokio::test]
async fn revoking_stops_the_calls_of_a_phone_that_no_longer_reads() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    for id in 0..200 {
        let page = ItemsBefore {
            thread_id: "t".into(),
            ordinal: 0,
            limit: 1,
        };
        phone.call(circuit, id, page);
    }
    for id in 200..300 {
        phone.call(circuit, id, message("t", 20));
    }
    phone.flush().await;
    until_true(|| !server.app.auth.no_open_sockets()).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let id = &devices(&server).await[0].id;
    Auth::revoke(&server.app, id).await.unwrap();
    // Registered until its task ends, which must not wait for the phone.
    until_true(|| server.app.hub.waiting(ClientId(1)).is_none()).await;
    let end = phone.end(circuit).await;
    assert_eq!(end, Some(Event::Refused(Refusal::NotApproved)));
}

#[tokio::test]
async fn logging_out_forgets_the_phone() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let head = br#"{"method":"POST","path":"/api/logout"}"#;
    let stream = phone.circuit(circuit).request(head).unwrap();
    phone.circuit(circuit).end(stream).unwrap();
    let end = phone.end(circuit).await;
    assert_eq!(end, Some(Event::Refused(Refusal::NotApproved)));
    assert!(devices(&server).await.is_empty());
}

#[tokio::test]
async fn a_phone_that_watches_can_change_nothing() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::ReadOnly).await;
    phone.call(circuit, 1, message("t", 0));
    let (_, _, outcome) = phone.reply(circuit).await;
    assert!(refused(&outcome, ErrorCode::Forbidden));
    let head = r#"{"method":"POST","path":"/api/attachments?name=a"}"#;
    let (answer, body) = phone.ask(circuit, head, b"x").await;
    assert_eq!(answer["status"], 403);
    let error: RpcError = serde_json::from_slice(&body).unwrap();
    assert_eq!(error.message, READ_ONLY);
    assert_eq!(files(&server), 0);
}

#[tokio::test]
async fn files_travel_both_ways() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    // More than every window and buffer on the way.
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    file.extend((0..3_000_000_u32).map(|n| n as u8));
    let head = r#"{"method":"POST","path":"/api/attachments?name=%C3%A9.png","content_type":"image/png","later":1}"#;
    let (answer, body) = phone.ask(circuit, head, &file).await;
    assert_eq!(
        answer,
        json!({ "status": 200, "content_type": "application/json" })
    );
    let saved: Attachment = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (saved.name.as_str(), saved.mime.as_str()),
        ("é.png", "image/png")
    );
    assert_eq!(saved.size, file.len() as u64);

    let head = format!(
        r#"{{"method":"GET","path":"/api/attachments/{}"}}"#,
        saved.id
    );
    let (answer, body) = phone.ask(circuit, &head, b"").await;
    assert_eq!(
        answer,
        json!({ "status": 200, "content_type": "image/png" })
    );
    assert!(body == file);

    let (answer, _) = phone
        .ask(circuit, r#"{"method":"GET","path":"/api/session"}"#, b"")
        .await;
    assert_eq!(answer["status"], 200);
}

#[tokio::test]
async fn a_file_of_the_largest_size_passes_and_an_empty_one_does_not() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let head = r#"{"method":"POST","path":"/api/attachments"}"#;
    let largest = vec![1; MAX_ATTACHMENT_BYTES];
    let (answer, _) = phone.ask(circuit, head, &largest).await;
    assert_eq!(answer["status"], 200);
    let (answer, body) = phone.ask(circuit, head, b"").await;
    assert_eq!(answer["status"], 400);
    assert!(serde_json::from_slice::<RpcError>(&body).is_ok());
    assert_eq!(files(&server), 1);
}

#[tokio::test]
async fn an_upload_given_up_leaves_no_file() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let head = br#"{"method":"POST","path":"/api/attachments"}"#;
    let stream = phone.circuit(circuit).request(head).unwrap();
    phone.circuit(circuit).body(stream, b"half").unwrap();
    phone.flush().await;
    until_true(|| files(&server) == 1).await;
    phone.circuit(circuit).reset(stream, ResetCode::Cancelled);
    phone.flush().await;
    until_true(|| files(&server) == 0).await;
}

#[tokio::test]
async fn only_the_requests_of_a_device_are_served() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    for (method, path) in [
        ("POST", "/mcp"),
        ("POST", "/api/pair"),
        ("POST", "/api/call"),
        ("GET", "/api/proof/x"),
        ("GET", "/ws"),
        ("GET", "/peer"),
        ("GET", "/healthz"),
        ("GET", "/"),
        ("GET", "/api/attachments"),
        ("GET", "/api/attachments/a/../../call"),
        ("GET", "//api/session"),
        ("GET", "/api/session/"),
        ("GET", "/api/logout"),
        ("DELETE", "/api/session"),
        ("PUT", "/api/attachments"),
    ] {
        let head = json!({ "method": method, "path": path }).to_string();
        let (answer, body) = phone.ask(circuit, &head, b"").await;
        assert_eq!(answer["status"], 403, "{method} {path}");
        let error: RpcError = serde_json::from_slice(&body).unwrap();
        assert_eq!(error.code, ErrorCode::Forbidden, "{method} {path}");
    }
    for head in [
        "not json",
        "{}",
        r#"{"method":"GET"}"#,
        r#"{"method":"G T","path":"/api/session"}"#,
        r#"{"method":"GET","path":"a b"}"#,
        r#"{"method":"GET","path":"/api/session","content_type":"a\nb"}"#,
    ] {
        let (answer, _) = phone.ask(circuit, head, b"").await;
        assert_eq!(answer["status"], 400, "{head}");
    }
    let missing = r#"{"method":"GET","path":"/api/attachments/nothing"}"#;
    let (answer, _) = phone.ask(circuit, missing, b"").await;
    assert_eq!(answer["status"], 404);
}

#[tokio::test]
async fn a_message_that_is_no_call_ends_its_circuit_only() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let other = phone.enter(to(&server)).await.unwrap();
    let unknown = br#"{"id":3,"call":{"method":"fly","params":{}}}"#;
    phone
        .circuit(circuit)
        .send(Lane::Main, unknown.to_vec())
        .unwrap();
    let (_, id, outcome) = phone.reply(circuit).await;
    assert!(id == 3 && refused(&outcome, ErrorCode::Invalid));
    phone
        .circuit(circuit)
        .send(Lane::Main, b"\xff".to_vec())
        .unwrap();
    let end = phone.end(circuit).await;
    assert_eq!(end, Some(Event::Closed(CloseCode::Protocol)));
    phone.call(other, 1, Ping {});
    assert_eq!(phone.reply(other).await.1, 1);
}

#[tokio::test]
async fn a_socket_that_breaks_the_protocol_is_closed() {
    let server = TestServer::start().await;
    for message in [
        Message::text("hello"),
        Message::binary(vec![]),
        Message::binary(vec![200, 0, 0, 0, 0]),
        Message::binary(vec![0; HEADER + MAX_PAYLOAD]),
    ] {
        let mut phone = Phone::dial(&server, 1).await;
        phone.socket.send(message.clone()).await.unwrap();
        assert_eq!(phone.close_code().await, Some(1002), "{message:?}");
    }
    let mut phone = Phone::dial(&server, 1).await;
    let long = Message::binary(vec![0; HEADER + MAX_PAYLOAD + 1]);
    let _ = phone.socket.send(long).await;
    phone.close_code().await;
    until_true(|| server.app.auth.no_open_sockets()).await;
}

#[tokio::test]
async fn eight_unfinished_handshakes_fill_an_address() {
    let server = with_handshake(Duration::from_millis(1500)).await;
    let (mut inside, open) = Phone::paired(&server, 1, Access::Full).await;
    // Sockets that never say a word count as well. The one with a device does not.
    let mut waiting = Vec::new();
    for _ in 0..MAX_UNFINISHED {
        waiting.push(Phone::dial(&server, 2).await);
    }
    assert_eq!(dial(&server, None).await.err(), Some(429));
    // Nor may it start more handshakes on a socket it already has.
    let busy = Err(Event::Closed(CloseCode::Busy));
    assert_eq!(inside.enter(to(&server)).await, busy);
    inside.call(open, 1, Ping {});
    assert_eq!(inside.reply(open).await.1, 1);

    waiting.pop();
    let start = Instant::now();
    while dial(&server, None).await.is_err() {
        assert!(start.elapsed() < SOON);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    for mut phone in waiting {
        assert_eq!(phone.close_code().await, Some(4408), "after its time");
    }
    until_true(|| server.app.hub.waiting(ClientId(1)).is_some()).await;
    inside.enter(to(&server)).await.unwrap();
}

#[tokio::test]
async fn visitors_behind_a_proxy_are_counted_apart() {
    let server = TestServer::start().await;
    let mut waiting = Vec::new();
    for _ in 0..MAX_UNFINISHED {
        // Only the last address is the proxy's word.
        waiting.push(
            dial_for(&server, "198.51.100.9, 203.0.113.1")
                .await
                .unwrap(),
        );
    }
    assert_eq!(dial_for(&server, "203.0.113.1:4000").await.err(), Some(429));
    waiting.push(dial_for(&server, "203.0.113.1, 203.0.113.2").await.unwrap());
    // Without a proxy, the address of the socket counts.
    waiting.push(dial(&server, None).await.unwrap());
    let nonsense = dial_for(&server, "unknown").await.unwrap();

    // Invented addresses do not help past the limit of the proxy.
    for at in MAX_UNFINISHED + 1..MAX_THROUGH_PROXY {
        let visitor = format!("2001:db8:{at:x}::1");
        waiting.push(dial_for(&server, &visitor).await.unwrap());
    }
    assert_eq!(dial_for(&server, "192.0.2.1").await.err(), Some(429));
    drop((waiting, nonsense));
    let start = Instant::now();
    while dial_for(&server, "192.0.2.1").await.is_err() {
        assert!(start.elapsed() < SOON);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_changed_access_ends_what_was_let_in_before() {
    let mut timing = socket::Timing::default();
    timing.renew = Duration::from_millis(50);
    let server = TestServer::with(timing, &[]).await;
    let mut browser = Phone::dial(&server, 1).await;
    browser.about = "Firefox\nbrowser";
    let code = server.code(Access::Full).await;
    let circuit = browser.enter(pairing(&code)).await.unwrap();
    assert_eq!(granted(&mut browser, circuit).await, Access::Full);
    // As when the rule changes just before the circuit is registered: nobody cuts it.
    let store = &server.app.store;
    store
        .connect_browsers_set(BrowserRule::Watch)
        .await
        .unwrap();
    server.app.connect.set_rule(BrowserRule::Watch);
    let done = Some(Event::Closed(CloseCode::Done));
    assert_eq!(browser.end(circuit).await, done);
    let circuit = browser.enter(to(&server)).await.unwrap();
    assert_eq!(granted(&mut browser, circuit).await, Access::ReadOnly);
}

#[tokio::test]
async fn a_handshake_that_stops_halfway_is_closed_in_time() {
    let server = with_handshake(Duration::from_millis(300)).await;
    let (mut phone, open) = Phone::paired(&server, 1, Access::Full).await;
    let circuit = phone.open(to(&server));
    phone.challenge(circuit).await;
    let end = phone.end(circuit).await;
    assert_eq!(end, Some(Event::Closed(CloseCode::Timeout)));
    // The socket stays for the device that is connected, for longer than a handshake.
    tokio::time::sleep(Duration::from_millis(500)).await;
    phone.call(open, 1, Ping {});
    assert_eq!(phone.reply(open).await.1, 1);
}

#[tokio::test]
async fn messages_that_never_end_are_limited_for_each_device() {
    let server = TestServer::start().await;
    let (mut first, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let mut phones = Vec::new();
    // Two messages without their end stay just under 16 MiB.
    for _ in 0..2 {
        let mut phone = Phone::dial(&server, 1).await;
        let circuit = phone.enter(to(&server)).await.unwrap();
        assert_eq!(phone.send_unfinished(circuit).await, None);
        phones.push(phone);
    }
    let mut last = Phone::dial(&server, 1).await;
    let circuit_of_last = last.enter(to(&server)).await.unwrap();
    let end = last.send_unfinished(circuit_of_last).await;
    assert_eq!(end, Some(Event::Closed(CloseCode::Busy)));
    // Another device has its own share.
    let (mut other, of_other) = Phone::paired(&server, 2, Access::Full).await;
    assert_eq!(other.send_unfinished(of_other).await, None);
    first.call(circuit, 1, Ping {});
    assert_eq!(first.reply(circuit).await.1, 1);
}

#[tokio::test]
async fn terminal_output_has_its_own_lane_and_follows_its_replay() {
    let server = TestServer::start().await;
    let project = server.project(server._home.path()).await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    phone.call(
        circuit,
        1,
        TerminalOpen {
            project_id: project.id,
            thread_id: None,
            cols: 80,
            rows: 24,
            command: None,
        },
    );
    let (lane, _, outcome) = phone.reply(circuit).await;
    assert_eq!(lane, Lane::Main);
    let Outcome::Ok(info) = outcome else {
        panic!("{outcome:?}")
    };
    let id: TerminalId = serde_json::from_value(info["id"].clone()).unwrap();
    phone.call(circuit, 2, TerminalAttach { id: id.clone() });
    phone.call(
        circuit,
        3,
        TerminalInput {
            id: id.clone(),
            data: base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                "echo se\"\"en\r",
            ),
        },
    );
    let mut replayed = false;
    let mut shown = Vec::new();
    while !String::from_utf8_lossy(&shown).contains("seen") {
        let data = match phone.frame(circuit).await {
            (lane, ServerFrame::Reply { id: 2, outcome }) => {
                assert_eq!(lane, Lane::Terminals);
                replayed = true;
                let Outcome::Ok(replay) = outcome else {
                    panic!("{outcome:?}")
                };
                replay["data"].as_str().unwrap().to_owned()
            }
            (lane, ServerFrame::Terminal { event, .. }) => {
                assert_eq!(lane, Lane::Terminals);
                assert!(replayed, "the replay comes first");
                match event {
                    TerminalEvent::Output { data, .. } => data,
                    other => panic!("{other:?}"),
                }
            }
            (lane, _) => {
                assert_eq!(lane, Lane::Main);
                continue;
            }
        };
        let engine = &base64::engine::general_purpose::STANDARD;
        shown.extend(base64::Engine::decode(engine, data).unwrap());
    }
}

#[tokio::test]
async fn a_phone_that_lagged_gets_a_new_hello() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let hello = |frame: &ServerFrame| matches!(frame, ServerFrame::Hello(_));
    assert!(hello(&phone.frame(circuit).await.1));
    // The phone reads nothing meanwhile.
    for n in 0..200 {
        for _ in 0..100 {
            let id = ThreadId::new(format!("{n}{}", "x".repeat(300)));
            server.app.hub.shell(ShellChange::ThreadRemoved { id });
        }
        tokio::task::yield_now().await;
    }
    while phone.frame(circuit).await.1 != ServerFrame::Lagged {}
    while !hello(&phone.frame(circuit).await.1) {}
}

impl Phone {
    /// Comes back to be told what needs the user, and nothing else.
    async fn watching(server: &TestServer, seed: u8) -> (Self, u32) {
        let mut phone = Self::dial(server, seed).await;
        phone.about = WATCH;
        let circuit = phone.enter(to(server)).await.unwrap();
        (phone, circuit)
    }

    async fn told(&mut self, circuit: u32) -> WatchFrame {
        match self.next(circuit).await {
            Some(Event::Message {
                lane: Lane::Watch,
                bytes,
            }) => serde_json::from_slice(&bytes).unwrap(),
            other => panic!("{other:?}"),
        }
    }
}

async fn stored_thread(server: &TestServer) -> Thread {
    let project = Project {
        id: "p".into(),
        name: "Shop".into(),
        path: "/shop".into(),
        is_git: false,
        default_branch: None,
        missing: false,
        position: 0,
        pinned: false,
        created_at: 0,
        default_config: None,
        default_workspace: None,
        scratch: false,
        agent_browser: None,
        actions: Vec::new(),
    };
    server.app.store.project_save(&project).await.unwrap();
    let workspace = Workspace {
        kind: WorkspaceKind::Local,
        path: "/shop".into(),
        branch: None,
        base_branch: None,
        borrowed: false,
    };
    let config = Settings::default().default_config;
    let thread = Thread::new("t".into(), "p".into(), "Été", config, workspace, 0);
    server.app.store.thread_save(&thread).await.unwrap();
    thread
}

#[tokio::test]
async fn a_phone_that_waits_is_told_what_needs_the_user_and_nothing_else() {
    let server = TestServer::start().await;
    drop(Phone::paired(&server, 1, Access::ReadOnly).await);
    let mut thread = stored_thread(&server).await;
    let (mut phone, circuit) = Phone::watching(&server, 1).await;
    let WatchFrame::Now { at, notices } = phone.told(circuit).await else {
        panic!("another frame first")
    };
    assert!((now() - at).abs() < 10_000 && notices.is_empty());

    let tell = async |thread: &Thread| {
        server.app.store.thread_save(thread).await.unwrap();
        let thread = thread.clone();
        server.app.hub.shell(ShellChange::Thread { thread });
    };
    thread.status = ThreadStatus::Running;
    tell(&thread).await;
    thread.status = ThreadStatus::NeedsApproval;
    let request = rustycrew_proto::Request {
        id: "r".into(),
        thread_id: "t".into(),
        turn_id: "u".into(),
        item_id: None,
        created_at: 5,
        body: RequestBody::Approval {
            tool: "Bash".into(),
            kind: ToolKind::Command,
            title: "ls".into(),
            reason: None,
            input: json!({ "command": "ls", "cwd": "/shop" }),
            changes: Vec::new(),
            can_allow_session: false,
            can_allow_project: false,
        },
    };
    server.app.store.request_save(&request).await.unwrap();
    tell(&thread).await;
    let notice = Notice {
        thread_id: "t".into(),
        title: thread.title.clone(),
        news: News::Approval,
        at: 5,
        request: Some("r".into()),
        // It may only watch.
        command: None,
    };
    let told = WatchFrame::Told {
        notice: notice.clone(),
    };
    assert_eq!(phone.told(circuit).await, told);

    // Another connection starts with what is still true.
    let (mut again, second) = Phone::watching(&server, 1).await;
    let WatchFrame::Now { notices, .. } = again.told(second).await else {
        panic!("another frame first")
    };
    assert_eq!(notices, [notice]);
    thread.last_visited_at = Some(6);
    tell(&thread).await;
    let seen = WatchFrame::Seen {
        thread_id: "t".into(),
        request: Some("r".into()),
    };
    assert_eq!(phone.told(circuit).await, seen);
    assert_eq!(again.told(second).await, seen);

    // It has nothing to say itself.
    again.call(second, 1, Ping {});
    assert!(matches!(again.end(second).await, Some(Event::Closed(_))));
    let device = devices(&server).await.remove(0);
    Auth::revoke(&server.app, &device.id).await.unwrap();
    assert_eq!(
        phone.end(circuit).await,
        Some(Event::Refused(Refusal::NotApproved))
    );
}

#[tokio::test]
async fn an_answer_that_was_held_up_on_its_way_is_refused() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    for (within_ms, is_late) in [(Some(10), true), (Some(60_000), false), (None, false)] {
        let answer = RequestAnswer::Deny { feedback: None };
        phone.call(
            circuit,
            1,
            RequestRespond {
                thread_id: "t".into(),
                request_id: "r".into(),
                answer,
                within_ms,
            },
        );
        let (_, _, outcome) = phone.reply(circuit).await;
        let was_late = matches!(&outcome, Outcome::Err(error) if error.code == ErrorCode::TooLate);
        assert_eq!(was_late, is_late, "{within_ms:?}: {outcome:?}");
    }
}

#[tokio::test]
async fn a_silent_phone_is_dropped_but_answering_pings_is_enough() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    phone.call(circuit, 1, Ping {});
    phone.reply(circuit).await;
    tokio::time::pause();
    for second in 0..200 {
        for message in one_second_later(&mut phone.socket).await {
            match message {
                Message::Binary(frame) => phone.link.receive(&frame).unwrap(),
                other => panic!("{other:?} after {second} s"),
            }
        }
        phone.flush().await;
    }
    for second in 1.. {
        assert!(second <= 46, "still open after {second} s of silence");
        if let Some(Message::Close(frame)) = one_second_later(&mut phone.socket).await.pop() {
            assert_eq!(u16::from(frame.unwrap().code), 4408);
            assert!(
                second >= 24,
                "{second}: the last answer is at most 20 s old"
            );
            break;
        }
    }
}

/// Moves the paused clock by one second, and gives what the server sends meanwhile. It never
/// sleeps on that clock, which would run ahead of the socket, but gives a busy machine real time.
async fn one_second_later(socket: &mut WebSocketStream<MaybeTlsStream<TcpStream>>) -> Vec<Message> {
    tokio::time::advance(Duration::from_secs(1)).await;
    let mut messages = Vec::new();
    for turn in 0..50 {
        if turn % 10 == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        tokio::task::yield_now().await;
        while let Some(Some(Ok(message))) = socket.next().now_or_never() {
            messages.push(message);
        }
    }
    messages
}

#[tokio::test]
async fn stopping_closes_the_circuits_then_the_socket() {
    let server = TestServer::start().await;
    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    server.stop.send(true).unwrap();
    let end = phone.end(circuit).await;
    assert_eq!(end, Some(Event::Closed(CloseCode::Done)));
    assert_eq!(phone.close_code().await, Some(1001));
    until_true(|| server.app.auth.no_open_sockets()).await;
}

#[tokio::test]
async fn a_phone_gets_media_and_a_watching_one_does_not() {
    let server = TestServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let work = rustycrew_platform::path::canonicalize(dir.path()).unwrap();
    std::fs::write(work.join("a.png"), b"\x89PNG\r\n\x1a\nrest").unwrap();
    let mut thread = stored_thread(&server).await;
    thread.workspace.path = work.to_str().unwrap().into();
    server.app.store.thread_save(&thread).await.unwrap();
    let head = r#"{"method":"GET","path":"/api/threads/t/media?path=a.png&v=1"}"#;

    let (mut phone, circuit) = Phone::paired(&server, 1, Access::Full).await;
    let (answer, body) = phone.ask(circuit, head, b"").await;
    assert_eq!(
        answer,
        json!({ "status": 200, "content_type": "image/png" })
    );
    assert_eq!(body, b"\x89PNG\r\n\x1a\nrest");

    let (mut watcher, circuit) = Phone::paired(&server, 2, Access::ReadOnly).await;
    let (answer, _) = watcher.ask(circuit, head, b"").await;
    assert_eq!(answer["status"], 403);
}

//! End to end over a real port, with a temporary data folder.

mod media;
mod pdf;
mod peer;

use super::*;
use futures_util::{SinkExt, StreamExt};
use rustycrew_proto::rpc::*;
use std::path::Path;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error as WsError, Message, client::IntoClientRequest},
};

const SOON: Duration = Duration::from_secs(10);

struct TestServer {
    app: Shared,
    address: SocketAddr,
    stop: watch::Sender<bool>,
    _home: tempfile::TempDir,
}

struct Answer {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.head
            .lines()
            .filter_map(|line| line.split_once(": "))
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }
    fn json<T: serde::de::DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body).unwrap()
    }
}

/// Calls that sleep, publish, fail or reach the real module, as each test needs.
fn scripted(
    app: Shared,
    client: ClientId,
    device: Device,
    call: Call,
) -> BoxFuture<'static, Result<Value, RpcError>> {
    Box::pin(async move {
        Ok(match call {
            Call::Ping(_) => Value::Null,
            // Sleeps for as many milliseconds as its text says.
            Call::MessageSend(call) => {
                let sleep = call.message.text.parse().unwrap();
                tokio::time::sleep(Duration::from_millis(sleep)).await;
                Value::Null
            }
            // The next changes arrive well before the reply.
            Call::ThreadSubscribe(call) => {
                let mut gate = app.hub.gate(&call.id).await;
                gate.subscribe(client);
                let seq = gate.seq();
                for _ in 0..3 {
                    gate.publish(ThreadChange::ItemsRemoved { ids: Vec::new() });
                }
                drop(gate);
                tokio::time::sleep(Duration::from_millis(50)).await;
                json!({ "seq": seq })
            }
            // A large page. The number of the thread's changes tells how often it ran.
            Call::ItemsBefore(call) => {
                let mut gate = app.hub.gate(&call.thread_id).await;
                gate.publish(ThreadChange::ItemsRemoved { ids: Vec::new() });
                Value::String("x".repeat(500_000))
            }
            Call::SessionRestart(_) => panic!("a bug"),
            Call::TerminalOpen(call) => encode(app.terminals.open(&app, call).await?),
            Call::TerminalAttach(call) => encode(app.terminals.attach(&app, client, &call.id)?),
            Call::TerminalInput(call) => encode(app.terminals.input(&call.id, &call.data)?),
            Call::DevicesList(_) => encode(vec![device]),
            Call::PairingCreate(call) => {
                let creator = Some(&device.id);
                encode(Auth::create_pairing(&app, &call.origin, call.access, creator).await?)
            }
            other => panic!("not scripted: {}", other.name()),
        })
    })
}

fn encode(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

impl TestServer {
    async fn start() -> Self {
        Self::with(socket::Timing::default(), &[]).await
    }

    async fn with(timing: socket::Timing, allowed_hosts: &[&str]) -> Self {
        let home = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut config = Config::new(home.path().join("data"), address);
        config.allowed_hosts = allowed_hosts.iter().map(|&host| host.into()).collect();
        config.local_url = local_url(address);
        std::fs::create_dir_all(config.attachments()).unwrap();
        let dist = home.path().join("dist");
        std::fs::create_dir(&dist).unwrap();
        std::fs::write(dist.join("index.html"), "<script>go()</script>").unwrap();
        std::fs::write(dist.join("app.js"), "let a = 1;".repeat(1000)).unwrap();
        let app = Arc::new(App {
            boot_id: "boot".into(),
            store: Store::open(&config.database()).unwrap(),
            hub: Hub::new(),
            catalog: Catalog::new(),
            engine: Engine::new(),
            terminals: Terminals::new(),
            browser: crate::browser::Browser::default(),
            auth: Auth::new(),
            connect: crate::connect::Connect::default(),
            dictation: Default::default(),
            counting: Default::default(),
            resets: Default::default(),
            awake: Default::default(),
            updates: Default::default(),
            machine: rustycrew_peer::MachineSecret::generate().unwrap(),
            config,
        });
        // The login shell of whoever runs the tests may take seconds to start.
        let settings = Settings {
            shell: rustycrew_platform::testing::SHELL.into(),
            ..Settings::default()
        };
        app.store.settings_save(&settings).await.unwrap();
        let (stop, stopping) = watch::channel(false);
        let web = Web {
            app: app.clone(),
            assets: Arc::new(Assets::Folder(dist)),
            timing,
            dispatch: scripted,
            stopping,
            peers: Arc::default(),
        };
        let service = router(web).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(axum::serve(listener, service).into_future());
        Self {
            app,
            address,
            stop,
            _home: home,
        }
    }

    fn origin(&self) -> String {
        format!("http://{}", self.address)
    }

    async fn raw(&self, request: &[u8]) -> Answer {
        let mut stream = TcpStream::connect(self.address).await.unwrap();
        // The server may answer and close before it read everything.
        let _ = stream.write_all(request).await;
        let mut bytes = Vec::new();
        let _ = timeout(SOON, stream.read_to_end(&mut bytes)).await.unwrap();
        let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8(bytes[..end].to_vec()).unwrap();
        Answer {
            status: head[9..12].parse().unwrap(),
            head,
            body: bytes[end + 4..].to_vec(),
        }
    }

    /// `headers` replaces the default `Host` when it has one.
    async fn send(&self, line: &str, headers: &[(&str, &str)], body: &[u8]) -> Answer {
        let mut request = format!("{line} HTTP/1.1\r\nConnection: close\r\n");
        let own_host = headers.iter().any(|(name, _)| *name == "Host");
        if !own_host {
            request += &format!("Host: {}\r\n", self.address);
        }
        for (name, value) in headers {
            request += &format!("{name}: {value}\r\n");
        }
        request += &format!("Content-Length: {}\r\n\r\n", body.len());
        self.raw(&[request.as_bytes(), body].concat()).await
    }

    async fn code(&self, access: Access) -> String {
        let pairing = Auth::create_pairing(&self.app, &self.origin(), access, None).await;
        pairing.unwrap().code
    }

    async fn pair(&self, code: &str, headers: &[(&str, &str)]) -> Answer {
        let body = json!({ "code": code, "device_name": "Test" }).to_string();
        let mut all = vec![("Content-Type", "application/json")];
        all.extend_from_slice(headers);
        self.send("POST /api/pair", &all, body.as_bytes()).await
    }

    /// The `name=value` of a new session's cookie.
    async fn cookie(&self, access: Access) -> String {
        let code = self.code(access).await;
        let answer = self.pair(&code, &[("Origin", &self.origin())]).await;
        assert_eq!(answer.status, 200);
        let cookie = answer.header("set-cookie").unwrap();
        cookie.split(';').next().unwrap().to_owned()
    }

    async fn connect(&self, cookie: &str, origin: &str) -> Result<Socket, u16> {
        let url = format!("ws://{}/ws", self.address);
        let mut request = url.into_client_request().unwrap();
        let headers = request.headers_mut();
        headers.insert("Cookie", cookie.parse().unwrap());
        if !origin.is_empty() {
            headers.insert("Origin", origin.parse().unwrap());
        }
        match connect_async(request).await {
            Ok((stream, _)) => Ok(Socket(stream)),
            Err(WsError::Http(response)) => Err(response.status().as_u16()),
            Err(error) => panic!("{error}"),
        }
    }

    async fn socket(&self, access: Access) -> Socket {
        let cookie = self.cookie(access).await;
        let mut socket = self.connect(&cookie, &self.origin()).await.unwrap();
        assert!(matches!(socket.frame().await, ServerFrame::Hello(_)));
        socket
    }

    async fn project(&self, path: &Path) -> Project {
        let project = Project {
            id: "prj".into(),
            name: "Test".into(),
            path: path.to_str().unwrap().into(),
            is_git: false,
            default_branch: None,
            missing: false,
            position: 0,
            pinned: false,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            actions: Vec::new(),
            scratch: false,
            agent_browser: None,
        };
        self.app.store.project_save(&project).await.unwrap();
        project
    }
}

struct Socket(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Socket {
    async fn next(&mut self) -> Option<Message> {
        timeout(SOON, self.0.next()).await.unwrap()?.ok()
    }

    async fn frame(&mut self) -> ServerFrame {
        loop {
            match self.next().await {
                Some(Message::Text(text)) => return serde_json::from_str(&text).unwrap(),
                Some(Message::Ping(_)) => {}
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    async fn call(&mut self, id: u64, call: impl Rpc) {
        let call = call.into_call();
        let text = serde_json::to_string(&ClientFrame { id, call }).unwrap();
        self.0.send(Message::text(text)).await.unwrap();
    }

    async fn reply(&mut self) -> (u64, Outcome) {
        loop {
            if let ServerFrame::Reply { id, outcome } = self.frame().await {
                return (id, outcome);
            }
        }
    }

    /// Reads until the server closes, and returns its code.
    async fn close_code(&mut self) -> Option<u16> {
        loop {
            match self.next().await {
                Some(Message::Close(frame)) => return frame.map(|frame| frame.code.into()),
                Some(_) => {}
                None => return None,
            }
        }
    }
}

fn refused(outcome: &Outcome, code: ErrorCode) -> bool {
    matches!(outcome, Outcome::Err(error) if error.code == code)
}

#[tokio::test]
async fn pairing_gives_a_session_that_logout_ends() {
    let server = TestServer::start().await;
    assert_eq!(server.send("GET /healthz", &[], b"").await.status, 200);
    assert_eq!(server.send("GET /api/session", &[], b"").await.status, 401);

    let code = server.code(Access::Full).await;
    let origin = server.origin();
    let paired = server
        .pair(&code.to_lowercase(), &[("Origin", &origin)])
        .await;
    assert_eq!(paired.status, 200);
    let body: PairResponse = paired.json();
    assert_eq!((body.device.name.as_str(), body.token), ("Test", None));
    let set = paired.header("set-cookie").unwrap();
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict") && !set.contains("Secure"));
    let cookie = set.split(';').next().unwrap();

    let session = server
        .send("GET /api/session", &[("Cookie", cookie)], b"")
        .await;
    let info: SessionInfo = session.json();
    assert_eq!(info.device.id, body.device.id);
    assert!(info.device.current);
    assert_eq!(session.header("cache-control"), Some("no-store"));
    assert_eq!(session.header("x-content-type-options"), Some("nosniff"));

    assert_eq!(
        server.pair(&code, &[]).await.status,
        403,
        "a code works once"
    );

    // Another site cannot log the user out.
    for foreign in [
        vec![],
        vec![("Origin", "http://evil.example")],
        vec![("Origin", "null")],
    ] {
        let headers = [vec![("Cookie", cookie)], foreign].concat();
        assert_eq!(
            server.send("POST /api/logout", &headers, b"").await.status,
            403
        );
    }
    let headers = [("Cookie", cookie), ("Origin", &origin)];
    let out = server.send("POST /api/logout", &headers, b"").await;
    assert_eq!(out.status, 204);
    assert!(out.header("set-cookie").unwrap().contains("Max-Age=0"));
    let after = server
        .send("GET /api/session", &[("Cookie", cookie)], b"")
        .await;
    assert_eq!(after.status, 401);
}

#[tokio::test]
async fn a_server_proves_that_it_wrote_its_file() {
    let server = TestServer::start().await;
    let challenge = config::new_challenge();
    let path = format!("GET /api/proof/{challenge}");
    let answer = server.send(&path, &[], b"").await;
    let token = server.app.auth.local_token();
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body, config::proof(token, &challenge).as_bytes());
    assert_ne!(answer.body, config::proof("dead", &challenge).as_bytes());
}

#[tokio::test]
async fn bearer_tokens_work_without_an_origin() {
    let server = TestServer::start().await;
    let code = server.code(Access::Full).await;
    let body = json!({ "code": code, "device_name": "CLI" }).to_string();
    let json = ("Content-Type", "application/json");
    let paired = server
        .send("POST /api/pair?token=1", &[json], body.as_bytes())
        .await;
    assert_eq!(paired.header("set-cookie"), None);
    let token = paired.json::<PairResponse>().token.unwrap();
    assert_eq!(token.len(), 64);

    let ping = serde_json::to_vec(&Ping {}.into_call()).unwrap();
    let local = server.app.auth.local_token().to_owned();
    for token in [&token, &local] {
        let bearer = format!("Bearer {token}");
        let headers = [json, ("Authorization", bearer.as_str())];
        let answer = server.send("POST /api/call", &headers, &ping).await;
        assert_eq!(answer.json::<Outcome>(), Outcome::Ok(Value::Null));
        let garbage = server.send("POST /api/call", &headers, b"{").await;
        assert_eq!(garbage.status, 400);
        // A choice that only a newer client knows never reaches the call.
        let config = json!({ "agent": "claude", "mode": "later" });
        let params = json!({ "id": "t", "patch": { "config": config } });
        let newer = json!({ "method": "thread_update", "params": params }).to_string();
        let answer = server
            .send("POST /api/call", &headers, newer.as_bytes())
            .await;
        let Outcome::Err(error) = answer.json() else {
            panic!("the call was made")
        };
        assert_eq!(error.code, ErrorCode::Invalid);
        assert!(error.message.contains("older than the app"), "{error}");
    }
    let wrong = [json, ("Authorization", "Bearer 00")];
    assert_eq!(
        server.send("POST /api/call", &wrong, &ping).await.status,
        401
    );
    // This route is not for browsers, not even paired ones.
    let cookie = server.cookie(Access::Full).await;
    let origin = server.origin();
    let browser = [json, ("Cookie", cookie.as_str()), ("Origin", &origin)];
    assert_eq!(
        server.send("POST /api/call", &browser, &ping).await.status,
        401
    );
}

#[tokio::test]
async fn a_proxy_with_https_gets_a_secure_cookie() {
    let server = TestServer::with(socket::Timing::default(), &["crew.example.com"]).await;
    let code = server.code(Access::Full).await;
    let headers = [
        ("Host", "crew.example.com"),
        ("Origin", "https://crew.example.com"),
    ];
    let paired = server.pair(&code, &headers).await;
    assert_eq!(paired.status, 200);
    assert!(paired.header("set-cookie").unwrap().ends_with("; Secure"));
}

#[tokio::test]
async fn a_password_asked_by_a_proxy_does_not_hide_the_session() {
    let server = TestServer::with(socket::Timing::default(), &["crew.example.com"]).await;
    let cookie = server.cookie(Access::Full).await;
    let basic = ("Authorization", "Basic b3duZXI6cHc=");
    let host = ("Host", "crew.example.com");
    let paired = ("Cookie", cookie.as_str());
    let session = async |headers: &[(&str, &str)]| {
        let answer = server.send("GET /api/session", headers, b"").await;
        answer.status
    };
    assert_eq!(session(&[host, basic, paired]).await, 200);
    assert_eq!(session(&[host, basic]).await, 401);
    // A bearer token that is wrong does not fall back to the cookie.
    let wrong = ("Authorization", "Bearer 00");
    assert_eq!(session(&[host, wrong, paired]).await, 401);

    // The cookie still counts for our own page only.
    let logout = async |origin: Option<&str>| {
        let mut headers = vec![host, basic, paired];
        headers.extend(origin.map(|origin| ("Origin", origin)));
        server.send("POST /api/logout", &headers, b"").await.status
    };
    assert_eq!(logout(None).await, 403);
    assert_eq!(logout(Some("https://evil.example")).await, 403);
    assert_eq!(logout(Some("https://crew.example.com")).await, 204);
}

#[tokio::test]
async fn foreign_hosts_are_refused_everywhere() {
    let server = TestServer::start().await;
    for path in ["/", "/healthz", "/api/session", "/ws", "/app.js"] {
        let answer = server
            .send(&format!("GET {path}"), &[("Host", "evil.example")], b"")
            .await;
        assert_eq!(answer.status, 403, "{path}");
    }
    let no_host = server.raw(b"GET / HTTP/1.0\r\n\r\n").await;
    assert_eq!(no_host.status, 403);
    for origin in ["http://evil.example", "evil"] {
        let error = Auth::create_pairing(&server.app, origin, Access::Full, None).await;
        assert_eq!(error.unwrap_err().code, ErrorCode::Invalid);
    }
}

#[tokio::test]
async fn guessing_codes_is_stopped_without_keeping_a_valid_code_out() {
    let server = TestServer::start().await;
    let guesses = (0..15).map(|_| server.pair("0000-0000-0000", &[]));
    let answers = futures_util::future::join_all(guesses).await;
    let with = |status| answers.iter().filter(|a| a.status == status).count();
    assert_eq!((with(403), with(429)), (10, 5));
    let blocked = server.pair("0000-0000-0000", &[]).await;
    assert_eq!(blocked.status, 429);
    // Everybody behind a proxy has this address, the owner too.
    let code = server.code(Access::Full).await;
    assert_eq!(server.pair(&code, &[]).await.status, 200);
    assert_eq!(server.pair(&code, &[]).await.status, 429, "used");
    let wait: u64 = blocked.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=300).contains(&wait));
}

#[tokio::test]
async fn the_page_and_its_files_are_served_compressed_and_hardened() {
    let server = TestServer::start().await;
    let page = server.send("GET /thread/x", &[], b"").await;
    assert_eq!(page.status, 200);
    let policy = page.header("content-security-policy").unwrap();
    assert!(policy.contains("'wasm-unsafe-eval' 'sha256-"), "{policy}");
    assert_eq!(page.header("x-frame-options"), Some("DENY"));
    let small = server
        .send("GET /app.js", &[("Accept-Encoding", "gzip, br")], b"")
        .await;
    assert_eq!(small.header("content-encoding"), Some("br"));
    assert!(small.body.len() < 2000);
    assert_eq!(server.send("GET /api/unknown", &[], b"").await.status, 404);
    assert_eq!(server.send("POST /", &[], b"").await.status, 405);
}

#[tokio::test]
async fn attachments_are_limited_sniffed_and_served_safely() {
    let server = TestServer::start().await;
    let origin = server.origin();
    let cookie = server.cookie(Access::Full).await;
    let auth = [("Cookie", cookie.as_str()), ("Origin", &origin)];
    let line = "POST /api/attachments?name=..%2F%C3%A9.html";

    let html = [auth.as_slice(), &[("Content-Type", "text/html")]].concat();
    let answer = server.send(line, &html, b"<script>").await;
    let file: Attachment = answer.json();
    assert_eq!(
        (file.name.as_str(), file.mime.as_str(), file.size),
        ("é.html", "text/html", 8)
    );
    let path = format!("GET /api/attachments/{}", file.id);
    let served = server.send(&path, &auth, b"").await;
    assert_eq!(served.body, b"<script>");
    assert_eq!(
        served.header("content-type"),
        Some("application/octet-stream")
    );
    assert!(
        served
            .header("content-disposition")
            .unwrap()
            .starts_with("attachment")
    );
    assert!(
        served
            .header("content-security-policy")
            .unwrap()
            .contains("sandbox")
    );
    assert_eq!(server.send(&path, &[], b"").await.status, 401);

    let png = server
        .send("POST /api/attachments", &auth, b"\x89PNG\r\n\x1a\n")
        .await;
    let png: Attachment = png.json();
    assert_eq!(
        (png.name.as_str(), png.mime.as_str()),
        ("file", "image/png")
    );
    let path = format!("GET /api/attachments/{}", png.id);
    let served = server.send(&path, &auth, b"").await;
    assert_eq!(served.header("content-type"), Some("image/png"));

    let biggest = vec![b'x'; MAX_ATTACHMENT_BYTES];
    assert_eq!(server.send(line, &auth, &biggest).await.status, 200);
    let too_big = vec![b'x'; MAX_ATTACHMENT_BYTES + 1];
    assert_eq!(server.send(line, &auth, &too_big).await.status, 413);
    assert_eq!(server.send(line, &auth, b"").await.status, 400);
    assert_eq!(
        server.send(line, &[("Cookie", &cookie)], b"x").await.status,
        403
    );
    assert_eq!(server.send(line, &[], b"x").await.status, 403);
    for id in ["unknown", "..%2F..%2Fdata%2Frustycrew.sqlite"] {
        let answer = server
            .send(&format!("GET /api/attachments/{id}"), &auth, b"")
            .await;
        assert_eq!(answer.status, 404, "{id}");
    }
    assert_eq!(files(&server), 3);
}

fn files(server: &TestServer) -> usize {
    std::fs::read_dir(server.app.config.attachments())
        .unwrap()
        .count()
}

/// The size is not announced, so the limit applies while the bytes arrive.
#[tokio::test]
async fn unfinished_and_oversized_streams_leave_no_file() {
    let server = TestServer::start().await;
    let cookie = server.cookie(Access::Full).await;
    let head = format!(
        "POST /api/attachments HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nCookie: {cookie}\r\n\
         Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        server.address
    );
    let mut request = head.clone().into_bytes();
    let megabyte = [b"100000\r\n".as_slice(), &vec![b'x'; 0x100000], b"\r\n"].concat();
    for _ in 0..21 {
        request.extend_from_slice(&megabyte);
    }
    request.extend_from_slice(b"0\r\n\r\n");
    assert_eq!(server.raw(&request).await.status, 413);

    let mut stream = TcpStream::connect(server.address).await.unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(b"5\r\nhello\r\n").await.unwrap();
    until_true(|| files(&server) == 1).await;
    drop(stream);
    until_true(|| files(&server) == 0).await;
}

async fn until_true(mut condition: impl FnMut() -> bool) {
    let waiting = async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(SOON, waiting).await.expect("never became true");
}

#[tokio::test]
async fn sockets_need_a_session_and_our_own_origin() {
    let server = TestServer::start().await;
    let cookie = server.cookie(Access::Full).await;
    let own = server.origin();
    let port = server.address.port();
    let localhost = format!("http://localhost:{port}");
    for (cookie, origin, status) in [
        ("a=b", own.as_str(), 401),
        (&cookie, "http://evil.example", 403),
        (&cookie, "null", 403),
        (&cookie, "", 403),
        (&cookie, &localhost, 403),
    ] {
        let refused = server.connect(cookie, origin).await.err();
        assert_eq!(refused, Some(status), "{origin:?}");
    }
    let mut socket = server.connect(&cookie, &own).await.unwrap();
    let ServerFrame::Hello(hello) = socket.frame().await else {
        panic!("the first frame must be Hello")
    };
    assert_eq!(hello.protocol, PROTOCOL_VERSION);
    assert_eq!(hello.agents.len(), 5);
}

#[tokio::test]
async fn a_client_can_come_back_with_the_same_session() {
    let server = TestServer::start().await;
    let cookie = server.cookie(Access::Full).await;
    for _ in 0..3 {
        let mut socket = server.connect(&cookie, &server.origin()).await.unwrap();
        assert!(matches!(socket.frame().await, ServerFrame::Hello(_)));
        socket.call(1, Ping {}).await;
        assert_eq!(socket.reply().await, (1, Outcome::Ok(Value::Null)));
    }
    let first = ClientId(1);
    until_true(|| server.app.hub.waiting(first).is_none()).await;
}

fn message(thread: &str, sleep: u64) -> MessageSend {
    MessageSend {
        thread_id: thread.into(),
        client_key: "k".into(),
        message: MessageInput {
            text: sleep.to_string(),
            ..MessageInput::default()
        },
        delivery: Delivery::Queue,
    }
}

#[tokio::test]
async fn messages_of_a_thread_keep_their_order_and_others_do_not_wait() {
    let server = TestServer::start().await;
    let mut socket = server.socket(Access::Full).await;
    for (id, sleep) in [(1, 300), (2, 20), (3, 0)] {
        socket.call(id, message("a", sleep)).await;
    }
    socket.call(4, message("b", 0)).await;
    socket.call(5, Ping {}).await;
    let mut order = Vec::new();
    for _ in 0..5 {
        order.push(socket.reply().await.0);
    }
    let position = |id| order.iter().position(|other| *other == id).unwrap();
    assert!(
        position(1) < position(2) && position(2) < position(3),
        "{order:?}"
    );
    assert!(
        position(4) < position(1) && position(5) < position(1),
        "{order:?}"
    );
}

#[tokio::test]
async fn read_only_devices_can_look_but_not_touch() {
    let server = TestServer::start().await;
    let cookie = server.cookie(Access::ReadOnly).await;
    let mut socket = server.connect(&cookie, &server.origin()).await.unwrap();
    let ServerFrame::Hello(hello) = socket.frame().await else {
        panic!("not a hello")
    };
    assert_eq!(hello.access, Access::ReadOnly);
    socket.call(1, message("a", 0)).await;
    let id = TerminalId::new("t");
    socket.call(2, TerminalAttach { id }).await;
    // Changes nothing, but tells about other devices.
    socket.call(3, DevicesList {}).await;
    for _ in 0..3 {
        assert!(refused(&socket.reply().await.1, ErrorCode::Forbidden));
    }
    socket.call(4, ThreadSubscribe { id: "a".into() }).await;
    assert!(matches!(socket.reply().await, (4, Outcome::Ok(_))));

    let headers = [("Cookie", cookie.as_str()), ("Origin", &server.origin())];
    let upload = server.send("POST /api/attachments", &headers, b"x").await;
    assert_eq!(upload.status, 403);
    assert_eq!(files(&server), 0);
}

#[tokio::test]
async fn no_change_overtakes_the_snapshot_it_follows() {
    let server = TestServer::start().await;
    let mut socket = server.socket(Access::Full).await;
    for round in 0..2 {
        // The second time, changes of the first subscription still flow.
        socket.call(round, ThreadSubscribe { id: "t".into() }).await;
        let ServerFrame::Reply {
            outcome: Outcome::Ok(view),
            ..
        } = socket.frame().await
        else {
            panic!("a change came before the reply")
        };
        let seq = view["seq"].as_u64().unwrap();
        for next in seq + 1..=seq + 3 {
            let frame = socket.frame().await;
            assert!(
                matches!(frame, ServerFrame::Thread { seq, .. } if seq == next),
                "{frame:?}"
            );
        }
    }
}

#[tokio::test]
async fn bad_messages_are_answered_when_possible() {
    let server = TestServer::start().await;
    let mut socket = server.socket(Access::Full).await;
    let unknown = r#"{"id":7,"call":{"method":"fly","params":{}}}"#;
    socket.0.send(Message::text(unknown)).await.unwrap();
    let (id, outcome) = socket.reply().await;
    assert!(id == 7 && refused(&outcome, ErrorCode::Invalid));

    // A bug in one call ends neither the connection nor its lane.
    let thread_id = ThreadId::new("t");
    socket.call(8, SessionRestart { thread_id }).await;
    assert!(refused(&socket.reply().await.1, ErrorCode::Internal));
    socket.call(9, Ping {}).await;
    assert_eq!(socket.reply().await, (9, Outcome::Ok(Value::Null)));

    socket.0.send(Message::text("noise")).await.unwrap();
    assert_eq!(socket.close_code().await, Some(1002));
    let mut socket = server.socket(Access::Full).await;
    socket.0.send(Message::binary(vec![1])).await.unwrap();
    assert_eq!(socket.close_code().await, Some(1002));
    let mut socket = server.socket(Access::Full).await;
    let _ = socket
        .0
        .send(Message::text("x".repeat(9 * 1024 * 1024)))
        .await;
    assert!(matches!(socket.close_code().await, Some(1009) | None));
}

#[tokio::test]
async fn revoking_a_device_closes_its_sockets_only() {
    let server = TestServer::start().await;
    let mut kept = server.socket(Access::Full).await;
    let mut dropped = server.socket(Access::Full).await;
    dropped.call(1, DevicesList {}).await;
    let (_, Outcome::Ok(devices)) = dropped.reply().await else {
        panic!("refused")
    };
    let id: DeviceId = serde_json::from_value(devices[0]["id"].clone()).unwrap();
    Auth::revoke(&server.app, &id).await.unwrap();
    assert_eq!(dropped.close_code().await, Some(4401));
    let again = Auth::revoke(&server.app, &id).await.unwrap_err();
    assert_eq!(again.code, ErrorCode::NotFound);
    kept.call(2, Ping {}).await;
    assert_eq!(kept.reply().await.0, 2);
}

#[tokio::test]
async fn a_revoked_device_leaves_no_pairing_code_behind() {
    let server = TestServer::start().await;
    let mut socket = server.socket(Access::Full).await;
    let create = PairingCreate {
        origin: server.origin(),
        access: Access::Full,
    };
    socket.call(1, create.clone()).await;
    let (_, Outcome::Ok(pairing)) = socket.reply().await else {
        panic!("refused")
    };
    let owner = server.code(Access::Full).await;
    let devices = server.app.store.devices().await.unwrap();
    Auth::revoke(&server.app, &devices[0].id).await.unwrap();
    let code = pairing["code"].as_str().unwrap();
    assert_eq!(server.pair(code, &[]).await.status, 403);
    assert_eq!(server.pair(&owner, &[]).await.status, 200);

    // The command line is no device of the store, and its codes work.
    let bearer = format!("Bearer {}", server.app.auth.local_token());
    let headers = [
        ("Content-Type", "application/json"),
        ("Authorization", bearer.as_str()),
    ];
    let call = serde_json::to_vec(&create.into_call()).unwrap();
    let answer = server.send("POST /api/call", &headers, &call).await;
    let Outcome::Ok(pairing) = answer.json() else {
        panic!("refused")
    };
    let code = pairing["code"].as_str().unwrap();
    assert_eq!(server.pair(code, &[]).await.status, 200);
}

#[tokio::test]
async fn answers_nobody_reads_hold_back_the_next_calls() {
    const CALLS: u64 = 400;
    let server = TestServer::start().await;
    let mut socket = server.socket(Access::ReadOnly).await;
    let page = ItemsBefore {
        thread_id: "t".into(),
        ordinal: 0,
        limit: 500,
    };
    for id in 1..=CALLS {
        socket.call(id, page.clone()).await;
    }
    let ran = async || server.app.hub.gate(&page.thread_id).await.seq();
    let mut before = 0;
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let now = ran().await;
        if now > 0 && now == before {
            break;
        }
        before = now;
    }
    // 256, and the few answers that fit in the network buffers.
    assert!((256..320).contains(&before), "{before} calls ran");
    // Reading them lets the others run.
    for _ in 0..CALLS {
        assert!(matches!(socket.reply().await.1, Outcome::Ok(_)));
    }
    assert_eq!(ran().await, CALLS);
}

#[tokio::test]
async fn revoking_stops_the_calls_of_a_client_that_no_longer_reads() {
    let server = TestServer::start().await;
    let mut socket = server.socket(Access::Full).await;
    let client = ClientId(1);
    // More than the network buffers hold, so the server is stuck writing.
    for _ in 0..crate::hub::CLIENT_BUFFER {
        server.app.hub.shell(ShellChange::ThreadRemoved {
            id: "x".repeat(20_000).as_str().into(),
        });
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(server.app.hub.waiting(client).unwrap() > 0);

    let devices = server.app.store.devices().await.unwrap();
    // Each one publishes three changes, then waits 50 ms before the next may start.
    let thread = ThreadId::new("t");
    let seq = async || server.app.hub.gate(&thread).await.seq();
    for id in 1..=20 {
        let id_of_thread = thread.clone();
        socket.call(id, ThreadSubscribe { id: id_of_thread }).await;
    }
    while seq().await == 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    Auth::revoke(&server.app, &devices[0].id).await.unwrap();
    let before = seq().await;
    assert!(before < 60, "every call had already run");

    let call = ThreadSubscribe { id: thread.clone() }.into_call();
    let text = serde_json::to_string(&ClientFrame { id: 9, call }).unwrap();
    // Fails when the server has already closed the connection, which is as good.
    let _ = socket.0.send(Message::text(text)).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(seq().await, before);
}

#[tokio::test]
async fn revoking_stops_the_calls_a_closed_socket_left_behind() {
    let server = TestServer::start().await;
    let mut socket = server.socket(Access::Full).await;
    let thread = ThreadId::new("t");
    let seq = async || server.app.hub.gate(&thread).await.seq();
    let devices = server.app.store.devices().await.unwrap();
    // Each one publishes three changes, then waits 50 ms before the next may start.
    for id in 1..=20 {
        let id_of_thread = thread.clone();
        socket.call(id, ThreadSubscribe { id: id_of_thread }).await;
    }
    while seq().await == 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    drop(socket);
    until_true(|| server.app.hub.waiting(ClientId(1)).is_none()).await;
    // They go on without their socket…
    let closed_at = seq().await;
    while seq().await == closed_at {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    // …but not without their device.
    Auth::revoke(&server.app, &devices[0].id).await.unwrap();
    let before = seq().await;
    assert!(before < 60, "every call had already run");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(seq().await, before);
    assert!(server.app.auth.no_open_sockets());
}

#[tokio::test]
async fn a_client_that_lagged_gets_a_new_hello() {
    let server = TestServer::start().await;
    let mut socket = server.socket(Access::Full).await;
    let change = || ShellChange::ThreadRemoved {
        id: "x".repeat(20_000).as_str().into(),
    };
    for _ in 0..crate::hub::CLIENT_BUFFER * 3 {
        server.app.hub.shell(change());
    }
    while socket.frame().await != ServerFrame::Lagged {}
    assert!(matches!(socket.frame().await, ServerFrame::Hello(_)));
}

#[tokio::test]
async fn silent_clients_are_dropped_and_pings_keep_the_others() {
    let timing = socket::Timing::quick(Duration::from_millis(50), Duration::from_millis(300));
    let server = TestServer::with(timing, &[]).await;
    let mut answering = server.socket(Access::Full).await;
    let silent = server.socket(Access::Full).await;
    let silent_id = ClientId(2);
    // Reading is what sends pongs, so only one of them shows signs of life.
    let mut pings = 0;
    let alive = async {
        while pings < 16 {
            pings += usize::from(matches!(answering.next().await, Some(Message::Ping(_))));
        }
    };
    alive.await;
    assert!(server.app.hub.waiting(silent_id).is_none());
    drop(silent);
    answering.call(1, Ping {}).await;
    assert_eq!(answering.reply().await.0, 1);
}

#[tokio::test]
async fn stopping_tells_clients() {
    let server = TestServer::start().await;
    let mut socket = server.socket(Access::Full).await;
    server.stop.send(true).unwrap();
    assert_eq!(socket.close_code().await, Some(1001));
}

#[tokio::test]
async fn agents_reach_their_tools_with_their_token_only() {
    let server = TestServer::start().await;
    let token = server.app.auth.mcp_token(&"t".into());
    let bearer = format!("Bearer {token}");
    let json = ("Content-Type", "application/json");
    let auth = ("Authorization", bearer.as_str());
    let request = br#"{"jsonrpc":"2.0","id":1,"method":"no/such/method"}"#;
    let answer = server.send("POST /mcp", &[json, auth], request).await;
    assert_eq!(answer.status, 200);
    assert_eq!(answer.json::<Value>()["id"], 1);
    let note = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    assert_eq!(
        server.send("POST /mcp", &[json, auth], note).await.status,
        202
    );
    let garbage = server.send("POST /mcp", &[json, auth], b"{").await;
    assert_eq!(
        (garbage.status, &garbage.json::<Value>()["error"]["code"]),
        (400, &json!(-32700))
    );
    assert_eq!(server.send("GET /mcp", &[auth], b"").await.status, 405);
    assert_eq!(server.send("POST /mcp", &[json], request).await.status, 401);
    let foreign = [json, auth, ("Origin", "http://evil.example")];
    assert_eq!(
        server.send("POST /mcp", &foreign, request).await.status,
        403
    );
    // Neither credential opens the other door.
    assert_eq!(
        server.send("GET /api/session", &[auth], b"").await.status,
        401
    );
    let local = format!("Bearer {}", server.app.auth.local_token());
    let local = [json, ("Authorization", local.as_str())];
    assert_eq!(server.send("POST /mcp", &local, request).await.status, 401);
    server.app.auth.mcp_revoke(&"t".into());
    assert_eq!(
        server
            .send("POST /mcp", &[json, auth], request)
            .await
            .status,
        401
    );
}

#[tokio::test]
async fn terminal_output_follows_its_replay_without_gap() {
    let server = TestServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let project = server.project(folder.path()).await;
    let mut socket = server.socket(Access::Full).await;
    let open = TerminalOpen {
        project_id: project.id,
        thread_id: None,
        cols: 80,
        rows: 24,
        command: Some(
            "i=0; while [ $i -lt 2000 ]; do echo line-$i-é; i=$((i+1)); done; exit 3".into(),
        ),
    };
    socket.call(1, open).await;
    let (_, Outcome::Ok(info)) = socket.reply().await else {
        panic!("could not open")
    };
    let id = TerminalId::new(info["id"].as_str().unwrap());
    socket.call(2, TerminalAttach { id }).await;

    let decode = |data: &str| {
        use base64::{Engine, engine::general_purpose::STANDARD};
        STANDARD.decode(data).unwrap()
    };
    let mut seen = Vec::new();
    let mut end = None;
    let code = loop {
        match socket.frame().await {
            ServerFrame::Reply {
                outcome: Outcome::Ok(replay),
                ..
            } => {
                let replay: TerminalReplay = serde_json::from_value(replay).unwrap();
                assert_eq!(replay.offset, 0);
                seen = decode(&replay.data);
                end = Some(seen.len() as u64);
            }
            ServerFrame::Terminal {
                event: TerminalEvent::Output { offset, data },
                ..
            } => {
                assert_eq!(
                    Some(offset),
                    end,
                    "output must continue where the last ended"
                );
                seen.extend(decode(&data));
                end = Some(seen.len() as u64);
            }
            ServerFrame::Terminal {
                event: TerminalEvent::Exited { code },
                ..
            } => break code,
            ServerFrame::Shell { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    };
    assert_eq!(code, 3);
    let text = String::from_utf8_lossy(&seen);
    assert!(text.contains("line-0-é\r\n") && text.contains("line-1999-é\r\n"));
}

#[tokio::test]
async fn a_project_icon_is_served_to_paired_devices_inside_a_sandbox() {
    let server = TestServer::start().await;
    let folder = tempfile::tempdir().unwrap();
    let project = server.project(folder.path()).await;
    let path = format!("GET /api/projects/{}/icon", project.id);
    assert_eq!(server.send(&path, &[], b"").await.status, 401);

    let cookie = server.cookie(Access::ReadOnly).await;
    let auth = [("Cookie", cookie.as_str())];
    let none = server.send(&path, &auth, b"").await;
    assert_eq!(none.status, 404);
    let unknown = server.send("GET /api/projects/nope/icon", &auth, b"").await;
    assert_eq!(unknown.status, 404);

    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";
    std::fs::create_dir(folder.path().join("public")).unwrap();
    std::fs::write(folder.path().join("public/favicon.svg"), svg).unwrap();
    let icon = server.send(&path, &auth, b"").await;
    assert_eq!(icon.status, 200);
    assert_eq!(icon.body, svg.as_bytes());
    assert_eq!(icon.header("content-type"), Some("image/svg+xml"));
    assert_eq!(icon.header("x-content-type-options"), Some("nosniff"));
    let policy = icon.header("content-security-policy").unwrap();
    assert!(
        policy.contains("sandbox") && policy.contains("default-src 'none'"),
        "{policy}"
    );
}

#[tokio::test]
async fn a_socket_from_loopback_is_marked_local_and_the_mark_dies_with_it() {
    let server = TestServer::start().await;
    let cookie = server.cookie(Access::Full).await;
    let mut socket = server.connect(&cookie, &server.origin()).await.unwrap();
    assert!(matches!(socket.frame().await, ServerFrame::Hello(_)));
    assert!(
        server.app.hub.is_local(ClientId(1)),
        "loopback to a loopback host name"
    );
    assert!(!server.app.hub.is_local(ClientId(2)), "nobody else is");
    drop(socket);
    let started = std::time::Instant::now();
    while server.app.hub.is_local(ClientId(1)) {
        assert!(started.elapsed() < SOON, "the mark outlived the connection");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // A client that is not connected cannot be marked.
    server.app.hub.mark_local(ClientId(1));
    assert!(!server.app.hub.is_local(ClientId(1)));
}

#[tokio::test]
async fn a_server_on_every_address_also_has_the_one_of_this_machine() {
    let mut listeners = Listeners::bind("0.0.0.0:0".parse().unwrap()).await.unwrap();
    let port = listeners.local_addr().unwrap().port();
    let local = SocketAddr::from(([127, 0, 0, 1], port));
    let (client, (_, peer)) = tokio::join!(TcpStream::connect(local), listeners.accept());
    assert_eq!(client.unwrap().local_addr().unwrap(), peer);
    let error = listen(local).await.unwrap_err();
    assert!(error.to_string().contains("choose one with --port"));
}

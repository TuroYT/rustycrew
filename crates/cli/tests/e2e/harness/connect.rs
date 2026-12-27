//! The real `rustycrew-connect`, a browser that is signed in there, and a client that reaches
//! machines through it.

use super::{Answer, PATIENCE, World, agent::built, eventually, http, server::Exit};
use futures_util::{SinkExt, StreamExt};
use p256::ecdsa::{self, SigningKey, signature::Signer};
use rustycrew_connect_api::{
    Machine,
    link::{LinkOffer, MachineList},
};
use rustycrew_peer::{Side, Versions, *};
use rustycrew_proto::{BrowserFrame, ClientFrame, Outcome, ServerFrame, rpc::Rpc};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs::File,
    io::Write,
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::OnceLock,
};
use tempfile::TempDir;
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error as WsError, Message, client::IntoClientRequest},
};

pub const PASSWORD: &str = "correct horse battery";

pub struct Connect {
    child: Child,
    dir: TempDir,
    /// `127.0.0.1:port`, the same after a restart.
    pub address: String,
}

impl Drop for Connect {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            let said = std::fs::read_to_string(self.dir.path().join("said")).unwrap_or_default();
            eprintln!("--- Connect said:\n{said}");
        }
    }
}

impl Connect {
    pub async fn start() -> Self {
        let port = {
            let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            free.local_addr().unwrap().port()
        };
        let address = format!("127.0.0.1:{port}");
        let dir = tempfile::tempdir().unwrap();
        let connect = Self {
            child: Self::spawn(&dir, &address),
            dir,
            address,
        };
        connect.ready().await;
        connect
    }

    fn spawn(dir: &TempDir, address: &str) -> Child {
        static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
        let program = PROGRAM.get_or_init(|| {
            let crates = ["connect", "connect/api", "peer", "proto", "platform"];
            built("rustycrew-connect", &crates)
        });
        let said = File::create(dir.path().join("said")).unwrap();
        let mut command = Command::new(program);
        command
            .args(["--url", &format!("http://{address}"), "--listen", address])
            .arg("--data")
            .arg(dir.path().join("data"))
            .stdin(Stdio::null())
            .stdout(said.try_clone().unwrap())
            .stderr(said);
        command.spawn().unwrap()
    }

    fn said(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("said")).unwrap()
    }

    async fn ready(&self) {
        let ready = || self.said().contains("listening on").then_some(());
        eventually("Connect to start", ready).await;
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// As when its computer loses power.
    pub fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }

    pub async fn start_again(&mut self) {
        self.child = Self::spawn(&self.dir, &self.address);
        self.ready().await;
    }

    /// The browser of a new owner.
    pub async fn owner(&self, name: &str) -> Browser {
        let said = self.said();
        let mut lines = said.lines().skip_while(|line| !line.contains("setup code"));
        let code = lines.nth(2).unwrap().trim();
        let form = json!({"code": code, "name": name, "password": PASSWORD, "browser": "Firefox"});
        self.enter("/api/setup", form).await
    }

    /// The browser of another account. Nothing in the program makes one yet.
    pub async fn member(&self, name: &str) -> Browser {
        let database = rusqlite::Connection::open(self.dir.path().join("data/connect.sqlite"));
        let made = database.unwrap().execute(
            "INSERT INTO accounts (id, name, password_hash, role, created_at)
             SELECT ?1, ?1, password_hash, 'member', 0 FROM accounts WHERE role = 'owner'",
            [name],
        );
        assert_eq!(made.unwrap(), 1);
        let form = json!({"name": name, "password": PASSWORD, "browser": "Firefox"});
        self.enter("/api/sign-in", form).await
    }

    async fn enter(&self, path: &str, form: Value) -> Browser {
        let mut browser = Browser {
            address: self.address.clone(),
            cookies: String::new(),
        };
        let entered = browser.send(&format!("POST {path}"), Some(form)).await;
        assert_eq!(entered.status, 204, "{entered:?}");
        browser.cookies = entered.cookies.join("; ");
        browser
    }
}

/// Signed in at a Connect server.
pub struct Browser {
    address: String,
    cookies: String,
}

impl Browser {
    pub async fn send(&self, what: &str, body: Option<Value>) -> Answer {
        let body = body.map_or(String::new(), |body| body.to_string());
        let (origin, cookies) = (&self.address, &self.cookies);
        let lines = format!("Origin: http://{origin}\r\nCookie: {cookies}\r\n");
        http::send(
            &self.address,
            what,
            &lines,
            "application/json",
            body.as_bytes(),
        )
        .await
    }

    pub async fn machines(&self) -> Vec<Machine> {
        self.list("").await.machines
    }

    async fn list(&self, known: &str) -> MachineList {
        let answer = self
            .send(&format!("GET /api/machines?known={known}"), None)
            .await;
        assert_eq!(answer.status, 200, "{answer:?}");
        answer.json()
    }

    /// The first list that is as wanted, told by the server when it changes.
    pub async fn sees(&self, what: &str, wanted: impl Fn(&[Machine]) -> bool) -> Vec<Machine> {
        let mut known = String::new();
        let found = async {
            loop {
                let list = self.list(&known).await;
                if wanted(&list.machines) {
                    return list.machines;
                }
                known = list.tag;
            }
        };
        let found = timeout(PATIENCE, found).await;
        found.unwrap_or_else(|_| panic!("the list never shows {what}"))
    }

    pub async fn offer(&self, code: &str) -> LinkOffer {
        self.send(&format!("GET /api/links/{code}"), None)
            .await
            .json()
    }

    /// Presses Add on the page of this code.
    pub async fn ask_for(&self, code: &str) -> Answer {
        let form = json!({"browser": "Firefox on Linux"});
        self.send(&format!("POST /api/links/{code}"), Some(form))
            .await
    }
}

/// `rustycrew connect link`, while somebody sits before it.
pub struct Linking {
    child: Child,
    keyboard: ChildStdin,
    stdout: PathBuf,
    stderr: PathBuf,
    pub code: String,
}

impl Linking {
    pub async fn start(world: &World, connect: &Connect) -> Self {
        let (stdout, stderr) = (world.path("link.out"), world.path("link.err"));
        let mut command = world.command(&["connect", "link", &connect.url()]);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(File::create(&stdout).unwrap())
            .stderr(File::create(&stderr).unwrap())
            .spawn()
            .unwrap();
        let keyboard = child.stdin.take().unwrap();
        let mut linking = Self {
            child,
            keyboard,
            stdout,
            stderr,
            code: String::new(),
        };
        linking.code = eventually("a code", || {
            let said = linking.said();
            let code = said.lines().find_map(|line| line.strip_prefix("Code: "));
            // Written before the line that follows it.
            code.filter(|_| said.contains("Open the link"))
                .map(str::to_owned)
        })
        .await;
        linking
    }

    pub fn said(&self) -> String {
        std::fs::read_to_string(&self.stdout).unwrap()
    }

    /// What to open in a browser.
    pub fn link(&self) -> String {
        let said = self.said();
        let link = said.lines().find(|line| line.contains("/add#"));
        link.expect("a link").to_owned()
    }

    /// What the terminal asks.
    pub async fn question(&self) -> String {
        eventually("the question", || {
            let said = self.said();
            let asked = said.lines().find(|line| line.contains("[y/N]"));
            asked.map(str::to_owned)
        })
        .await
    }

    pub async fn answer(mut self, answer: &str) -> Exit {
        writeln!(self.keyboard, "{answer}").unwrap();
        let ended = async {
            loop {
                if let Some(status) = self.child.try_wait().unwrap() {
                    return status;
                }
                tokio::time::sleep(super::POLL).await;
            }
        };
        let status = timeout(PATIENCE, ended).await.expect("the command ends");
        Exit {
            status,
            stdout: std::fs::read_to_string(&self.stdout).unwrap(),
            stderr: std::fs::read_to_string(&self.stderr).unwrap(),
        }
    }
}

/// A client with a key of its own, on a socket to Connect.
pub struct Phone {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    link: Link,
    key: SigningKey,
    seen: VecDeque<(u32, Event)>,
    /// Those that came before the answer to a call.
    pictures: VecDeque<(BrowserFrame, usize)>,
    /// The key that the machine proved to hold.
    pub machine: Option<MachineKey>,
}

impl Phone {
    /// `Err` with the HTTP status of the refusal.
    pub async fn dial(browser: &Browser, seed: u8) -> Result<Self, u16> {
        let url = format!("ws://{}/link/client", browser.address);
        let mut request = url.into_client_request().unwrap();
        let headers = request.headers_mut();
        let origin = format!("http://{}", browser.address);
        headers.insert("Origin", origin.parse().unwrap());
        headers.insert("Cookie", browser.cookies.parse().unwrap());
        let socket = match connect_async(request).await {
            Ok((socket, _)) => socket,
            Err(WsError::Http(answer)) => return Err(answer.status().as_u16()),
            Err(error) => panic!("{error}"),
        };
        let greeting = Greeting {
            versions: Versions::CURRENT,
            instance: [seed; 16],
            ping_every: 20,
        };
        Ok(Self {
            socket,
            link: Link::dial(Side::Client, greeting),
            key: SigningKey::from_slice(&[seed; 32]).unwrap(),
            seen: VecDeque::new(),
            pictures: VecDeque::new(),
            machine: None,
        })
    }

    /// Sends what it can and hears one message. `None` once the socket is closed.
    async fn step(&mut self) -> Option<()> {
        while let Some(frame) = self.link.poll_frame() {
            // Connect may have gone already; what it said is still to be read.
            let _ = self.socket.send(Message::binary(frame)).await;
        }
        let heard = timeout(PATIENCE, self.socket.next()).await;
        match heard.expect("something from Connect")? {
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

    /// The next event of a circuit, or `None` once the socket is closed.
    pub async fn next(&mut self, circuit: u32) -> Option<Event> {
        loop {
            if let Some(at) = self.seen.iter().position(|(of, _)| *of == circuit) {
                return self.seen.remove(at).map(|(_, event)| event);
            }
            self.step().await?;
        }
    }

    /// A whole handshake with a machine: the open circuit, or how it ended.
    pub async fn enter(&mut self, goal: Goal, machine: &str) -> Result<u32, Option<Event>> {
        let circuit = self.link.open(goal, machine).unwrap();
        loop {
            match self.next(circuit).await {
                Some(Event::Sign { challenge, machine }) => {
                    self.machine = Some(machine);
                    self.prove(circuit, challenge.message());
                }
                Some(Event::Open { .. }) => return Ok(circuit),
                end => return Err(end),
            }
        }
    }

    fn prove(&mut self, circuit: u32, challenge: &[u8]) {
        let signature: ecdsa::Signature = self.key.sign(challenge);
        let point = self.key.verifying_key().to_sec1_point(false);
        let proof = Proof {
            device: DeviceKey::from_bytes(point.as_bytes()).unwrap(),
            signature: Signature::from_raw(&signature.to_bytes()).unwrap(),
            about: b"Phone".to_vec(),
        };
        self.link.circuit(circuit).unwrap().prove(&proof).unwrap();
    }

    pub async fn call<R: Rpc>(&mut self, circuit: u32, call: R) -> R::Output {
        let frame = ClientFrame {
            id: 1,
            call: call.into_call(),
        };
        let bytes = serde_json::to_vec(&frame).unwrap();
        let open = self.link.circuit(circuit).unwrap();
        open.send(Lane::Main, bytes).unwrap();
        loop {
            match self.next(circuit).await {
                Some(Event::Message { bytes, .. }) => {
                    match serde_json::from_slice(&bytes).unwrap() {
                        ServerFrame::Reply {
                            outcome: Outcome::Ok(value),
                            ..
                        } => return serde_json::from_value(value).unwrap(),
                        ServerFrame::Reply { outcome, .. } => panic!("{outcome:?}"),
                        ServerFrame::Browser { frame, .. } => {
                            self.pictures.push_back((frame, bytes.len()));
                        }
                        _ => {}
                    }
                }
                other => panic!("{other:?}"),
            }
        }
    }

    /// The next picture of a page, and the size of the message that brought it.
    pub async fn picture(&mut self, circuit: u32) -> (BrowserFrame, usize) {
        if let Some(kept) = self.pictures.pop_front() {
            return kept;
        }
        loop {
            match self.next(circuit).await {
                Some(Event::Message { bytes, .. }) => {
                    if let ServerFrame::Browser { frame, .. } =
                        serde_json::from_slice(&bytes).unwrap()
                    {
                        return (frame, bytes.len());
                    }
                }
                other => panic!("{other:?}"),
            }
        }
    }

    /// How a circuit ends, whatever is said before. `None` when the socket went.
    pub async fn end(&mut self, circuit: u32) -> Option<CloseCode> {
        loop {
            if let Event::Closed(code) = self.next(circuit).await? {
                return Some(code);
            }
        }
    }
}

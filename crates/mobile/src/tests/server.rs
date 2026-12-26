//! The core against the server that people run.

use super::phone::{Phone, Screen};
use crate::*;
use rustycrew_proto::{
    Access, Attachment, ClientFrame, Hello, Outcome, PROTOCOL_VERSION, ServerFrame,
    rpc::{Ping, Rpc},
};
use rustycrew_server::{Config, Shared, auth::Auth, http::Server};
use tokio::sync::oneshot;

const MESSAGE: u8 = 1;
const HEAD: u8 = 2;
const BODY: u8 = 3;
const END: u8 = 4;

pub(super) struct Desk {
    pub app: Shared,
    pub address: String,
    /// The server stops when this is dropped.
    _stop: oneshot::Sender<()>,
    _home: tempfile::TempDir,
}

impl Desk {
    pub async fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        let bind = "127.0.0.1:0".parse().unwrap();
        let mut config = Config::new(home.path().join("data"), bind);
        config.server_name = "bureau été".into();
        let server = Server::bind(config).await.unwrap();
        let address = format!("http://{}", server.local_addr());
        let app = server.app.clone();
        let (stop, stopped) = oneshot::channel::<()>();
        tokio::spawn(server.run(async {
            let _ = stopped.await;
        }));
        Self {
            app,
            address,
            _stop: stop,
            _home: home,
        }
    }

    pub async fn code(&self, access: Access) -> PairingLink {
        let pairing = Auth::create_pairing(&self.app, &self.address, access, None)
            .await
            .unwrap();
        read_pairing_link(&pairing.url).unwrap()
    }

    pub async fn devices(&self) -> Vec<String> {
        let devices = self.app.store.devices().await.unwrap();
        devices.into_iter().map(|device| device.name).collect()
    }
}

pub(super) async fn hello(screen: &mut Screen) -> Hello {
    match serde_json::from_slice(&screen.frame(MESSAGE).await).unwrap() {
        ServerFrame::Hello(hello) => *hello,
        other => panic!("{other:?} came first"),
    }
}

pub(super) async fn reply(screen: &mut Screen, id: u64) -> Outcome {
    loop {
        match serde_json::from_slice(&screen.frame(MESSAGE).await).unwrap() {
            ServerFrame::Reply { id: of, outcome } if of == id => return outcome,
            _ => {}
        }
    }
}

fn frame(kind: u8, id: u32, bytes: &[u8]) -> Vec<u8> {
    [&[kind], id.to_be_bytes().as_slice(), bytes].concat()
}

#[tokio::test]
async fn a_phone_uses_a_real_machine() {
    let desk = Desk::start().await;
    let phone = Phone::new();
    let link = desk.code(Access::Full).await;
    let machine = phone.core.pair(link.clone(), false).await.unwrap();
    assert_eq!(machine.name, "bureau été");
    assert_eq!(machine.addresses, std::slice::from_ref(&desk.address));
    assert_eq!(desk.devices().await, ["Test phone"]);
    // The code is spent.
    let again = Phone::new().core.pair(link, false).await;
    assert_eq!(again, Err(CoreError::CodeRefused));

    let mut screen = phone.open(&machine).await;
    screen.opened().await;
    let greeting = hello(&mut screen).await;
    assert_eq!(greeting.protocol, PROTOCOL_VERSION);
    assert_eq!(greeting.access, Access::Full);

    let call = serde_json::to_vec(&ClientFrame {
        id: 7,
        call: Ping {}.into_call(),
    });
    screen.session.send([vec![MESSAGE], call.unwrap()].concat());
    assert!(matches!(reply(&mut screen, 7).await, Outcome::Ok(_)));

    // An attachment, there and back.
    let head = br#"{"method":"POST","path":"/api/attachments?name=note.txt"}"#;
    screen.session.send(frame(HEAD, 1, head));
    screen.session.send(frame(BODY, 1, "déjà".as_bytes()));
    screen.session.send(frame(END, 1, b""));
    let answer = screen.frame(HEAD).await;
    assert!(answer[4..].starts_with(br#"{"status":200"#));
    let sent: Attachment = serde_json::from_slice(&screen.frame(BODY).await[4..]).unwrap();
    screen.frame(END).await;
    let path = format!("/api/attachments/{}", sent.id.as_str());
    let head = format!(r#"{{"method":"GET","path":"{path}"}}"#);
    screen.session.send(frame(HEAD, 2, head.as_bytes()));
    screen.session.send(frame(END, 2, b""));
    assert_eq!(screen.frame(BODY).await[4..], *"déjà".as_bytes());

    // The page is loaded again.
    screen.session.reload();
    screen.opened().await;
    hello(&mut screen).await;
}

#[tokio::test]
async fn a_phone_revoked_on_a_real_machine_is_told_at_once() {
    let desk = Desk::start().await;
    let phone = Phone::new();
    let link = desk.code(Access::Full).await;
    let machine = phone.core.pair(link, false).await.unwrap();
    let mut screen = phone.open(&machine).await;
    screen.opened().await;
    let device = desk.app.store.devices().await.unwrap().remove(0);
    Auth::revoke(&desk.app, &device.id).await.unwrap();
    let SessionState::Ended { problem } = screen.settled().await else {
        panic!("the phone must not keep trying");
    };
    assert!(problem.contains("no longer approved on bureau été"));
    assert_eq!(
        phone.core.forget(machine.id).await,
        Ok(Forgotten::Everywhere)
    );
}

#[tokio::test]
async fn forgetting_removes_the_phone_from_a_real_machine() {
    let desk = Desk::start().await;
    let phone = Phone::new();
    // Also a phone that may only watch, which cannot ask for the addresses.
    for access in [Access::Full, Access::ReadOnly] {
        let link = desk.code(access).await;
        let machine = phone.core.pair(link, false).await.unwrap();
        assert_eq!(machine.addresses, std::slice::from_ref(&desk.address));
        let forgotten = phone.core.forget(machine.id).await;
        assert_eq!(forgotten, Ok(Forgotten::Everywhere));
        assert!(desk.devices().await.is_empty());
    }
}

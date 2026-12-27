use super::{
    machine::{CODE, Machine, until},
    phone::{Phone, Seen, device_key},
};
use crate::*;
use rustls::{ClientConfig, RootCertStore, ServerConfig, pki_types::PrivatePkcs8KeyDer};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

const MESSAGE: u8 = 1;
const HEAD: u8 = 2;
const BODY: u8 = 3;
const END: u8 = 4;
const RESET: u8 = 5;
const TAKEN: u8 = 6;

fn frame(kind: u8, id: u32, bytes: &[u8]) -> Vec<u8> {
    [&[kind], id.to_be_bytes().as_slice(), bytes].concat()
}

/// An address at which nothing listens.
async fn nowhere() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

#[tokio::test]
async fn a_phone_pairs_connects_and_talks() {
    let machine = Machine::start().await;
    machine.set(|now| {
        now.addresses = vec!["http://127.0.0.1:1".into(), "http://10.9.9.9:4577".into()];
    });
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    assert_eq!(paired.name, "desk");
    assert_eq!(
        paired.addresses,
        [machine.address.clone(), "http://10.9.9.9:4577".into()]
    );
    assert_eq!(phone.core.machines().await, std::slice::from_ref(&paired));
    assert_eq!(machine.now.lock().unwrap().device_names, ["Test phone"]);

    let mut screen = phone.open(&paired).await;
    // The address that does not answer does not hold back the one that does.
    assert_eq!(screen.opened().await, machine.address);
    assert_eq!(screen.frame(MESSAGE).await, b"hello");
    // The machine sends back on the terminals' lane what is not a call.
    screen.session.send([&[MESSAGE], "é".as_bytes()].concat());
    assert_eq!(screen.frame(MESSAGE).await, "é".as_bytes());
    // Nonsense is dropped and harms nothing.
    screen.session.send(vec![]);
    screen.session.send(vec![99, 1, 2]);
    screen.session.send(vec![MESSAGE, b'x']);
    assert_eq!(screen.frame(MESSAGE).await, b"x");

    screen.session.end();
    while screen.next().await.is_some() {}
}

#[tokio::test]
async fn the_list_and_the_keys_survive_a_restart_of_the_app() {
    let machine = Machine::start().await;
    let tls = socket::system_tls().unwrap();
    let first = Phone::with(tls.clone());
    let paired = first.pair(&machine.address, CODE).await.unwrap();
    let (keys, memory) = (first.keys.clone(), first.memory.clone());
    drop(first);
    let second = Phone::restarted(tls, keys, memory);
    assert_eq!(second.core.machines().await, std::slice::from_ref(&paired));
    second.open(&paired).await.opened().await;
}

#[tokio::test]
async fn wrong_codes_leave_nothing_behind() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let wrong = phone.pair(&machine.address, "AAAA-AAAA-AAAA").await;
    assert_eq!(wrong, Err(CoreError::CodeRefused));
    for bad in ["", "7K2M", "7K2M-9QXD-0HTR-1", "7K2M-9QXD-0HTU"] {
        assert_eq!(
            phone.pair(&machine.address, bad).await,
            Err(CoreError::BadCode)
        );
    }
    phone.pair(&machine.address, CODE).await.unwrap();
    // It worked once and does not again.
    let other = Phone::new();
    let used = other.pair(&machine.address, CODE).await;
    assert_eq!(used, Err(CoreError::CodeRefused));
    assert!(other.keys.held.lock().unwrap().is_empty());
    assert!(other.core.machines().await.is_empty());
}

#[tokio::test]
async fn an_approval_is_replaced_only_when_the_user_agrees() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let first = phone.pair(&machine.address, CODE).await.unwrap();
    let alias = || phone.keys.held.lock().unwrap().keys().next().cloned();
    let old = alias();
    machine.set(|now| now.codes = vec![CODE]);
    let asked = phone.pair(&machine.address, CODE).await;
    assert_eq!(asked, Err(CoreError::AlreadyPaired("desk".into())));
    assert_eq!(alias(), old);
    // The question did not use the code up.
    let second = phone
        .pair_again(&machine.address, CODE, true)
        .await
        .unwrap();
    assert_eq!(second.id, first.id);
    assert_eq!(phone.core.machines().await.len(), 1);
    assert_eq!(phone.keys.held.lock().unwrap().len(), 1);
    assert_ne!(alias(), old);
    phone.open(&second).await.opened().await;
}

#[tokio::test]
async fn failures_of_the_phone_are_said_and_repaired() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    *phone.keys.broken.lock().unwrap() = true;
    let failed = phone.pair(&machine.address, CODE).await;
    assert_eq!(failed, Err(CoreError::Keystore("no such key".into())));
    assert!(phone.keys.held.lock().unwrap().is_empty());
    *phone.keys.broken.lock().unwrap() = false;
    *phone.memory.full.lock().unwrap() = true;
    let failed = phone.pair(&machine.address, CODE).await;
    assert_eq!(failed, Err(CoreError::Storage("no space left".into())));
    assert!(phone.core.machines().await.is_empty());
    assert!(phone.keys.held.lock().unwrap().is_empty());
}

#[tokio::test]
async fn places_that_are_no_machine_are_named() {
    let phone = Phone::new();
    let empty = nowhere().await;
    let error = phone.pair(&empty, CODE).await.unwrap_err();
    assert!(matches!(error, CoreError::Unreachable { .. }), "{error}");
    assert!(!error.to_string().contains("os error"), "{error}");

    let web = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", web.local_addr().unwrap());
    let answers = tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;
        // A tunnel whose machine is off.
        drop(web.accept().await.unwrap());
        for answer in ["404 Not Found", "503 Service Unavailable"] {
            let (mut tcp, _) = web.accept().await.unwrap();
            let answer = format!("HTTP/1.1 {answer}\r\ncontent-length: 0\r\n\r\n");
            tcp.write_all(answer.as_bytes()).await.unwrap();
            // The request has to be read, or the answer is lost with the connection.
            tokio::io::copy(&mut tcp, &mut tokio::io::sink()).await.ok();
        }
    });
    let error = phone.pair(&address, CODE).await.unwrap_err();
    assert!(matches!(error, CoreError::Unreachable { .. }), "{error}");
    let error = phone.pair(&address, CODE).await.unwrap_err();
    assert!(matches!(error, CoreError::NotAMachine { .. }), "{error}");
    let error = phone.pair(&address, CODE).await.unwrap_err();
    assert_eq!(error, CoreError::Busy(address));
    answers.abort();
}

#[tokio::test]
async fn a_machine_that_restarts_is_found_again() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let mut screen = phone.open(&paired).await;
    screen.opened().await;
    let stopped = machine.stop().await;
    assert!(matches!(
        screen.settled().await,
        SessionState::Waiting { .. }
    ));
    let _machine = stopped.start().await;
    screen.session.wake();
    screen.opened().await;
    assert_eq!(screen.frame(MESSAGE).await, b"hello");
}

#[tokio::test]
async fn another_machine_at_the_known_address_gets_nothing() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let impostor = machine.stop().await.replaced().await;
    impostor.set(|now| now.devices = vec![device_key(1)]);
    let mut screen = phone.open(&paired).await;
    let SessionState::Waiting { problem, .. } = screen.settled().await else {
        panic!("it must keep trying: the machine may come back");
    };
    assert!(problem.contains("Another machine answers"), "{problem}");
}

/// The same phone after a restart, with an address before the one that it knows.
async fn with_first_address(phone: Phone, first: &str, known: &str) -> Phone {
    let (keys, memory) = (phone.keys.clone(), phone.memory.clone());
    drop(phone);
    let saved = String::from_utf8(memory.bytes.lock().unwrap().take().unwrap()).unwrap();
    let changed = saved.replace(
        &format!("[\"{known}\"]"),
        &format!("[\"{first}\",\"{known}\"]"),
    );
    assert_ne!(changed, saved);
    *memory.bytes.lock().unwrap() = Some(changed.into());
    Phone::restarted(socket::system_tls().unwrap(), keys, memory)
}

#[tokio::test]
async fn an_address_that_accepts_and_says_nothing_does_not_hold_back_another() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let mute = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mute_address = format!("http://{}", mute.local_addr().unwrap());
    let phone = with_first_address(phone, &mute_address, &machine.address).await;
    assert_eq!(phone.open(&paired).await.opened().await, machine.address);
}

#[tokio::test]
async fn the_most_telling_failure_is_shown_when_every_address_fails() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let phone = with_first_address(phone, &nowhere().await, &machine.address).await;
    let _impostor = machine.stop().await.replaced().await;
    let SessionState::Waiting { problem, .. } = phone.open(&paired).await.settled().await else {
        panic!("nothing can be open");
    };
    assert!(problem.contains("Another machine answers"), "{problem}");
}

#[tokio::test]
async fn a_revoked_phone_is_told_and_stops_trying() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    machine.set(|now| now.devices.clear());
    let mut screen = phone.open(&paired).await;
    let SessionState::Ended { problem } = screen.settled().await else {
        panic!("a revoked phone must not keep trying");
    };
    assert!(problem.contains("no longer approved on desk"), "{problem}");
    assert!(screen.next().await.is_none());
}

#[tokio::test]
async fn a_page_that_is_loaded_again_starts_afresh_on_the_same_socket() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let mut screen = phone.open(&paired).await;
    screen.opened().await;
    assert_eq!(screen.frame(MESSAGE).await, b"hello");
    // Pairing, the page, and the question about addresses.
    until("the addresses were asked", async || {
        machine.now.lock().unwrap().connections == 3
    })
    .await;
    screen.session.reload();
    screen.opened().await;
    assert_eq!(screen.frame(MESSAGE).await, b"hello");
    until("the addresses were asked again", async || {
        machine.now.lock().unwrap().connections == 4
    })
    .await;
}

#[tokio::test]
async fn a_silent_connection_is_found_out_on_waking() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let mut screen = phone.open(&paired).await;
    screen.opened().await;
    // One that still answers survives the question.
    screen.session.wake();
    screen.session.send(vec![MESSAGE, b'a']);
    screen.frame(MESSAGE).await;
    assert_eq!(screen.frame(MESSAGE).await, b"a");
    machine.set(|now| now.frozen = true);
    let start = std::time::Instant::now();
    screen.session.wake();
    assert!(matches!(
        screen.settled().await,
        SessionState::Waiting { .. }
    ));
    let waited = start.elapsed().as_secs_f32();
    assert!((2.5..6.0).contains(&waited), "{waited} s");
}

#[tokio::test]
async fn uploads_wait_for_the_network_and_come_whole() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let mut screen = phone.open(&paired).await;
    screen.opened().await;
    // At the limit of one attachment, as the page sends it: never more than 256 KiB ahead.
    let size = 20 * 1024 * 1024;
    let piece = vec![7; 64 * 1024];
    screen.session.send(frame(HEAD, 1, b"{}"));
    let (mut sent, mut taken) = (0, 0);
    while taken < size {
        while sent < size && sent + piece.len() - taken <= 256 * 1024 {
            screen.session.send(frame(BODY, 1, &piece));
            sent += piece.len();
        }
        let given = screen.frame(TAKEN).await;
        taken += u32::from_be_bytes(given[4..].try_into().unwrap()) as usize;
    }
    screen.session.send(frame(END, 1, b""));
    assert_eq!(
        screen.frame(HEAD).await,
        frame(HEAD, 1, br#"{"status":200}"#)[1..]
    );
    assert_eq!(screen.frame(BODY).await[4..], *size.to_string().as_bytes());
    assert_eq!(screen.frame(END).await, 1_u32.to_be_bytes());
}

#[tokio::test]
async fn too_much_is_refused_without_harm_to_the_rest() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let mut screen = phone.open(&paired).await;
    screen.opened().await;
    let too_large = |id: u32| frame(RESET, id, &[1])[1..].to_vec();
    // Ahead of the window by one byte.
    screen.session.send(frame(HEAD, 1, b"{}"));
    screen
        .session
        .send(frame(BODY, 1, &vec![0; 256 * 1024 + 1]));
    assert_eq!(screen.frame(RESET).await, too_large(1));
    // A message over the limit of a client.
    screen
        .session
        .send(vec![MESSAGE; rustycrew_peer::MAX_CLIENT_MESSAGE + 2]);
    assert_eq!(screen.frame(RESET).await, too_large(0));
    // A head over the limit.
    screen
        .session
        .send(frame(HEAD, 2, &vec![b'h'; 64 * 1024 + 1]));
    assert_eq!(screen.frame(RESET).await, too_large(2));
    // A request without a body, and frames about those that are gone.
    screen.session.send(frame(BODY, 1, b"late"));
    screen.session.send(frame(HEAD, 3, b"{}"));
    screen.session.send(frame(END, 3, b""));
    assert_eq!(
        screen.frame(BODY).await,
        [&3_u32.to_be_bytes()[..], b"0"].concat()
    );
}

#[tokio::test]
async fn forgetting_tells_the_machine_when_it_can() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let forgotten = phone.core.forget(paired.id.clone()).await;
    assert_eq!(forgotten, Ok(Forgotten::Everywhere));
    assert!(machine.now.lock().unwrap().devices.is_empty());
    assert!(phone.keys.held.lock().unwrap().is_empty());
    let again = phone.core.forget(paired.id).await;
    assert_eq!(again, Err(CoreError::UnknownMachine));

    machine.set(|now| now.codes = vec![CODE]);
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    drop(machine.stop().await);
    let forgotten = phone.core.forget(paired.id).await;
    assert_eq!(forgotten, Ok(Forgotten::OnlyHere));
    assert!(phone.core.machines().await.is_empty());
    assert!(phone.keys.held.lock().unwrap().is_empty());
}

#[tokio::test]
async fn certificates_are_checked() {
    let certified = rcgen::generate_simple_self_signed(["localhost".to_owned()]).unwrap();
    let certificate = certified.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let server = ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], key.into())
        .unwrap();
    let machine = Machine::tls(TlsAcceptor::from(Arc::new(server))).await;
    let address = machine.address.replace("127.0.0.1", "localhost");

    // The system does not know this authority.
    let error = Phone::new().pair(&address, CODE).await.unwrap_err();
    assert!(matches!(error, CoreError::Certificate { .. }), "{error}");

    let mut roots = RootCertStore::empty();
    roots.add(certificate).unwrap();
    let trusting = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let phone = Phone::with(Arc::new(trusting));
    let paired = phone.pair(&address, CODE).await.unwrap();
    phone.open(&paired).await.opened().await;
    // The right authority under another name.
    let error = phone.pair(&machine.address, CODE).await.unwrap_err();
    assert!(matches!(error, CoreError::Certificate { .. }), "{error}");
}

#[tokio::test]
async fn a_dropped_session_ends() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let mut screen = phone.open(&paired).await;
    screen.opened().await;
    let closed = std::mem::replace(&mut screen, phone.open(&paired).await);
    let super::phone::Screen { session, .. } = closed;
    drop(session);
    let ended = matches!(screen.next().await, Some(Seen::Frame(_)));
    assert!(ended, "the other session goes on");
}

#[tokio::test]
async fn the_list_learns_where_a_machine_answers_without_opening_it() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let id = paired.id.clone();
    let route = phone.core.route(id.clone()).await.unwrap();
    assert_eq!(route.address, machine.address);
    assert_eq!(route.kind, RouteKind::Direct);
    let _impostor = machine.stop().await.replaced().await;
    let error = phone.core.route(id).await.unwrap_err();
    assert!(matches!(error, CoreError::WrongMachine(_)), "{error}");
    let unknown = phone.core.route("00".into()).await;
    assert_eq!(unknown, Err(CoreError::UnknownMachine));
}

#[tokio::test]
async fn a_page_that_asks_during_the_wait_gets_a_try_at_once() {
    let machine = Machine::start().await;
    let phone = Phone::new();
    let paired = phone.pair(&machine.address, CODE).await.unwrap();
    let stopped = machine.stop().await;
    let mut screen = phone.open(&paired).await;
    // Asking does not make the waits short again.
    let mut last = 0;
    for _ in 0..5 {
        let SessionState::Waiting { retry_in_ms, .. } = screen.settled().await else {
            panic!("nothing answers");
        };
        last = retry_in_ms;
        screen.session.reload();
    }
    assert!(last >= 4_000, "{last} ms");
    let _machine = stopped.start().await;
    screen.session.reload();
    screen.opened().await;
}

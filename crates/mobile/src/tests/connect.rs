//! Signing in to Connect and changing between routes, against the two servers that people run.

use super::{
    machine::{CODE, Machine as Impostor, listen, until},
    phone::{Phone, Screen, Seen},
    server::{Desk, hello, reply},
};
use crate::{connect::Account, http::Site, *};
use hyper::Method;
use rustycrew_connect::{Config, Server, codes, config::Options, store::Store};
use rustycrew_connect_api::{Invited, Members};
use rustycrew_proto::{rpc::*, *};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{oneshot, watch},
    task::JoinHandle,
    time::sleep,
};

const PASSWORD: &str = "correct horse battery";
const MESSAGE: u8 = 1;
const PATIENCE: Duration = Duration::from_secs(10);

/// The real Connect server, with its owner.
pub(super) struct Hub {
    pub(super) origin: String,
    pub(super) owner: Account,
    home: tempfile::TempDir,
    running: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

fn free_port() -> u16 {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    free.local_addr().unwrap().port()
}

fn config(origin: &str, home: &Path) -> Config {
    let options = Options {
        url: Some(origin.into()),
        listen: origin.strip_prefix("http://").unwrap().parse().unwrap(),
        trusted_proxies: None,
    };
    Config::new(&options, home.to_owned()).unwrap()
}

impl Hub {
    pub(super) async fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        let origin = format!("http://127.0.0.1:{}", free_port());
        let mut hub = Self {
            owner: Account::nobody(&origin),
            origin,
            home,
            running: None,
        };
        hub.start_again().await;
        // The code that it prints cannot be read from here.
        let store = Store::open(&config(&hub.origin, hub.home.path()).database()).unwrap();
        store.offer_setup(codes::hash(CODE)).await.unwrap();
        hub.owner = hub
            .enter("/api/setup", json!({"code": CODE, "name": "ada"}))
            .await;
        hub
    }

    pub(super) async fn start_again(&mut self) {
        drop(listen(self.origin.strip_prefix("http://").unwrap()).await);
        let server = Server::bind(config(&self.origin, self.home.path())).await;
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = server.unwrap().run(async {
            let _ = stopped.await;
        });
        let serving = tokio::spawn(async move { serving.await.unwrap() });
        self.running = Some((stop, serving));
    }

    pub(super) async fn stop(&mut self) {
        let (stop, serving) = self.running.take().unwrap();
        stop.send(()).unwrap();
        serving.await.unwrap();
    }

    /// The session of a browser that sent this form.
    async fn enter(&self, path: &str, mut form: Value) -> Account {
        form["password"] = PASSWORD.into();
        form["browser"] = "Firefox".into();
        let nobody = Account::nobody(&self.origin);
        let answer = self.ask(&nobody, Method::POST, path, form).await;
        Account::with_session(&self.origin, &answer)
    }

    async fn ask(&self, by: &Account, method: Method, path: &str, form: Value) -> http::Answer {
        let site = Site {
            tls: &socket::system_tls().unwrap(),
            origin: &self.origin,
            cookies: by.cookies(),
        };
        let body = serde_json::to_vec(&form).unwrap();
        let answer = site.send(method, path, body, PATIENCE).await.unwrap();
        answer.accepted().unwrap()
    }

    async fn as_owner(&self, method: Method, path: &str, form: Value) -> http::Answer {
        self.ask(&self.owner, method, path, form).await
    }

    /// Another account, and its id.
    async fn member(&self, name: &str) -> (Account, String) {
        let made = self.as_owner(Method::POST, "/api/invitations", json!({}));
        let code = made.await.read::<Invited>().unwrap().code;
        let form = json!({"code": code, "name": name});
        let member = self.enter("/api/join", form).await;
        let list = self.as_owner(Method::GET, "/api/members", json!({})).await;
        let members = list.read::<Members>().unwrap().members;
        let of_name = members.into_iter().find(|member| member.name == name);
        (member, of_name.unwrap().id)
    }

    /// Puts a machine in the list of an account, as its user does on a screen of the machine.
    pub(super) async fn link(&self, desk: &Desk, account: &Account) {
        let at_the_desk = Phone::new();
        let link = desk.code(Access::Full).await;
        let machine = at_the_desk.core.pair(link, false).await.unwrap();
        let mut screen = at_the_desk.open(&machine).await;
        screen.opened().await;
        // One that was removed from the list notices it before it can be linked again.
        loop {
            let status = call(&mut screen, ConnectStatusGet {}).await;
            if status
                .link
                .is_none_or(|link| link.state == ConnectState::Removed)
            {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let url = self.origin.clone();
        let status = call(&mut screen, ConnectStart { url }).await;
        let code = status.request.unwrap().code;
        let path = format!("/api/links/{code}");
        self.ask(account, Method::POST, &path, json!({"browser": "Firefox"}))
            .await;
        loop {
            let status = call(&mut screen, ConnectStatusGet {}).await;
            let step = status.request.map(|request| request.step);
            if matches!(step, Some(ConnectStep::Asked { .. })) {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let yes = ConnectAnswer { code, accept: true };
        call(&mut screen, yes).await;
        loop {
            let status = call(&mut screen, ConnectStatusGet {}).await;
            if status.link.is_some_and(|l| l.state == ConnectState::Online) {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        at_the_desk.core.forget(machine.id).await.unwrap();
    }
}

fn send<R: Rpc>(screen: &Screen, id: u64, call: R) {
    let call = call.into_call();
    let bytes = serde_json::to_vec(&ClientFrame { id, call }).unwrap();
    screen.session.send([vec![MESSAGE], bytes].concat());
}

async fn call<R: Rpc>(screen: &mut Screen, call: R) -> R::Output {
    send(screen, 1, call);
    match reply(screen, 1).await {
        Outcome::Ok(value) => serde_json::from_value(value).unwrap(),
        Outcome::Err(error) => panic!("{error:?}"),
    }
}

/// The network between a phone and a machine, which the phone can leave.
struct Lan {
    address: String,
    here: watch::Sender<bool>,
}

impl Lan {
    async fn to(desk: &Desk) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let desk = desk.address.strip_prefix("http://").unwrap().to_owned();
        let (here, now) = watch::channel(true);
        tokio::spawn(async move {
            while let Ok((mut phone, _)) = listener.accept().await {
                let (desk, mut now) = (desk.clone(), now.clone());
                tokio::spawn(async move {
                    let carry = async {
                        let mut desk = TcpStream::connect(desk).await.unwrap();
                        let _ = tokio::io::copy_bidirectional(&mut phone, &mut desk).await;
                    };
                    let leaving = async { drop(now.wait_for(|here| !here).await) };
                    tokio::select! {
                        biased;
                        // From a network that was left comes no goodbye, only silence.
                        () = leaving => std::future::pending().await,
                        () = carry => {}
                    }
                });
            }
        });
        Self { address, here }
    }

    fn leave(&self) {
        self.here.send_replace(false);
    }

    fn enter(&self) {
        self.here.send_replace(true);
    }
}

/// A machine that is linked, and a phone that knows it on the LAN and is signed in.
struct Home {
    hub: Hub,
    desk: Desk,
    lan: Lan,
    phone: Phone,
    machine: Machine,
}

impl Home {
    async fn new() -> Self {
        let (hub, desk) = (Hub::start().await, Desk::start().await);
        hub.link(&desk, &hub.owner).await;
        let lan = Lan::to(&desk).await;
        let phone = Phone::new();
        let code = desk.code(Access::Full).await.code;
        let machine = phone.pair(&lan.address, &code).await.unwrap();
        sign_in(&phone, &hub, "ada").await.unwrap();
        Self {
            hub,
            desk,
            lan,
            phone,
            machine,
        }
    }
}

pub(super) async fn sign_in(
    phone: &Phone,
    hub: &Hub,
    name: &str,
) -> Result<ConnectAccount, CoreError> {
    let (origin, name) = (hub.origin.clone(), name.to_owned());
    let core = &phone.core;
    let signed_in = core.sign_in(origin, name, PASSWORD.into(), false).await?;
    Ok(signed_in.account)
}

/// How a session is open, once it is.
async fn route(screen: &mut Screen) -> RouteKind {
    loop {
        if let SessionState::Open { route, .. } = screen.settled().await {
            return route;
        }
    }
}

async fn waits(screen: &mut Screen) -> String {
    match screen.settled().await {
        SessionState::Waiting { problem, .. } => problem,
        other => panic!("{other:?} instead of a wait"),
    }
}

#[tokio::test]
async fn a_phone_signs_in_and_pairs_through_connect() {
    let (hub, desk) = (Hub::start().await, Desk::start().await);
    hub.link(&desk, &hub.owner).await;
    let phone = Phone::new();
    assert_eq!(phone.core.connect_account().await, None);
    let list = phone.core.connect_machines(String::new()).await;
    assert!(matches!(list, Err(CoreError::SignedOut(_))), "{list:?}");

    let wrong = phone
        .core
        .sign_in(hub.origin.clone(), "ada".into(), "wrong".into(), false)
        .await;
    let refused = CoreError::Connect {
        address: hub.origin.clone(),
        message: "The name or the password is wrong.".into(),
    };
    assert_eq!(wrong, Err(refused));
    let not_there = phone
        .core
        .sign_in(desk.address.clone(), "ada".into(), PASSWORD.into(), false)
        .await;
    assert!(not_there.is_err(), "a machine is no Connect server");
    assert_eq!(phone.core.connect_account().await, None);

    let account = sign_in(&phone, &hub, " ada ").await.unwrap();
    assert!(account.signed_in && account.name == "ada");
    let list = phone.core.connect_machines(String::new()).await.unwrap();
    let [listed] = &list.machines[..] else {
        panic!("{list:?}");
    };
    assert_eq!(listed.title, "bureau été");
    assert!(listed.online && listed.approved.is_none());

    // As `rustycrew pair --address` prints it.
    let code = desk.code(Access::Full).await.code;
    let url = format!("{}/m/{}/#pair={code}", hub.origin, listed.id);
    let link = read_pairing_link(&url).unwrap();
    let stranger = Phone::new().core.pair(link.clone(), false).await;
    assert_eq!(stranger, Err(CoreError::NeedsConnect(hub.origin.clone())));
    let machine = phone.core.pair(link, false).await.unwrap();
    assert_eq!(machine.name, "bureau été");
    // It listens on its own only, so there is no other way.
    assert!(machine.addresses.is_empty());
    let list = phone.core.connect_machines(list.tag).await.unwrap();
    assert_eq!(list.machines[0].approved.as_ref(), Some(&machine.id));
    // An approval that is replaced keeps the ways that were known.
    let code = desk.code(Access::Full).await.code;
    let paired = phone.pair_again(&desk.address, &code, true).await.unwrap();
    assert_eq!(paired.addresses, std::slice::from_ref(&desk.address));
    let code = desk.code(Access::Full).await.code;
    let link = PairingLink {
        address: hub.origin.clone(),
        code,
        machine: Some(listed.id.clone()),
    };
    let again = phone.core.pair(link, true).await.unwrap();
    assert_eq!(again.addresses, paired.addresses);
    // The phone goes away from it, for what follows.
    phone.core.forget(again.id).await.unwrap();
    let code = desk.code(Access::Full).await.code;
    let url = format!("{}/m/{}/#pair={code}", hub.origin, listed.id);
    let link = read_pairing_link(&url).unwrap();
    let machine = phone.core.pair(link, false).await.unwrap();

    // Everything survives the end of the app.
    let (keys, memory) = (phone.keys.clone(), phone.memory.clone());
    drop(phone);
    let phone = Phone::restarted(socket::system_tls().unwrap(), keys, memory);
    let answers = phone.core.route(machine.id.clone()).await.unwrap();
    assert_eq!(answers.kind, RouteKind::Connect);
    assert_eq!(answers.address, format!("{}/m/{}", hub.origin, listed.id));
    let mut screen = phone.open(&machine).await;
    assert_eq!(route(&mut screen).await, RouteKind::Connect);
    hello(&mut screen).await;
    call(&mut screen, Ping {}).await;
    screen.session.reload();
    assert_eq!(route(&mut screen).await, RouteKind::Connect);
    drop(screen);
    let forgotten = phone.core.forget(machine.id).await;
    assert_eq!(forgotten, Ok(Forgotten::Everywhere));
    // Only the two approvals that were replaced are left, which the app tells its user about.
    assert_eq!(desk.devices().await.len(), 2);
}

/// How many messages of the conversation say this. The title of the thread may say it too.
async fn times_written(screen: &mut Screen, thread: &ThreadId, text: &str) -> usize {
    let view = call(screen, ThreadSubscribe { id: thread.clone() }).await;
    let said = json!({"text": text}).to_string();
    let view = serde_json::to_string(&view).unwrap();
    view.matches(said.trim_matches(['{', '}'])).count()
}

#[tokio::test]
async fn leaving_the_house_during_a_call_neither_loses_nor_doubles_a_message() {
    let home = Home::new().await;
    let mut screen = home.phone.open(&home.machine).await;
    assert_eq!(route(&mut screen).await, RouteKind::Direct);
    // An agent that ends at once: this very program, which knows none of its arguments. No test
    // may start the real one of this computer.
    let program = std::env::current_exe().unwrap();
    let agent = json!({"agents": {"claude": {"command": program}}});
    let changes = serde_json::from_value(agent).unwrap();
    call(&mut screen, SettingsSave { changes }).await;
    let project = call(&mut screen, ProjectScratch {}).await;
    let create = ThreadCreate {
        project_id: project.id,
        config: Settings::default().default_config,
        workspace: WorkspaceKind::Local,
        base_branch: None,
        start_from_remote: false,
        message: None,
    };
    let thread = call(&mut screen, create).await.id;
    let message = |text: &str| MessageSend {
        thread_id: thread.clone(),
        client_key: format!("key of {text}"),
        message: serde_json::from_value(json!({"text": text, "attachments": []})).unwrap(),
        delivery: Delivery::Queue,
    };
    // One that arrives while its answer is lost, one that is lost whole.
    send(&screen, 7, message("first-7K2M"));
    until("the first message arrived", async || {
        let known = home
            .desk
            .app
            .store
            .key_claimed(&thread, "key of first-7K2M", 0);
        known.await.unwrap()
    })
    .await;
    home.lan.leave();
    send(&screen, 8, message("second-9QXD"));
    screen.session.wake();
    waits(&mut screen).await;
    let start = Instant::now();
    assert_eq!(route(&mut screen).await, RouteKind::Connect);
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    hello(&mut screen).await;
    // The page sends both again, under the same keys.
    call(&mut screen, message("first-7K2M")).await;
    call(&mut screen, message("second-9QXD")).await;
    assert_eq!(times_written(&mut screen, &thread, "first-7K2M").await, 1);
    assert_eq!(times_written(&mut screen, &thread, "second-9QXD").await, 1);

    // Home again, in the middle of a stream of calls. None fails, and each has one answer.
    home.lan.enter();
    screen.session.wake();
    let mut answered = Vec::new();
    let mut fresh = false;
    let mut route = None;
    for id in 100..400 {
        send(&screen, id, Ping {});
        while answered.last() != Some(&id) {
            match screen.next().await.unwrap() {
                Seen::State(SessionState::Moved { route: to, .. }) => route = Some(to),
                Seen::State(other) => panic!("{other:?}"),
                Seen::Frame(frame) if frame[0] == MESSAGE => {
                    match serde_json::from_slice(&frame[1..]).unwrap() {
                        ServerFrame::Reply { id, outcome } => {
                            assert!(matches!(outcome, Outcome::Ok(_)));
                            answered.push(id);
                        }
                        ServerFrame::Hello(_) => fresh = true,
                        _ => {}
                    }
                }
                Seen::Frame(_) => {}
            }
        }
        sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(route, Some(RouteKind::Direct));
    assert!(fresh, "the page starts afresh on the new route");
    assert_eq!(answered, (100..400).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_better_route_waits_for_what_is_under_way() {
    let home = Home::new().await;
    home.lan.leave();
    let mut screen = home.phone.open(&home.machine).await;
    assert_eq!(route(&mut screen).await, RouteKind::Connect);
    // An upload that is not finished.
    let head = br#"{"method":"POST","path":"/api/attachments?name=note.txt"}"#;
    let frame = |kind: u8, bytes: &[u8]| [&[kind, 0, 0, 0, 1], bytes].concat();
    screen.session.send(frame(2, head));
    screen.session.send(frame(3, b"half "));
    home.lan.enter();
    screen.session.wake();
    sleep(Duration::from_millis(700)).await;
    screen.session.send(frame(3, b"whole"));
    screen.session.send(frame(4, b""));
    let mut answer = None;
    loop {
        match screen.next().await.unwrap() {
            Seen::Frame(frame) if frame[0] == 3 => answer = Some(frame[5..].to_vec()),
            Seen::State(SessionState::Moved { route, .. }) => {
                assert_eq!(route, RouteKind::Direct);
                break;
            }
            Seen::State(other) => panic!("{other:?}"),
            Seen::Frame(_) => {}
        }
    }
    let sent: Attachment = serde_json::from_slice(&answer.expect("the answer first")).unwrap();
    assert_eq!(sent.size, 10);
    hello(&mut screen).await;
    // The one that watched from the old route has gone.
    call(&mut screen, Ping {}).await;
}

#[tokio::test]
async fn a_restart_of_connect_is_waited_for() {
    let mut home = Home::new().await;
    home.lan.leave();
    let mut screen = home.phone.open(&home.machine).await;
    assert_eq!(route(&mut screen).await, RouteKind::Connect);
    home.hub.stop().await;
    waits(&mut screen).await;
    // All routes are dead.
    let problem = waits(&mut screen).await;
    assert!(problem.contains("cannot be reached"), "{problem}");
    let list = home.phone.core.connect_machines(String::new()).await;
    assert!(
        matches!(list, Err(CoreError::ConnectUnreachable { .. })),
        "{list:?}"
    );
    let account = home.phone.core.connect_account().await.unwrap();
    assert!(account.signed_in, "a server that is away ends no session");
    home.hub.start_again().await;
    // The machine first, then the phone, both by themselves.
    let phone = &home.phone;
    until("the machine is online again", async || {
        let list = phone.core.connect_machines(String::new()).await.unwrap();
        list.machines[0].online
    })
    .await;
    screen.session.wake();
    assert_eq!(route(&mut screen).await, RouteKind::Connect);
}

#[tokio::test]
async fn a_machine_that_is_off_is_called_offline() {
    let mut home = Home::new().await;
    home.lan.leave();
    let phone = &home.phone;
    let before = phone.core.connect_machines(String::new()).await.unwrap();
    // The list answers when the machine goes, and not after its 25 s.
    let gone = phone.core.connect_machines(before.tag);
    let (after, ()) = tokio::join!(gone, async {
        sleep(Duration::from_millis(100)).await;
        drop(std::mem::replace(&mut home.desk, Desk::start().await));
    });
    let after = after.unwrap();
    assert!(!after.machines[0].online && after.machines[0].last_seen_at.is_some());
    let error = phone.core.route(home.machine.id.clone()).await.unwrap_err();
    assert_eq!(error, CoreError::Offline("bureau été".into()));
}

#[tokio::test]
async fn another_machine_at_the_known_address_does_not_hide_the_real_one() {
    let home = Home::new().await;
    // Its address now belongs to somebody else.
    let impostor = Impostor::start().await;
    let known = home.lan.address.clone();
    home.lan.leave();
    let saved = String::from_utf8(home.phone.memory.bytes.lock().unwrap().take().unwrap());
    let changed = saved.unwrap().replace(&known, &impostor.address);
    *home.phone.memory.bytes.lock().unwrap() = Some(changed.into());
    let (keys, memory) = (home.phone.keys.clone(), home.phone.memory.clone());
    let mut hub = home.hub;
    let phone = Phone::restarted(socket::system_tls().unwrap(), keys, memory);
    let mut screen = phone.open(&home.machine).await;
    assert_eq!(route(&mut screen).await, RouteKind::Connect);
    hello(&mut screen).await;
    // Without Connect, the user hears about it.
    hub.stop().await;
    waits(&mut screen).await;
    let problem = waits(&mut screen).await;
    assert!(problem.contains("Another machine answers"), "{problem}");
    assert!(impostor.now.lock().unwrap().devices.is_empty());
}

#[tokio::test]
async fn another_server_takes_the_place_of_the_first_only_when_told_to() {
    let (mut first, second) = (Hub::start().await, Hub::start().await);
    let phone = Phone::new();
    sign_in(&phone, &first, "ada").await.unwrap();
    let refused = sign_in(&phone, &second, "ada").await;
    assert_eq!(refused, Err(CoreError::OtherConnect(first.origin.clone())));
    let account = phone.core.connect_account().await.unwrap();
    assert!(account.signed_in && account.address == first.origin);

    let replace = |hub: &Hub| {
        let origin = hub.origin.clone();
        phone
            .core
            .sign_in(origin, "ada".into(), PASSWORD.into(), true)
    };
    let signed_in = replace(&second).await.unwrap();
    assert_eq!(signed_in.account.address, second.origin);
    assert_eq!(signed_in.still_listed_at, None, "the first was told");
    // After signing out there is nothing to replace.
    assert_eq!(phone.core.sign_out().await, Ok(true));
    sign_in(&phone, &first, "ada").await.unwrap();
    let gone = first.origin.clone();
    first.stop().await;
    let signed_in = replace(&second).await.unwrap();
    assert_eq!(signed_in.still_listed_at, Some(gone));
}

#[tokio::test]
async fn a_disabled_account_leaves_the_lan_and_comes_back() {
    let (hub, desk) = (Hub::start().await, Desk::start().await);
    let (eve, id) = hub.member("eve").await;
    hub.link(&desk, &eve).await;
    let lan = Lan::to(&desk).await;
    let phone = Phone::new();
    let code = desk.code(Access::Full).await.code;
    let machine = phone.pair(&lan.address, &code).await.unwrap();
    sign_in(&phone, &hub, "eve").await.unwrap();
    lan.leave();
    let mut screen = phone.open(&machine).await;
    assert_eq!(route(&mut screen).await, RouteKind::Connect);

    let path = format!("/api/members/{id}");
    hub.as_owner(Method::PUT, &path, json!({"disabled": true}))
        .await;
    let problem = waits(&mut screen).await;
    assert!(
        problem.contains("session") && problem.contains("ended"),
        "{problem}"
    );
    let account = phone.core.connect_account().await.unwrap();
    assert!(account.ended && !account.signed_in);
    let refused = sign_in(&phone, &hub, "eve").await.unwrap_err();
    assert!(refused.to_string().contains("disabled"), "{refused}");
    // Connect is not needed at home.
    lan.enter();
    screen.session.wake();
    assert_eq!(route(&mut screen).await, RouteKind::Direct);

    hub.as_owner(Method::PUT, &path, json!({"disabled": false}))
        .await;
    let account = sign_in(&phone, &hub, "eve").await.unwrap();
    assert!(account.signed_in && !account.ended);
    lan.leave();
    drop(screen);
    // The machine waits 30 s before it asks again, so only the list is looked at.
    let list = phone.core.connect_machines(String::new()).await.unwrap();
    assert_eq!(list.machines[0].approved.as_ref(), Some(&machine.id));
}

#[tokio::test]
async fn signing_out_keeps_the_approvals_and_signing_in_again_ends_nothing_new() {
    let home = Home::new().await;
    home.lan.leave();
    let phone = &home.phone;
    let mut screen = phone.open(&home.machine).await;
    assert_eq!(route(&mut screen).await, RouteKind::Connect);
    // The server ends the session that this one replaces, and with it the open socket. That
    // must not end the new one.
    sign_in(phone, &home.hub, "ada").await.unwrap();
    waits(&mut screen).await;
    assert_eq!(route(&mut screen).await, RouteKind::Connect);
    assert!(phone.core.connect_account().await.unwrap().signed_in);

    assert_eq!(phone.core.sign_out().await, Ok(true));
    waits(&mut screen).await;
    let account = phone.core.connect_account().await.unwrap();
    assert!(!account.signed_in && !account.ended && account.name == "ada");
    assert_eq!(phone.core.sign_out().await, Ok(true), "twice is no error");
    assert_eq!(phone.core.machines().await.len(), 1);
    home.lan.enter();
    screen.session.wake();
    assert_eq!(route(&mut screen).await, RouteKind::Direct);
}

#[tokio::test]
async fn a_machine_that_is_linked_again_is_found_under_its_new_id() {
    let home = Home::new().await;
    home.lan.leave();
    let phone = &home.phone;
    let list = phone.core.connect_machines(String::new()).await.unwrap();
    let old = list.machines[0].id.clone();
    let path = format!("/api/machines/{old}");
    home.hub.as_owner(Method::DELETE, &path, json!({})).await;
    let error = phone.core.route(home.machine.id.clone()).await.unwrap_err();
    assert_eq!(error, CoreError::NotListed("bureau été".into()));
    home.hub.link(&home.desk, &home.hub.owner).await;
    let answers = phone.core.route(home.machine.id.clone()).await.unwrap();
    assert_eq!(answers.kind, RouteKind::Connect);
    assert!(!answers.address.ends_with(&old));
}

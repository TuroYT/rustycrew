//! A page connected to one machine, for as long as the shell keeps it.

use crate::{
    address,
    bridge::{self, FromPage, UPLOAD_ROOM},
    error::CoreError,
    machines::Record,
    remote::{Net, Opened, check},
    routes::{Place, RouteKind, Ways},
    shell::Page,
    wire::{Step, Wire},
};
use rustycrew_peer::{Event, Goal, HANDSHAKE_TIME, Lane, LinkEvent, Misuse, ResetCode};
use rustycrew_proto::rpc::ServerAddresses;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::mpsc,
    task::JoinSet,
    time::{sleep, timeout},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, uniffi::Enum)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SessionState {
    Connecting,
    /// `address` is the one that answered first, or the page of the machine at Connect.
    Open {
        name: String,
        address: String,
        route: RouteKind,
    },
    /// Still open, on a better route. Nothing was lost: a fresh `Hello` follows.
    Moved {
        address: String,
        route: RouteKind,
    },
    /// Not connected. Another attempt follows by itself.
    Waiting {
        retry_in_ms: u64,
        problem: String,
    },
    /// The machine turned this phone away. No further attempt is made.
    Ended {
        problem: String,
    },
}

/// How long the page's messages may wait for a better route. The old one stays if it takes longer.
const MOVE_PATIENCE: Duration = Duration::from_secs(3);

#[derive(Debug)]
enum Command {
    Frame(Vec<u8>),
    Reload,
    Wake,
    Close,
}

/// Goes on until [`Self::end`] or until it is dropped.
#[derive(uniffi::Object)]
pub struct Session {
    commands: mpsc::UnboundedSender<Command>,
}

#[uniffi::export]
impl Session {
    /// One binary message of the page. Without a connection it is dropped: the page was told.
    pub fn send(&self, frame: Vec<u8>) {
        self.tell(Command::Frame(frame));
    }

    /// For a page that has just been loaded: a fresh `Hello`, on the same socket. Without a
    /// connection, a try right now.
    pub fn reload(&self) {
        self.tell(Command::Reload);
    }

    /// The app came back to the front or the network changed: finds out in three seconds
    /// whether the connection still lives, and tries again at once when there is none. One that
    /// goes through Connect moves to an address of the machine itself if that answers now.
    pub fn wake(&self) {
        self.tell(Command::Wake);
    }

    /// Says goodbye to the machine. The name `close` belongs to the generated Kotlin.
    pub fn end(&self) {
        self.tell(Command::Close);
    }
}

impl Session {
    /// Starts the session on the runtime of the caller.
    pub(crate) fn start(net: Net, machine: Record, page: Arc<dyn Page>) -> Self {
        let (commands, received) = mpsc::unbounded_channel();
        let runner = Runner {
            net,
            machine,
            page,
            commands: received,
        };
        tokio::spawn(runner.run());
        Self { commands }
    }

    /// A session that has ended does not listen any more, which is no error.
    fn tell(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

struct Runner {
    net: Net,
    machine: Record,
    page: Arc<dyn Page>,
    commands: mpsc::UnboundedReceiver<Command>,
}

/// The shell closed the session.
struct Closed;

/// Why the page has no open circuit any more.
enum Pause {
    /// The page was loaded again. The socket is still good.
    Reload(Box<Wire>, Place),
    Lost(CoreError),
}

impl Runner {
    async fn run(mut self) {
        let mut failures = 0;
        let mut socket = None;
        loop {
            self.tell(SessionState::Connecting);
            let opened = match self.connect(socket.take()).await {
                Err(Closed) => return,
                Ok(opened) => opened,
            };
            let problem = match opened {
                Ok(opened) => {
                    failures = 0;
                    match self.serve(opened).await {
                        Err(Closed) => return,
                        Ok(Pause::Reload(wire, place)) => {
                            socket = Some((*wire, place));
                            continue;
                        }
                        Ok(Pause::Lost(error)) => error,
                    }
                }
                Err(error) => error,
            };
            if matches!(problem, CoreError::NotApproved(_)) {
                let problem = problem.to_string();
                return self.tell(SessionState::Ended { problem });
            }
            match self.wait(failures, &problem).await {
                Err(Closed) => return,
                Ok(Woken::No) => failures += 1,
                Ok(Woken::Yes) => failures = 0,
            }
        }
    }

    fn tell(&self, state: SessionState) {
        self.page.receive(bridge::state(&state));
        self.page.state(state);
    }

    /// Meanwhile, the page's messages are dropped: it was told that nothing is connected.
    async fn connect(
        &mut self,
        socket: Option<(Wire, Place)>,
    ) -> Result<Result<Opened, CoreError>, Closed> {
        self.look_up().await;
        let (net, machine) = (self.net.clone(), self.machine.clone());
        let begin = |socket| Box::pin(attempt(net.clone(), machine.clone(), socket));
        let mut attempt = begin(socket);
        loop {
            tokio::select! {
                opened = &mut attempt => return Ok(opened),
                command = self.commands.recv() => match command {
                    None | Some(Command::Close) => return Err(Closed),
                    // Packets of the old network may never be answered.
                    Some(Command::Wake) => attempt = begin(None),
                    Some(Command::Frame(_) | Command::Reload) => {}
                }
            }
        }
    }

    async fn wait(&mut self, failures: u32, problem: &CoreError) -> Result<Woken, Closed> {
        let delay = delay(failures, random_share());
        self.tell(SessionState::Waiting {
            retry_in_ms: delay.as_millis() as u64,
            problem: problem.to_string(),
        });
        let mut waiting = std::pin::pin!(sleep(delay));
        loop {
            tokio::select! {
                () = &mut waiting => return Ok(Woken::No),
                command = self.commands.recv() => match command {
                    None | Some(Command::Close) => return Err(Closed),
                    Some(Command::Wake) => return Ok(Woken::Yes),
                    // A page asks when its own count of the wait is over: the next one is longer.
                    Some(Command::Reload) => return Ok(Woken::No),
                    Some(Command::Frame(_)) => {}
                }
            }
        }
    }

    /// Takes over what other connections learned about the machine.
    async fn look_up(&mut self) {
        let known = self.net.machines.by_key(&self.machine.key).await;
        // A machine that was forgotten meanwhile turns the phone away by itself.
        if let Some(known) = known.filter(|known| known.alias == self.machine.alias) {
            self.machine = known;
        }
    }

    async fn serve(&mut self, opened: Opened) -> Result<Pause, Closed> {
        let route = opened.place.route();
        let name = machine_name(&opened.about).unwrap_or_else(|| self.machine.name.clone());
        self.machine.name.clone_from(&name);
        self.tell(SessionState::Open {
            name: name.clone(),
            address: route.address,
            route: route.kind,
        });
        let Opened {
            mut wire,
            mut place,
            circuit,
            ..
        } = opened;
        self.learn_addresses(&place);
        let mut relay = Relay::new(self.page.clone(), circuit);
        let mut search = Search::default();
        search.begin(&self.net, &self.machine, &place);
        loop {
            if search.found && relay.is_quiet() {
                search.found = false;
                if let Some(better) = self.enter_directly().await {
                    wire.close_circuit(relay.circuit);
                    tokio::spawn(wire.finish());
                    relay.circuit = better.circuit;
                    (wire, place) = (better.wire, better.place);
                    let route = place.route();
                    self.tell(SessionState::Moved {
                        address: route.address,
                        route: route.kind,
                    });
                    self.learn_addresses(&place);
                }
            }
            let done = tokio::select! {
                step = wire.step() => match step {
                    Ok(Step::Event(LinkEvent::Circuit { circuit, event })) if circuit == relay.circuit => {
                        match check(&event, &place.to_string(), &name, false) {
                            Ok(()) => relay.on_event(event),
                            Err(error) => return Ok(Pause::Lost(error)),
                        }
                    }
                    Ok(Step::Event(_) | Step::Room | Step::Alive) => Ok(()),
                    Err(lost) => {
                        let error = lost.at(&place.to_string());
                        self.net.heed(&place, &error).await;
                        return Ok(Pause::Lost(error));
                    }
                },
                () = search.answer() => Ok(()),
                command = self.commands.recv() => match command {
                    None | Some(Command::Close) => {
                        wire.close_circuit(relay.circuit);
                        wire.finish().await;
                        return Err(Closed);
                    }
                    Some(Command::Reload) => {
                        wire.close_circuit(relay.circuit);
                        return Ok(Pause::Reload(Box::new(wire), place));
                    }
                    Some(Command::Wake) => {
                        wire.check();
                        self.look_up().await;
                        search.begin(&self.net, &self.machine, &place);
                        Ok(())
                    }
                    Some(Command::Frame(frame)) => relay.on_frame(&mut wire, &frame),
                },
            };
            if let Err(error) = done.and_then(|()| relay.upload(&mut wire)) {
                return Ok(Pause::Lost(CoreError::ended(error, &place.to_string())));
            }
        }
    }

    /// A second connection to an address of the machine itself. What the page sends meanwhile
    /// waits, and goes to only one of the two.
    async fn enter_directly(&self) -> Option<Opened> {
        let entering = self.net.connect(&self.machine, Ways::Direct);
        timeout(MOVE_PATIENCE, entering).await.ok()?.ok()
    }

    fn learn_addresses(&self, place: &Place) {
        let learning = learn_addresses(self.net.clone(), self.machine.clone(), place.clone());
        tokio::spawn(learning);
    }
}

/// Looks whether a machine that is reached through Connect also answers by itself.
#[derive(Default)]
struct Search {
    /// Ends with this.
    running: JoinSet<bool>,
    found: bool,
}

impl Search {
    /// In place of the search before: the network may be another one.
    fn begin(&mut self, net: &Net, machine: &Record, place: &Place) {
        self.running = JoinSet::new();
        self.found = false;
        if place.direct().is_some() {
            return;
        }
        let (net, machine) = (net.clone(), machine.clone());
        self.running.spawn(async move {
            let Ok(mut reached) = net.race(&machine, Ways::Direct).await else {
                return false;
            };
            reached.wire.close_circuit(reached.circuit);
            reached.wire.finish().await;
            true
        });
    }

    /// Never ends when nothing is running.
    async fn answer(&mut self) {
        match self.running.join_next().await {
            Some(answer) => self.found = answer.unwrap_or(false),
            None => std::future::pending().await,
        }
    }
}

enum Woken {
    Yes,
    No,
}

/// Uses the socket that is still there, or races for a new one.
async fn attempt(
    net: Net,
    machine: Record,
    socket: Option<(Wire, Place)>,
) -> Result<Opened, CoreError> {
    if let Some((wire, place)) = socket {
        let again = net.greet(wire, &place, Goal::Connect(machine.key));
        if let Ok(Ok(reached)) = timeout(HANDSHAKE_TIME, again).await {
            return net.enter(reached, &machine).await;
        }
    }
    net.connect(&machine, Ways::All).await
}

/// What a machine says of itself in the handshake: its name.
pub(crate) fn machine_name(about: &[u8]) -> Option<String> {
    let name = String::from_utf8_lossy(about);
    let name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Asks the machine where else it can be reached, on a connection of its own because the page's
/// messages have their own numbers. A phone that may only watch gets no answer and keeps what
/// it knows.
async fn learn_addresses(net: Net, machine: Record, place: Place) {
    let listed = async {
        let reached = net.reach(&place, Goal::Connect(machine.key)).await?;
        let mut opened = net.enter(reached, &machine).await?;
        let listed = opened.call(ServerAddresses {}).await;
        opened.finish().await;
        listed
    }
    .await;
    // Every connection asks again, so a failure here loses nothing.
    let _ = net
        .machines
        .update(&machine.alias, |record| {
            record.name.clone_from(&machine.name);
            match (listed, place.direct()) {
                (Ok(Ok(listed)), working) => record.learn(working, &address::reachable(&listed)),
                (_, Some(working)) => record.prefer(working),
                _ => {}
            }
        })
        .await;
}

/// 0.5 s, doubling to 10 s. `share` in `0..=1` shortens the wait by up to half, so that many
/// phones do not come back at the same instant.
pub(crate) fn delay(failures: u32, share: f64) -> Duration {
    let ceiling = (500_u64 << failures.min(5)).min(10_000);
    Duration::from_millis(ceiling).mul_f64(0.5 + share / 2.0)
}

fn random_share() -> f64 {
    let mut byte = [0];
    // Without randomness the wait is the longest one.
    match getrandom::fill(&mut byte) {
        Ok(()) => f64::from(byte[0]) / 255.0,
        Err(_) => 1.0,
    }
}

/// Between the page's requests and the streams of one circuit.
struct Relay {
    page: Arc<dyn Page>,
    circuit: u32,
    /// By the page's number.
    requests: BTreeMap<u32, Request>,
    /// The page's calls that the machine has not answered.
    calls: HashSet<u64>,
}

/// The number of a call, and of the reply to it.
#[derive(Deserialize)]
struct Numbered {
    id: u64,
}

fn number_of(message: &[u8]) -> Option<u64> {
    let numbered: Numbered = serde_json::from_slice(message).ok()?;
    Some(numbered.id)
}

struct Request {
    stream: u32,
    /// Bytes of the body that the circuit had no room for.
    waiting: Vec<u8>,
    whole: bool,
}

impl Relay {
    fn new(page: Arc<dyn Page>, circuit: u32) -> Self {
        Self {
            page,
            circuit,
            requests: BTreeMap::new(),
            calls: HashSet::new(),
        }
    }

    /// Whether nothing is under way that belongs to this circuit.
    fn is_quiet(&self) -> bool {
        self.requests.is_empty() && self.calls.is_empty()
    }

    fn on_event(&mut self, event: Event) -> Result<(), Misuse> {
        match event {
            Event::Message {
                lane: Lane::Main | Lane::Terminals,
                bytes,
            } => {
                // Only replies have a number at their top.
                if !self.calls.is_empty()
                    && let Some(id) = number_of(&bytes)
                {
                    self.calls.remove(&id);
                }
                self.page.receive(bridge::message(&bytes));
            }
            Event::Head { stream, bytes } => self.about(stream, |id| bridge::head(id, &bytes)),
            Event::Body { stream, bytes } => self.about(stream, |id| bridge::body(id, &bytes)),
            Event::End { stream } => {
                self.about(stream, bridge::end);
                self.forget(stream);
            }
            Event::Reset { stream, code } => {
                self.about(stream, |id| bridge::reset(id, code));
                self.forget(stream);
            }
            _ => {}
        }
        Ok(())
    }

    fn about(&self, stream: u32, frame: impl FnOnce(u32) -> Vec<u8>) {
        let found = self.requests.iter().find(|(_, r)| r.stream == stream);
        if let Some((&id, _)) = found {
            self.page.receive(frame(id));
        }
    }

    fn forget(&mut self, stream: u32) {
        self.requests.retain(|_, request| request.stream != stream);
    }

    /// Frames about requests that ended meanwhile are normal and dropped.
    fn on_frame(&mut self, wire: &mut Wire, frame: &[u8]) -> Result<(), Misuse> {
        let circuit = wire.circuit(self.circuit)?;
        let Some(frame) = FromPage::read(frame) else {
            return Ok(());
        };
        match frame {
            FromPage::Message(bytes) => match circuit.send(Lane::Main, bytes.to_vec()) {
                Err(Misuse::Size) => self.page.receive(bridge::reset(0, ResetCode::TooLarge)),
                Err(other) => return Err(other),
                Ok(()) => self.calls.extend(number_of(bytes)),
            },
            FromPage::Request { id, head } => {
                let code = match circuit.request(head) {
                    Ok(stream) => {
                        let request = Request {
                            stream,
                            waiting: Vec::new(),
                            whole: false,
                        };
                        if let Some(old) = self.requests.insert(id, request) {
                            circuit.reset(old.stream, ResetCode::Cancelled);
                        }
                        return Ok(());
                    }
                    Err(Misuse::Size) => ResetCode::TooLarge,
                    Err(Misuse::TooMany) => ResetCode::Busy,
                    Err(other) => return Err(other),
                };
                self.page.receive(bridge::reset(id, code));
            }
            FromPage::Body { id, bytes } => {
                if let Some(request) = self.requests.get_mut(&id) {
                    if request.waiting.len() + bytes.len() > UPLOAD_ROOM {
                        self.give_up(wire, id, ResetCode::TooLarge)?;
                    } else {
                        request.waiting.extend_from_slice(bytes);
                    }
                }
            }
            FromPage::End { id } => {
                if let Some(request) = self.requests.get_mut(&id) {
                    request.whole = true;
                }
            }
            FromPage::Reset { id } => {
                if let Some(request) = self.requests.remove(&id) {
                    circuit.reset(request.stream, ResetCode::Cancelled);
                }
            }
            FromPage::Taken { id, bytes } => {
                if let Some(request) = self.requests.get(&id) {
                    circuit.take(request.stream, bytes as usize);
                }
            }
        }
        Ok(())
    }

    /// Moves what waits into the circuit, as far as it has room.
    fn upload(&mut self, wire: &mut Wire) -> Result<(), Misuse> {
        let mut too_large = Vec::new();
        for (&id, request) in &mut self.requests {
            let circuit = wire.circuit(self.circuit)?;
            if !request.waiting.is_empty() {
                match circuit.body(request.stream, &request.waiting) {
                    Ok(0) => {}
                    Ok(accepted) => {
                        request.waiting.drain(..accepted);
                        self.page.receive(bridge::taken(id, accepted as u32));
                    }
                    Err(Misuse::Size) => too_large.push(id),
                    // The machine answered before the end and wants no more.
                    Err(Misuse::NoStream | Misuse::NotNow) => request.waiting.clear(),
                    Err(other) => return Err(other),
                }
            }
            if request.whole && request.waiting.is_empty() {
                request.whole = false;
                // Also over when the machine has answered already.
                let _ = circuit.end(request.stream);
            }
        }
        for id in too_large {
            self.give_up(wire, id, ResetCode::TooLarge)?;
        }
        Ok(())
    }

    fn give_up(&mut self, wire: &mut Wire, id: u32, code: ResetCode) -> Result<(), Misuse> {
        if let Some(request) = self.requests.remove(&id) {
            wire.circuit(self.circuit)?.reset(request.stream, code);
            self.page.receive(bridge::reset(id, code));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_double_to_ten_seconds() {
        let ms = |failures, share| delay(failures, share).as_millis();
        assert_eq!(ms(0, 1.0), 500);
        assert_eq!(ms(0, 0.0), 250);
        assert_eq!(ms(4, 1.0), 8_000);
        assert_eq!(ms(5, 1.0), 10_000);
        assert_eq!(ms(u32::MAX, 1.0), 10_000);
    }

    #[test]
    fn names_of_machines_are_cleaned() {
        assert_eq!(machine_name(b" desk\n").as_deref(), Some("desk"));
        assert_eq!(machine_name(b""), None);
        assert_eq!(machine_name(b"\n \t"), None);
        assert_eq!(
            machine_name("é".repeat(65).as_bytes()),
            Some("é".repeat(64))
        );
        assert!(machine_name(&[0xff, b'a']).is_some());
    }
}

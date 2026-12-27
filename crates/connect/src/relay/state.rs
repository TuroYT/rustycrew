//! What the relay knows, and what each event does to it.

use super::{Absent, Budget, Ending, Fault, Party};
use rustycrew_peer::{
    CloseCode, FRAME_COST, Frame, Greeting, MAX_CIRCUITS, Meter, OpenRequest, Side,
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Notify, watch};

/// Refusals kept for a client that does not read. Further ones are not said.
const MOST_REFUSALS: usize = 1024;
/// Sockets of one machine at once. The newest wins when it greets, so more than one is only
/// there for a moment.
const MOST_OF_MACHINE: usize = 4;

pub(super) struct State {
    budget: Budget,
    /// Bytes that wait, of everyone and of each account.
    waiting: usize,
    waiting_of: HashMap<Arc<str>, usize>,
    next: u64,
    ends: HashMap<u64, End>,
    circuits: HashMap<u64, Circuit>,
    /// The socket of each machine that has greeted.
    online: HashMap<String, u64>,
}

/// One socket.
struct End {
    account: Arc<str>,
    party: Party,
    work: Arc<Notify>,
    pace: watch::Sender<Duration>,
    ending: watch::Sender<Option<Ending>>,
    greeting: Option<Greeting>,
    /// The greeting and the refusals.
    replies: VecDeque<Vec<u8>>,
    pong: bool,
    ping: bool,
    /// Highest circuit number so far. None is used twice, so a late frame reaches no other
    /// circuit.
    last: u32,
    /// The circuit that sent last.
    turn: u32,
    /// Its circuits, by the number it knows them by.
    circuits: BTreeMap<u32, u64>,
}

impl End {
    fn side(&self) -> Side {
        match self.party {
            Party::Machine { .. } => Side::Machine,
            Party::Client { .. } => Side::Client,
        }
    }
}

struct Circuit {
    account: Arc<str>,
    meter: Meter,
    client: Direction,
    machine: Direction,
    /// Someone closed it. What was sent before is still delivered, and nothing more is taken.
    ended: bool,
}

/// One end of a circuit, and what waits for it.
struct Direction {
    /// `None` once it knows that the circuit is over, or is gone.
    seat: Option<Seat>,
    /// Goes first, and to a machine in the order of the numbers.
    open: Option<Vec<u8>>,
    /// The sum of the grants that wait.
    credit: u32,
    frames: VecDeque<Vec<u8>>,
    close: Option<CloseCode>,
    /// What `open` and `frames` hold.
    bytes: usize,
}

#[derive(Clone, Copy)]
struct Seat {
    socket: u64,
    number: u32,
}

/// What a frame that waits counts for.
fn cost(frame: &[u8]) -> usize {
    frame.len() + FRAME_COST
}

impl Direction {
    fn new(socket: u64, number: u32) -> Self {
        Self {
            seat: Some(Seat { socket, number }),
            open: None,
            credit: 0,
            frames: VecDeque::new(),
            close: None,
            bytes: 0,
        }
    }

    /// Drops what waits, and returns how much that was.
    fn clear(&mut self) -> usize {
        self.open = None;
        self.credit = 0;
        self.frames.clear();
        std::mem::take(&mut self.bytes)
    }

    fn next_open(&mut self) -> Option<Vec<u8>> {
        let frame = self.open.take()?;
        self.bytes -= cost(&frame);
        Some(frame)
    }

    fn next(&mut self, number: u32) -> Option<Vec<u8>> {
        if self.credit > 0 {
            let bytes = std::mem::take(&mut self.credit);
            let circuit = number;
            return Some(Frame::Credit { circuit, bytes }.encode());
        }
        let frame = self.frames.pop_front()?;
        self.bytes -= cost(&frame);
        Some(frame)
    }
}

impl Circuit {
    fn toward(&mut self, side: Side) -> &mut Direction {
        match side {
            Side::Client => &mut self.client,
            Side::Machine => &mut self.machine,
        }
    }

    fn bytes(&self) -> usize {
        self.client.bytes + self.machine.bytes
    }
}

fn other(side: Side) -> Side {
    match side {
        Side::Client => Side::Machine,
        Side::Machine => Side::Client,
    }
}

impl State {
    pub fn new(budget: Budget) -> Self {
        Self {
            budget,
            waiting: 0,
            waiting_of: HashMap::new(),
            next: 0,
            ends: HashMap::new(),
            circuits: HashMap::new(),
            online: HashMap::new(),
        }
    }

    fn new_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub fn join(
        &mut self,
        account: &str,
        party: Party,
        work: Arc<Notify>,
        pace: watch::Sender<Duration>,
        ending: watch::Sender<Option<Ending>>,
        most_clients: usize,
    ) -> Option<u64> {
        let is_client = |party: &Party| matches!(party, Party::Client { .. });
        let clients = self.ends.values();
        let clients = clients.filter(|end| &*end.account == account && is_client(&end.party));
        if is_client(&party) && clients.count() >= most_clients {
            return None;
        }
        let of_machine = self.ends.values();
        let of_machine =
            of_machine.filter(|end| end.party == party && end.ending.borrow().is_none());
        if !is_client(&party) && of_machine.count() >= MOST_OF_MACHINE {
            return None;
        }
        let id = self.new_id();
        self.ends.insert(
            id,
            End {
                account: account.into(),
                party,
                work,
                pace,
                ending,
                greeting: None,
                replies: VecDeque::new(),
                pong: false,
                ping: false,
                last: 0,
                turn: 0,
                circuits: BTreeMap::new(),
            },
        );
        Some(id)
    }

    /// Returns whether a machine went offline.
    pub fn leave(&mut self, id: u64) -> bool {
        let Some(end) = self.ends.remove(&id) else {
            return false;
        };
        let (side, code) = match end.party {
            Party::Machine { .. } => (Side::Machine, CloseCode::Offline),
            Party::Client { .. } => (Side::Client, CloseCode::Done),
        };
        for circuit in end.circuits.into_values() {
            self.close_from(circuit, side, code);
        }
        match end.party {
            Party::Machine { id: machine } if self.online.get(&machine) == Some(&id) => {
                self.online.remove(&machine);
                true
            }
            _ => false,
        }
    }

    pub fn is_online(&self, machine: &str) -> bool {
        self.online.contains_key(machine)
    }

    pub fn machines_online(&self) -> u32 {
        self.online.len().try_into().unwrap_or(u32::MAX)
    }

    /// Ends each socket for which `chosen` gives a reason.
    pub fn end_all(&mut self, chosen: impl Fn(&str, &Party) -> Option<Ending>) {
        let ends = self.ends.iter();
        let ended = ends.filter_map(|(id, end)| Some((*id, chosen(&end.account, &end.party)?)));
        for (id, why) in ended.collect::<Vec<_>>() {
            self.end(id, why);
        }
    }

    /// Cuts a socket off at once. Its driver closes it.
    fn end(&mut self, id: u64, why: Ending) {
        let Some(end) = self.ends.get_mut(&id) else {
            return;
        };
        end.ending.send_replace(Some(why));
        let side = end.side();
        let circuits = std::mem::take(&mut end.circuits);
        let code = match &end.party {
            Party::Machine { id: machine } => {
                if self.online.get(machine) == Some(&id) {
                    self.online.remove(machine);
                }
                CloseCode::Offline
            }
            Party::Client { .. } => CloseCode::Done,
        };
        for circuit in circuits.into_values() {
            self.close_from(circuit, side, code);
        }
    }

    pub fn ping(&mut self, id: u64) {
        if let Some(end) = self.ends.get_mut(&id) {
            end.ping = true;
            end.work.notify_one();
        }
    }

    pub fn receive(
        &mut self,
        id: u64,
        bytes: &[u8],
        ours: Greeting,
        changed: &mut bool,
    ) -> Result<Option<Absent>, Fault> {
        // Gone only while its driver is ending.
        let Some(end) = self.ends.get_mut(&id) else {
            return Ok(None);
        };
        if end.ending.borrow().is_some() {
            return Ok(None);
        }
        let frame = Frame::decode(bytes)?;
        if end.greeting.is_none() {
            let Frame::Hello(theirs) = frame else {
                return Err(Fault::Protocol("no greeting"));
            };
            // Also when no version fits, so that the other end can say which side is too old.
            end.replies.push_back(Frame::Welcome(ours).encode());
            end.work.notify_one();
            ours.versions
                .agree(theirs.versions)
                .ok_or(Fault::Versions)?;
            end.greeting = Some(theirs);
            set_pace(end, theirs.ping_every);
            if let Party::Machine { id: machine } = &end.party {
                let machine = machine.clone();
                self.arrive(id, machine, theirs);
                *changed = true;
            }
            return Ok(None);
        }
        let side = end.side();
        match frame {
            Frame::Hello(_) | Frame::Welcome(_) => Err(Fault::Protocol("a second greeting")),
            Frame::Ping { every } => {
                end.pong = true;
                if let Some(every) = every {
                    set_pace(end, every);
                }
                end.work.notify_one();
                Ok(None)
            }
            Frame::Pong => Ok(None),
            Frame::Open { circuit, payload } if side == Side::Client && circuit > end.last => {
                end.last = circuit;
                Ok(self.open(id, circuit, payload))
            }
            Frame::Open { circuit, .. }
            | Frame::Data { circuit, .. }
            | Frame::Credit { circuit, .. }
            | Frame::Close { circuit, .. } => match end.circuits.get(&circuit) {
                Some(known) => {
                    let known = *known;
                    self.forward(known, side, &frame, bytes);
                    Ok(None)
                }
                // It ended meanwhile.
                None if circuit <= end.last => Ok(None),
                None => Err(Fault::Protocol("an unknown circuit")),
            },
        }
    }

    /// A machine has greeted. The newest socket wins.
    fn arrive(&mut self, id: u64, machine: String, greeting: Greeting) {
        let Some(old) = self.online.insert(machine, id) else {
            return;
        };
        let instance = |end: &End| end.greeting.map(|greeting| greeting.instance);
        let same = self.ends.get(&old).and_then(instance) == Some(greeting.instance);
        self.end(
            old,
            if same {
                Ending::Renewed
            } else {
                Ending::Replaced
            },
        );
    }

    fn open(&mut self, client: u64, number: u32, payload: &[u8]) -> Option<Absent> {
        let Some(request) = OpenRequest::decode(payload) else {
            self.turn_away(client, number, CloseCode::Protocol);
            return None;
        };
        let end = self.ends.get(&client)?;
        let account = end.account.clone();
        let has_room = |end: &End| end.circuits.len() < MAX_CIRCUITS;
        if !has_room(end) {
            self.turn_away(client, number, CloseCode::Busy);
            return None;
        }
        let machine = self.online.get(&request.target).copied();
        let found = machine.and_then(|machine| {
            let end = self.ends.get_mut(&machine)?;
            (end.account == account).then_some((machine, end))
        });
        let Some((machine, end)) = found else {
            return Some(Absent {
                circuit: number,
                machine: request.target,
            });
        };
        let theirs = end.last.checked_add(1).filter(|_| has_room(end));
        let Some(theirs) = theirs else {
            self.turn_away(client, number, CloseCode::Busy);
            return None;
        };
        end.last = theirs;
        let request = OpenRequest {
            target: String::new(),
            ..request
        };
        let frame = Frame::Open {
            circuit: theirs,
            payload: &request.encode(),
        }
        .encode();

        let mut meter = Meter::default();
        // The first frame of a circuit is never a breach.
        let _ = meter.count(
            Side::Client,
            &Frame::Open {
                circuit: number,
                payload,
            },
        );
        let id = self.new_id();
        self.circuits.insert(
            id,
            Circuit {
                account,
                meter,
                client: Direction::new(client, number),
                machine: Direction::new(machine, theirs),
                ended: false,
            },
        );
        for (socket, number) in [(client, number), (machine, theirs)] {
            if let Some(end) = self.ends.get_mut(&socket) {
                end.circuits.insert(number, id);
            }
        }
        self.add(id, Side::Machine, frame, true);
        None
    }

    fn forward(&mut self, id: u64, from: Side, frame: &Frame<'_>, bytes: &[u8]) {
        let Some(circuit) = self.circuits.get_mut(&id) else {
            return;
        };
        if let Frame::Close { code, .. } = frame {
            self.close_from(id, from, *code);
            return;
        }
        if circuit.ended {
            return;
        }
        if circuit.meter.count(from, frame).is_err() {
            let code = match frame {
                Frame::Open { .. } => CloseCode::Protocol,
                _ => CloseCode::Credit,
            };
            self.cut(id, code);
            return;
        }
        let to = other(from);
        let toward = circuit.toward(to);
        let Some(seat) = toward.seat else {
            return;
        };
        if let Frame::Credit { bytes, .. } = frame {
            // The meter keeps the sum under the window.
            toward.credit = toward.credit.saturating_add(*bytes);
            self.wake(seat.socket);
            return;
        }
        // A copy, so that a small frame does not keep the whole buffer of its socket.
        let mut copy = bytes.to_vec();
        Frame::renumber(&mut copy, seat.number);
        self.add(id, to, copy, matches!(frame, Frame::Open { .. }));
    }

    /// Makes a frame wait for one end of a circuit.
    fn add(&mut self, id: u64, to: Side, frame: Vec<u8>, is_open: bool) {
        let Some(circuit) = self.circuits.get_mut(&id) else {
            return;
        };
        let cost = cost(&frame);
        let account = circuit.account.clone();
        let toward = circuit.toward(to);
        toward.bytes += cost;
        if is_open {
            toward.open = Some(frame);
        } else {
            toward.frames.push_back(frame);
        }
        let socket = toward.seat.map(|seat| seat.socket);
        self.waiting += cost;
        *self.waiting_of.entry(account.clone()).or_default() += cost;
        if let Some(socket) = socket {
            self.wake(socket);
        }
        self.relieve(&account);
    }

    /// Closes the circuits that hold the most, until the rest fits.
    fn relieve(&mut self, account: &Arc<str>) {
        let of_account = |state: &Self| state.waiting_of.get(account).copied().unwrap_or(0);
        while of_account(self) > self.budget.account {
            if !self.cut_largest(Some(account)) {
                break;
            }
        }
        while self.waiting > self.budget.total {
            if !self.cut_largest(None) {
                break;
            }
        }
    }

    fn cut_largest(&mut self, account: Option<&Arc<str>>) -> bool {
        let of_account = |circuit: &Circuit| account.is_none_or(|a| circuit.account == *a);
        let circuits = self.circuits.iter();
        let circuits = circuits.filter(|(_, circuit)| of_account(circuit) && circuit.bytes() > 0);
        let Some((id, circuit)) = circuits.max_by_key(|(_, circuit)| circuit.bytes()) else {
            return false;
        };
        tracing::warn!(
            account = &*circuit.account,
            bytes = circuit.bytes(),
            "too much waits for slow readers: a connection is closed"
        );
        let id = *id;
        self.cut(id, CloseCode::Busy);
        true
    }

    fn release(&mut self, account: &Arc<str>, bytes: usize) {
        self.waiting -= bytes;
        if let Some(waiting) = self.waiting_of.get_mut(account) {
            *waiting -= bytes;
            if *waiting == 0 {
                self.waiting_of.remove(account);
            }
        }
    }

    /// This server closes a circuit: nothing that waits is delivered, and both ends are told.
    fn cut(&mut self, id: u64, code: CloseCode) {
        let Some(circuit) = self.circuits.get_mut(&id) else {
            return;
        };
        circuit.ended = true;
        let account = circuit.account.clone();
        // The machine has to see a circuit before it is told that it ended.
        let open = circuit.machine.open.take();
        let kept = open.as_deref().map_or(0, cost);
        let bytes = circuit.client.clear() + circuit.machine.clear() - kept;
        circuit.machine.open = open;
        circuit.machine.bytes = kept;
        let mut sockets = [None; 2];
        for (toward, socket) in [&mut circuit.client, &mut circuit.machine]
            .into_iter()
            .zip(&mut sockets)
        {
            toward.close = Some(code);
            *socket = toward.seat.map(|seat| seat.socket);
        }
        self.release(&account, bytes);
        for socket in sockets.into_iter().flatten() {
            self.wake(socket);
        }
    }

    /// One end closed a circuit or is gone. The other gets what was sent before, then is told.
    fn close_from(&mut self, id: u64, from: Side, code: CloseCode) {
        let Some(circuit) = self.circuits.get_mut(&id) else {
            return;
        };
        let was_ended = std::mem::replace(&mut circuit.ended, true);
        let to = circuit.toward(other(from));
        if !was_ended {
            to.close = Some(code);
        }
        let socket = to.seat.map(|seat| seat.socket);
        self.unseat(id, from);
        if let Some(socket) = socket {
            self.wake(socket);
        }
    }

    /// One end needs nothing more from a circuit.
    fn unseat(&mut self, id: u64, side: Side) {
        let Some(circuit) = self.circuits.get_mut(&id) else {
            return;
        };
        let account = circuit.account.clone();
        let toward = circuit.toward(side);
        let bytes = toward.clear();
        let seat = toward.seat.take();
        let is_over = circuit.client.seat.is_none() && circuit.machine.seat.is_none();
        if is_over {
            self.circuits.remove(&id);
        }
        self.release(&account, bytes);
        if let Some(seat) = seat
            && let Some(end) = self.ends.get_mut(&seat.socket)
        {
            end.circuits.remove(&seat.number);
        }
    }

    fn wake(&self, socket: u64) {
        if let Some(end) = self.ends.get(&socket) {
            end.work.notify_one();
        }
    }

    /// Closes a circuit that leads nowhere.
    pub fn turn_away(&mut self, id: u64, circuit: u32, code: CloseCode) {
        if let Some(end) = self.ends.get_mut(&id)
            && end.replies.len() < MOST_REFUSALS
        {
            let refusal = Frame::Close { circuit, code };
            end.replies.push_back(refusal.encode());
            end.work.notify_one();
        }
    }

    pub fn next_frame(&mut self, id: u64) -> Option<Vec<u8>> {
        let end = self.ends.get_mut(&id)?;
        if let Some(frame) = end.replies.pop_front() {
            return Some(frame);
        }
        if std::mem::take(&mut end.pong) {
            return Some(Frame::Pong.encode());
        }
        if end.greeting.is_some() && std::mem::take(&mut end.ping) {
            return Some(Frame::Ping { every: None }.encode());
        }
        let side = end.side();
        let turn = end.turn;
        let after = end.circuits.range(turn.saturating_add(1)..);
        let circuits = after.chain(end.circuits.range(..=turn));
        let in_turn: Vec<(u32, u64)> = circuits.map(|(number, id)| (*number, *id)).collect();
        // Lowest number first: a machine takes a lower one after a higher one for an old one.
        let opening = in_turn.iter().filter(|(_, id)| {
            let circuit = self.circuits.get_mut(id);
            circuit.is_some_and(|circuit| circuit.toward(side).open.is_some())
        });
        if let Some((_, circuit)) = opening.min().copied() {
            return self.take(circuit, side, Direction::next_open);
        }
        for (number, circuit) in in_turn {
            if let Some(frame) = self.take(circuit, side, |toward| toward.next(number)) {
                self.passed_turn(id, number);
                return Some(frame);
            }
            let known = self.circuits.get_mut(&circuit);
            if let Some(code) = known.and_then(|circuit| circuit.toward(side).close.take()) {
                self.unseat(circuit, side);
                self.passed_turn(id, number);
                return Some(
                    Frame::Close {
                        circuit: number,
                        code,
                    }
                    .encode(),
                );
            }
        }
        None
    }

    fn passed_turn(&mut self, id: u64, number: u32) {
        if let Some(end) = self.ends.get_mut(&id) {
            end.turn = number;
        }
    }

    /// Takes a frame that waits for one end, and counts it out.
    fn take(
        &mut self,
        circuit: u64,
        side: Side,
        next: impl FnOnce(&mut Direction) -> Option<Vec<u8>>,
    ) -> Option<Vec<u8>> {
        let circuit = self.circuits.get_mut(&circuit)?;
        let account = circuit.account.clone();
        let toward = circuit.toward(side);
        let before = toward.bytes;
        let frame = next(toward)?;
        let left = before - toward.bytes;
        self.release(&account, left);
        Some(frame)
    }

    #[cfg(test)]
    pub fn waiting(&self) -> (usize, usize, usize) {
        let counted: usize = self.circuits.values().map(Circuit::bytes).sum();
        assert_eq!(counted, self.waiting);
        assert_eq!(self.waiting_of.values().sum::<usize>(), self.waiting);
        (self.waiting, self.circuits.len(), self.ends.len())
    }
}

fn set_pace(end: &End, seconds: u16) {
    let pace = Duration::from_secs(seconds.into());
    end.pace
        .send_if_modified(|now| std::mem::replace(now, pace) != pace);
}

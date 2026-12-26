use super::*;
use futures_util::FutureExt;
use p256::ecdsa::{self, SigningKey, signature::Signer};
use rustycrew_peer::{DeviceKey, MachineSecret, PairingKey, Signature};
use rustycrew_proto::rpc::{Ping, Rpc};
use std::collections::VecDeque;

/// A machine at the other end of a socket, which moves only when it is told to.
struct Machine {
    link: Link,
    secret: MachineSecret,
    to_page: mpsc::UnboundedSender<Vec<u8>>,
    from_page: Rc<RefCell<VecDeque<Vec<u8>>>>,
    /// What the socket of the page says it holds.
    backlog: Rc<Cell<u32>>,
    closed: Rc<Cell<bool>>,
    refusal: Option<Refusal>,
    seen: Vec<Event>,
}

struct Pipe {
    out: Rc<RefCell<VecDeque<Vec<u8>>>>,
    backlog: Rc<Cell<u32>>,
    closed: Rc<Cell<bool>>,
}

impl Wire for Pipe {
    fn send(&self, bytes: &[u8]) -> bool {
        self.out.borrow_mut().push_back(bytes.to_vec());
        true
    }

    fn backlog(&self) -> u32 {
        self.backlog.get()
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.closed.set(true);
    }
}

const GREETING: Greeting = Greeting {
    versions: Versions::CURRENT,
    instance: [1; 16],
    ping_every: 30,
};

impl Machine {
    fn new(versions: Versions) -> (Self, Socket) {
        let (to_page, incoming) = mpsc::unbounded();
        let pipe = Pipe {
            out: Rc::default(),
            backlog: Rc::default(),
            closed: Rc::default(),
        };
        let machine = Self {
            link: Link::accept(
                Side::Machine,
                Greeting {
                    versions,
                    ..GREETING
                },
            ),
            secret: MachineSecret::generate().unwrap(),
            to_page,
            from_page: pipe.out.clone(),
            backlog: pipe.backlog.clone(),
            closed: pipe.closed.clone(),
            refusal: None,
            seen: Vec::new(),
        };
        let socket = Socket {
            wire: Box::new(pipe),
            incoming: incoming.boxed_local(),
        };
        (machine, socket)
    }

    fn circuit(&mut self) -> &mut rustycrew_peer::Circuit {
        self.link.circuit(1).unwrap()
    }

    /// Reads everything the page sent, and returns what there is to send back.
    fn turn(&mut self) -> Vec<Vec<u8>> {
        loop {
            let Some(bytes) = self.from_page.borrow_mut().pop_front() else {
                break;
            };
            let _ = self.link.receive(&bytes);
        }
        while let Some(event) = self.link.poll_event() {
            match event {
                LinkEvent::Asked { circuit, .. } => {
                    self.link.answer(circuit, &self.secret, vec![]).unwrap();
                }
                LinkEvent::Circuit { event, .. } => self.on_event(event),
                _ => {}
            }
        }
        std::iter::from_fn(|| self.link.poll_frame()).collect()
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Proven { .. } => match self.refusal {
                Some(refusal) => self.circuit().refuse(refusal).unwrap(),
                None => {
                    self.circuit().admit(b"desk").unwrap();
                    // Before the page could read that it is open.
                    self.circuit().send(Lane::Main, pong(1)).unwrap();
                }
            },
            Event::Body { stream, bytes } => {
                self.circuit().take(stream, bytes.len());
                self.seen.push(Event::Body { stream, bytes });
            }
            event => self.seen.push(event),
        }
    }

    fn bodies(&self) -> usize {
        let size = |event: &Event| match event {
            Event::Body { bytes, .. } => bytes.len(),
            _ => 0,
        };
        self.seen.iter().map(size).sum()
    }
}

fn pong(id: u64) -> Vec<u8> {
    serde_json::to_vec(&ServerFrame::Reply {
        id,
        outcome: Outcome::Ok(serde_json::Value::Null),
    })
    .unwrap()
}

async fn prove(challenge: Challenge, _: MachineKey) -> Result<Proof, String> {
    let key = SigningKey::from_slice(&[7; 32]).unwrap();
    let signature: ecdsa::Signature = key.sign(challenge.message());
    let point = key.verifying_key().to_sec1_point(false);
    Ok(Proof {
        device: DeviceKey::from_bytes(point.as_bytes()).unwrap(),
        signature: Signature::from_raw(&signature.to_bytes()).unwrap(),
        about: b"Firefox\nbrowser".to_vec(),
    })
}

/// Goes back and forth until the handshake is over.
fn connect(machine: &mut Machine, socket: Socket, goal: Goal) -> Result<(Line, Frames), Lost> {
    let mut entering = Box::pin(enter(socket, goal, "mac_1", [2; 16], prove));
    for _ in 0..10 {
        if let Some(entered) = (&mut entering).now_or_never() {
            return entered;
        }
        for frame in machine.turn() {
            machine.to_page.unbounded_send(frame).unwrap();
        }
    }
    panic!("the handshake does not end");
}

fn opened() -> (Machine, Line, Frames) {
    let (mut machine, socket) = Machine::new(Versions::CURRENT);
    let goal = Goal::Connect(machine.secret.public());
    let (line, mut frames) = connect(&mut machine, socket, goal).ok().unwrap();
    // What came with the answer, which the driver would read.
    let (incoming, _) = frames.driven_by.as_mut().unwrap();
    while let Some(Some(bytes)) = incoming.next().now_or_never() {
        line.0.receive(&bytes);
    }
    (machine, line, frames)
}

/// Lets both ends work until nothing moves. The driver of the page does it by hand here.
fn settle(machine: &mut Machine, line: &Line) {
    for _ in 0..50 {
        line.0.flush();
        for frame in machine.turn() {
            line.0.receive(&frame);
        }
    }
}

fn next(frames: &mut Frames) -> Option<ServerFrame> {
    frames.frames.next().now_or_never().flatten()
}

#[test]
fn messages_cross_in_both_directions() {
    let (mut machine, line, mut frames) = opened();
    settle(&mut machine, &line);
    assert!(matches!(
        next(&mut frames),
        Some(ServerFrame::Reply { id: 1, .. })
    ));
    let call = serde_json::to_string(&ClientFrame {
        id: 2,
        call: Ping {}.into_call(),
    });
    assert!(line.send(&call.unwrap()));
    machine
        .circuit()
        .send(Lane::Terminals, pong(3))
        .expect("the circuit is open");
    settle(&mut machine, &line);
    assert!(matches!(machine.seen[..], [Event::Message { .. }]));
    assert!(matches!(
        next(&mut frames),
        Some(ServerFrame::Reply { id: 3, .. })
    ));
}

#[test]
fn an_unreadable_frame_ends_the_line() {
    let (mut machine, line, _frames) = opened();
    machine
        .circuit()
        .send(Lane::Main, b"nonsense".to_vec())
        .unwrap();
    settle(&mut machine, &line);
    assert!(machine.closed.get());
    assert!(!line.send("{}"));
}

#[test]
fn a_refusal_and_a_wrong_key_are_told_apart() {
    for refusal in [Refusal::NotApproved, Refusal::NotAllowed] {
        let (mut machine, socket) = Machine::new(Versions::CURRENT);
        machine.refusal = Some(refusal);
        let goal = Goal::Connect(machine.secret.public());
        let lost = connect(&mut machine, socket, goal).err();
        assert_eq!(lost, Some(Lost::Refused(refusal)));
        assert!(machine.closed.get());
    }
    let (mut machine, socket) = Machine::new(Versions::CURRENT);
    let other = MachineSecret::generate().unwrap().public();
    let lost = connect(&mut machine, socket, Goal::Connect(other)).err();
    assert_eq!(lost, Some(Lost::WrongKey));
    let (mut machine, socket) = Machine::new(Versions::CURRENT);
    let code = PairingKey::from_code("7K2M-9QXD-0HTR").unwrap();
    let lost = connect(&mut machine, socket, Goal::Pair(code)).err();
    assert_eq!(lost, Some(Lost::WrongKey));
}

#[test]
fn a_relay_of_another_version_is_not_a_broken_one() {
    let later = Versions {
        oldest: 8,
        newest: 9,
    };
    let (mut machine, socket) = Machine::new(later);
    let goal = Goal::Connect(machine.secret.public());
    assert_eq!(connect(&mut machine, socket, goal).err(), Some(Lost::Relay));
}

#[test]
fn an_approval_that_cannot_sign_says_why() {
    let (mut machine, socket) = Machine::new(Versions::CURRENT);
    let goal = Goal::Connect(machine.secret.public());
    let refuse = async |_, _| Err("no key".to_owned());
    let mut entering = Box::pin(enter(socket, goal, "mac_1", [2; 16], refuse));
    for _ in 0..10 {
        if let Some(entered) = (&mut entering).now_or_never() {
            assert_eq!(entered.err(), Some(Lost::Here("no key".into())));
            return;
        }
        for frame in machine.turn() {
            machine.to_page.unbounded_send(frame).unwrap();
        }
    }
    panic!("the handshake does not end");
}

/// Sends `size` bytes and returns the answer once `answer` gave one.
fn upload(size: usize, answer: impl Fn(&mut Machine) -> bool) -> Result<Answer, RpcError> {
    let (mut machine, line, _frames) = opened();
    let progress = Cell::new(0);
    let read = async |from: u64, to: u64| Ok(vec![5; (to - from) as usize]);
    let sent = |bytes| progress.set(bytes);
    let mut asking = Box::pin(line.request(
        r#"{"method":"POST","path":"/api/x"}"#,
        size as u64,
        read,
        sent,
    ));
    for _ in 0..5_000 {
        if let Some(answered) = (&mut asking).now_or_never() {
            if answered.is_ok() && machine.bodies() == size {
                assert_eq!(progress.get(), size as u64);
            }
            return answered;
        }
        settle(&mut machine, &line);
        if answer(&mut machine) {
            settle(&mut machine, &line);
        }
    }
    panic!("the request does not end");
}

/// Answers `200` once the body is whole.
fn at_the_end(machine: &mut Machine) -> bool {
    let ended = machine.seen.iter().find_map(|event| match event {
        Event::End { stream } => Some(*stream),
        _ => None,
    });
    let Some(stream) = ended else {
        return false;
    };
    let circuit = machine.circuit();
    if circuit.respond(stream, br#"{"status":200}"#).is_err() {
        return false;
    }
    circuit.body(stream, b"done").unwrap();
    circuit.end(stream).is_ok()
}

#[test]
fn bodies_of_every_size_arrive_whole() {
    let chunk = CHUNK as usize;
    for size in [0, 1, chunk - 1, chunk, chunk + 1, 1_000_000] {
        let answer = upload(size, at_the_end).unwrap();
        assert_eq!((answer.head.status, &answer.body[..]), (200, &b"done"[..]));
    }
}

#[test]
fn the_largest_file_passes_and_one_byte_more_is_not_even_begun() {
    assert!(upload(MAX_ATTACHMENT_BYTES, at_the_end).is_ok());
    let refused = upload(MAX_ATTACHMENT_BYTES + 1, |_| panic!("it was begun"));
    assert_eq!(refused.unwrap_err().message, request::too_large().message);
}

#[test]
fn an_early_answer_stops_the_upload() {
    let answered = upload(1_000_000, |machine| {
        let head = machine.seen.iter().find_map(|event| match event {
            Event::Head { stream, .. } => Some(*stream),
            _ => None,
        });
        let Some(stream) = head else { return false };
        let circuit = machine.circuit();
        circuit.respond(stream, br#"{"status":403}"#).is_ok() && circuit.end(stream).is_ok()
    });
    assert_eq!(answered.unwrap().head.status, 403);
}

#[test]
fn a_dropped_request_is_given_up_at_the_machine() {
    let (mut machine, line, _frames) = opened();
    let read = async |_, _| Ok(Vec::new());
    let mut asking = Box::pin(line.request(r#"{"method":"GET","path":"/api/x"}"#, 0, read, |_| {}));
    assert!((&mut asking).now_or_never().is_none());
    settle(&mut machine, &line);
    drop(asking);
    settle(&mut machine, &line);
    let last = machine.seen.last().unwrap();
    let cancelled = matches!(
        last,
        Event::Reset {
            code: ResetCode::Cancelled,
            ..
        }
    );
    assert!(cancelled, "{last:?}");
    assert!(line.0.requests.borrow().is_empty());
}

#[test]
fn more_requests_than_fit_wait_for_their_turn() {
    let (mut machine, line, _frames) = opened();
    let read = async |_, _| Ok(Vec::new());
    let mut all: Vec<_> = (0..rustycrew_peer::MAX_STREAMS + 5)
        .map(|_| {
            Some(Box::pin(line.request(
                r#"{"method":"GET","path":"/x"}"#,
                0,
                read,
                |_| {},
            )))
        })
        .collect();
    let mut done = 0;
    for _ in 0..200 {
        for asking in &mut all {
            let answered = asking.as_mut().and_then(|asking| asking.now_or_never());
            if let Some(answered) = answered {
                assert!(answered.is_ok());
                *asking = None;
                done += 1;
            }
        }
        settle(&mut machine, &line);
        let ended: Vec<u32> = machine
            .seen
            .drain(..)
            .filter_map(|event| match event {
                Event::End { stream } => Some(stream),
                _ => None,
            })
            .collect();
        for stream in ended {
            let circuit = machine.circuit();
            circuit.respond(stream, br#"{"status":204}"#).unwrap();
            circuit.end(stream).unwrap();
        }
        settle(&mut machine, &line);
    }
    assert_eq!(done, all.len());
}

#[test]
fn a_full_socket_gets_nothing_more_until_it_empties() {
    let (mut machine, line, _frames) = opened();
    settle(&mut machine, &line);
    machine.backlog.set(BACKLOG);
    assert!(line.send("{}"));
    assert!(machine.from_page.borrow().is_empty());
    assert!(line.0.flush());
    machine.backlog.set(BACKLOG - 1);
    assert!(!line.0.flush());
    assert_eq!(machine.from_page.borrow().len(), 1);
}

#[test]
fn the_end_of_the_line_fails_what_waits_and_says_goodbye() {
    let (mut machine, line, frames) = opened();
    let read = async |_, _| Ok(Vec::new());
    let mut asking = Box::pin(line.request(r#"{"method":"GET","path":"/api/x"}"#, 0, read, |_| {}));
    assert!((&mut asking).now_or_never().is_none());
    drop(frames);
    assert!(asking.now_or_never().unwrap().is_err());
    assert!(machine.closed.get());
    machine.turn();
    let last = machine.seen.last();
    assert_eq!(last, Some(&Event::Closed(CloseCode::Done)));
    assert!(!line.send("{}"));
    // Twice does no harm.
    line.close();
}

#[test]
fn a_machine_that_revokes_ends_the_line() {
    let (mut machine, line, mut frames) = opened();
    settle(&mut machine, &line);
    machine.circuit().refuse(Refusal::NotApproved).unwrap();
    settle(&mut machine, &line);
    assert!(machine.closed.get());
    assert!(next(&mut frames).is_some());
    assert!(matches!(frames.frames.next().now_or_never(), Some(None)));
}

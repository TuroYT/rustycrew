//! An approved device that has gone bad: it holds the keys, so its frames open, and what they
//! say must still not harm the other end.

use p256::ecdsa::{self, SigningKey, signature::Signer};

use crate::{
    limits::{MAX_BODY, MAX_CHUNK, MAX_CLIENT_MESSAGE, MAX_HEAD, MAX_STREAMS, REQUEST_WINDOW},
    *,
};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test as test;

const DATA: u8 = 4;
const END: u8 = 5;
const START: u8 = 8;
const WHOLE: u8 = 9;

struct Bad {
    client: Link,
    machine: Link,
}

impl Bad {
    fn new() -> Self {
        let greeting = Greeting {
            versions: Versions::CURRENT,
            instance: [0; 16],
            ping_every: 20,
        };
        let secret = MachineSecret::from_bytes([1; 32]);
        let mut bad = Self {
            client: Link::dial(Side::Client, greeting),
            machine: Link::accept(Side::Machine, greeting),
        };
        bad.client.open(Goal::Connect(secret.public()), "").unwrap();
        for _ in 0..5 {
            while let Some(frame) = bad.client.poll_frame() {
                bad.machine.receive(&frame).unwrap();
            }
            while let Some(event) = bad.machine.poll_event() {
                match event {
                    LinkEvent::Asked { circuit, .. } => {
                        bad.machine.answer(circuit, &secret, vec![]).unwrap();
                    }
                    LinkEvent::Circuit { circuit, .. } => {
                        bad.machine.circuit(circuit).unwrap().admit(b"").unwrap();
                    }
                    _ => {}
                }
            }
            while let Some(frame) = bad.machine.poll_frame() {
                bad.client.receive(&frame).unwrap();
            }
            while let Some(event) = bad.client.poll_event() {
                if let LinkEvent::Circuit {
                    circuit,
                    event: Event::Sign { challenge, .. },
                } = event
                {
                    let key = SigningKey::from_slice(&[7; 32]).unwrap();
                    let signature: ecdsa::Signature = key.sign(challenge.message());
                    let point = key.verifying_key().to_sec1_point(false);
                    let proof = Proof {
                        device: DeviceKey::from_bytes(point.as_bytes()).unwrap(),
                        signature: Signature::from_raw(&signature.to_bytes()).unwrap(),
                        about: vec![],
                    };
                    bad.client.circuit(circuit).unwrap().prove(&proof).unwrap();
                }
            }
        }
        assert!(bad.client.circuit(1).unwrap().is_open());
        bad
    }

    /// Sends one inner frame as it is.
    fn say(&mut self, inner: &[u8]) {
        let frame = self.client.circuit(1).unwrap().seal_for_test(inner);
        self.machine.receive(&frame).unwrap();
    }

    fn data(&mut self, kind: u8, stream: u32, bytes: &[u8]) {
        self.say(&[&[kind], &stream.to_be_bytes()[..], bytes].concat());
    }

    /// What the machine's driver sees. It takes every body at once. The client hears of nothing
    /// but credit, since it keeps no count of what [`Self::say`] makes it send.
    fn seen(&mut self) -> Vec<Event> {
        let mut seen = Vec::new();
        while let Some(event) = self.machine.poll_event() {
            if let LinkEvent::Circuit { event, .. } = event {
                if let (Event::Body { stream, bytes }, Ok(live)) = (&event, self.machine.circuit(1))
                {
                    live.take(*stream, bytes.len());
                }
                seen.push(event);
            }
        }
        while let Some(frame) = self.machine.poll_frame() {
            if matches!(Frame::decode(&frame), Ok(Frame::Credit { .. })) {
                self.client.receive(&frame).unwrap();
            }
        }
        seen
    }

    fn assert_protocol_fault(&mut self, what: &str) {
        let seen = self.seen();
        assert!(
            matches!(seen.last(), Some(Event::Failed(Fault::Protocol(_)))),
            "{what}: {seen:?}"
        );
    }
}

/// Type, stream and content of an inner frame.
type Said = (u8, u32, Vec<u8>);

fn message(length: usize) -> Vec<u8> {
    u32::try_from(length).unwrap().to_be_bytes().to_vec()
}

#[test]
fn frames_that_mean_nothing_close_the_circuit() {
    let head = [message(1), vec![b'h']].concat();
    let cases: [(&str, Vec<Said>); 16] = [
        ("unknown type", vec![(99, 0, vec![1])]),
        ("a second proof", vec![(1, 0, vec![0; 129])]),
        ("an admission by the client", vec![(2, 0, vec![])]),
        ("a refusal by the client", vec![(3, 0, vec![1])]),
        ("an empty message", vec![(DATA, 1, message(0))]),
        (
            "a message too long",
            vec![(DATA, 1, message(MAX_CLIENT_MESSAGE + 1))],
        ),
        ("a head too long", vec![(START, 4, message(MAX_HEAD + 1))]),
        (
            "a request without head",
            vec![(START, 4, vec![0]), (END, 4, vec![])],
        ),
        ("a request cut in its head", vec![(WHOLE, 4, message(5))]),
        (
            "bytes after the end",
            vec![(WHOLE, 4, head.clone()), (DATA, 4, vec![1])],
        ),
        ("bytes of nothing", vec![(DATA, 4, head.clone())]),
        (
            "a request that starts twice",
            vec![(START, 4, head.clone()), (START, 4, head.clone())],
        ),
        // Its number was left out, so it can never be taken for one that has ended.
        (
            "a request after a later one",
            vec![(START, 6, head.clone()), (START, 5, head.clone())],
        ),
        ("a client on terminals", vec![(DATA, 2, head.clone())]),
        ("a client on watch", vec![(DATA, 3, head.clone())]),
        ("a reset of nothing", vec![(6, 9, vec![0])]),
    ];
    for (what, frames) in cases {
        let mut bad = Bad::new();
        for (kind, stream, bytes) in frames {
            bad.data(kind, stream, &bytes);
        }
        bad.assert_protocol_fault(what);
    }
}

#[test]
fn a_window_of_too_much_or_a_body_over_the_window_is_a_breach() {
    let mut bad = Bad::new();
    bad.data(7, 0, &1_u32.to_be_bytes());
    assert_eq!(bad.seen(), [Event::Failed(Fault::Credit)]);

    // The machine takes nothing here, so the window is never given back.
    let mut bad = Bad::new();
    bad.data(START, 4, &[message(1), vec![b'h']].concat());
    let mut sent = 5;
    let chunk = MAX_CHUNK - 5;
    while sent + chunk <= REQUEST_WINDOW as usize {
        bad.data(DATA, 4, &vec![0; chunk]);
        sent += chunk;
    }
    bad.data(DATA, 4, &vec![0; REQUEST_WINDOW as usize - sent]);
    assert!(bad.machine.circuit(1).unwrap().is_open());
    bad.data(DATA, 4, &[0]);
    assert_eq!(bad.seen().last(), Some(&Event::Failed(Fault::Credit)));
}

#[test]
fn one_stream_too_many_is_reset_and_a_flood_of_them_closes_the_circuit() {
    let head = [message(1), vec![b'h']].concat();
    let mut bad = Bad::new();
    for stream in 4..=MAX_STREAMS as u32 {
        bad.data(START, stream, &head);
    }
    assert_eq!(bad.seen().len(), MAX_STREAMS - 3);
    let extra = MAX_STREAMS as u32 + 1;
    bad.data(START, extra, &head);
    // What follows on that stream is ignored.
    bad.data(END, extra, b"more");
    assert_eq!(bad.seen(), []);
    assert!(bad.machine.circuit(1).unwrap().is_open());

    // Never reading the resets.
    let closed = (extra + 1..extra + 1_000).any(|stream| {
        if bad.machine.circuit(1).map_or(true, |live| !live.is_open()) {
            return true;
        }
        bad.data(START, stream, &head);
        let (control, requests) = bad.machine.circuit(1).unwrap().held_for_test();
        assert!(control <= 256 && requests <= MAX_STREAMS);
        false
    });
    assert!(closed);
}

#[test]
fn a_body_over_the_limit_ends_its_request_only() {
    let mut bad = Bad::new();
    bad.data(START, 4, &[message(1), vec![b'h']].concat());
    let mut left = MAX_BODY;
    while left > 0 {
        let chunk = left.min(MAX_CHUNK - 5);
        bad.data(DATA, 4, &vec![0; chunk]);
        left -= chunk;
        assert!(
            !bad.seen()
                .iter()
                .any(|event| matches!(event, Event::Reset { .. }))
        );
    }
    bad.data(DATA, 4, &[0]);
    let reset = Event::Reset {
        stream: 4,
        code: ResetCode::TooLarge,
    };
    // Still on its way when the machine gave up.
    bad.data(DATA, 4, &[0]);
    assert_eq!(bad.seen(), [reset]);
    assert!(bad.machine.circuit(1).unwrap().is_open());
}

#[test]
fn a_machine_that_answers_what_was_not_asked_is_cut() {
    let head = vec![0, 0, 0, 1, 1];
    for (kind, bytes) in [(DATA, head.clone()), (START, head), (6, vec![0])] {
        for asked in [false, true] {
            let mut bad = Bad::new();
            if asked {
                // Asked here, but not one frame of it has left.
                bad.client.circuit(1).unwrap().request(b"GET").unwrap();
            }
            let inner = [&[kind], &4_u32.to_be_bytes()[..], &bytes].concat();
            let frame = bad.machine.circuit(1).unwrap().seal_for_test(&inner);
            bad.client.receive(&frame).unwrap();
            assert!(matches!(
                bad.client.poll_event(),
                Some(LinkEvent::Circuit {
                    event: Event::Failed(Fault::Protocol(_)),
                    ..
                })
            ));
        }
    }
}

#[test]
fn resets_by_the_driver_stop_at_a_limit_when_nobody_reads_them() {
    let head = [message(1), vec![b'h']].concat();
    let mut bad = Bad::new();
    let mut given_up = 0;
    for stream in 4..1_000 {
        bad.data(WHOLE, stream, &head);
        while let Some(event) = bad.machine.poll_event() {
            match event {
                LinkEvent::Circuit {
                    circuit,
                    event: Event::Head { stream, .. },
                } => {
                    // A refused path. The frames of the machine are never sent.
                    let live = bad.machine.circuit(circuit).unwrap();
                    live.reset(stream, ResetCode::Cancelled);
                    given_up += 1;
                    assert!(live.held_for_test().0 <= 256);
                }
                LinkEvent::Circuit {
                    event: Event::Failed(fault),
                    ..
                } => {
                    assert!(matches!(fault, Fault::Protocol(_)));
                    assert_eq!(given_up, 257);
                    assert_eq!(bad.machine.circuit(1).unwrap().held_for_test(), (0, 0));
                    return;
                }
                _ => {}
            }
        }
    }
    panic!("{given_up} resets and still open");
}

#[test]
fn a_device_cannot_hold_much_in_messages_that_never_end() {
    let mut bad = Bad::new();
    bad.data(DATA, 1, &message(MAX_CLIENT_MESSAGE));
    let mut left = MAX_CLIENT_MESSAGE - 1;
    while left > 0 {
        let part = left.min(MAX_CHUNK - 5);
        bad.data(DATA, 1, &vec![0; part]);
        left -= part;
        assert_eq!(bad.seen(), []);
    }
    bad.data(START, 4, &[message(MAX_HEAD), vec![0; 1000]].concat());
    let live = bad.machine.circuit(1).unwrap();
    assert_eq!(live.assembling(), MAX_CLIENT_MESSAGE - 1 + 1000);
    live.reset(4, ResetCode::Cancelled);
    assert_eq!(live.assembling(), MAX_CLIENT_MESSAGE - 1);
    bad.data(DATA, 1, &[0]);
    assert_eq!(bad.seen().len(), 1);
    assert_eq!(bad.machine.circuit(1).unwrap().assembling(), 0);
}

/// Not a real fuzzer: the same inputs at each run.
#[test]
fn random_inner_frames_never_panic_and_never_pass_the_limits() {
    let mut state = 0x1234_5678_9abc_def0_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut bad = Bad::new();
    let machine = bad.machine.circuit(1).unwrap();
    let mut faults = 0;
    let mut heard = 0;
    for _ in 0..300_000 {
        let length = (next() % 60) as usize;
        let mut inner = vec![(next() % 11) as u8, 0, 0, 0, (next() % 80) as u8];
        // Small lengths, so that whole messages and heads come up.
        inner.extend((0..length).map(|at| match at % 4 {
            3 => (next() % 20) as u8,
            _ => (next() % 40 == 0).into(),
        }));
        if next() % 50 == 0 {
            inner.truncate((next() % 5) as usize);
        }
        if machine.hear_for_test(&inner).is_some() {
            faults += 1;
        }
        while let Some(event) = machine.poll_event() {
            heard += 1;
            if let Event::Body { stream, bytes } = event {
                machine.take(stream, bytes.len());
            }
        }
        let (control, requests) = machine.held_for_test();
        assert!(control <= 256 && requests <= MAX_STREAMS - 3);
    }
    assert!(
        faults > 100_000 && heard > 30_000,
        "{faults} faults, {heard} events"
    );
}

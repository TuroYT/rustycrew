//! Pairing, connection, and everything a hostile relay may try with them.

mod support;

use rustycrew_peer::*;
use support::{CODE, Device, World};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test as test;

const OTHER_CODE: &str = "0000-0000-0000";

#[test]
fn a_device_pairs_with_one_of_several_codes_then_connects() {
    let mut world = World::new();
    world.offer("first", OTHER_CODE);
    world.offer("second", CODE);
    world.offer("third", "ZZZZ-ZZZZ-ZZZZ");
    world.pair("7k2m 9qxd ohtr");
    world.run();
    let machine = world.secret.public();
    assert!(
        matches!(&world.at_client[0].1, Event::Sign { machine: pinned, .. } if *pinned == machine)
    );
    assert_eq!(
        world.at_machine[0].1,
        Event::Proven {
            device: world.device.key(),
            about: b"Firefox on Linux".to_vec(),
            code: Some("second".into()),
        }
    );
    assert_eq!(
        *world.last_at_client(),
        Event::Open {
            version: 1,
            about: b"desk".to_vec()
        }
    );

    world.connect();
    world.run();
    assert!(matches!(
        &world.last_at_machine(),
        Event::Proven { device, code: None, .. } if *device == world.device.key()
    ));
    assert!(matches!(world.last_at_client(), Event::Open { .. }));
    assert_eq!(world.client.unfinished() + world.machine.unfinished(), 0);
}

#[test]
fn wrong_used_and_expired_codes_look_the_same_from_outside() {
    // The machine offers the codes that are valid now, so a used or expired one is absent.
    for offered in [vec![], vec![OTHER_CODE], vec![OTHER_CODE; 5]] {
        let mut world = World::new();
        for code in offered {
            world.offer("another", code);
        }
        world.pair(CODE);
        world.run();
        world.assert_never_opened("no code fits");
        assert_eq!(*world.last_at_machine(), Event::Failed(Fault::Handshake));
        assert_eq!(*world.last_at_client(), Event::Closed(CloseCode::Handshake));
    }
}

#[test]
fn a_code_taken_during_the_handshake_is_refused_inside_the_session() {
    let mut world = World::new();
    world.offer("only", CODE);
    world.refusal = Some(Refusal::CodeGone);
    let circuit = world.pair(CODE);
    world.run();
    assert_eq!(*world.last_at_client(), Event::Refused(Refusal::CodeGone));
    assert_eq!(
        world.client.circuit(circuit).unwrap_err(),
        Misuse::NoCircuit
    );
    assert_eq!(
        world.machine.circuit(circuit).unwrap_err(),
        Misuse::NoCircuit
    );
}

#[test]
fn a_wrong_pinned_key_fails() {
    let mut world = World::new();
    let other = MachineSecret::from_bytes([6; 32]).public();
    world.client.open(Goal::Connect(other), "desk").unwrap();
    world.run();
    world.assert_never_opened("wrong key");
    assert_eq!(*world.last_at_client(), Event::Closed(CloseCode::Handshake));
}

/// `at` is the byte of the version or purpose inside the payload of `OPEN`.
fn with_changed_open(from: Side, at: usize, value: u8, pair: bool) -> World {
    let wide = Versions {
        oldest: 1,
        newest: 3,
    };
    let mut world = World::with_versions(wide, wide);
    world.offer("only", CODE);
    world.relay = Box::new(move |side, mut frame| {
        if side == from && matches!(Frame::decode(&frame), Ok(Frame::Open { .. })) {
            assert_ne!(frame[HEADER + at], value);
            frame[HEADER + at] = value;
        }
        vec![frame]
    });
    if pair {
        world.pair(CODE);
    } else {
        world.connect();
    }
    world.run();
    world
}

#[test]
fn a_relay_that_changes_the_offer_makes_the_handshake_fail() {
    for pair in [false, true] {
        for from in [Side::Client, Side::Machine] {
            // Oldest raised, newest lowered: a common version remains in both cases.
            for (at, value) in [(3, 2), (7, 1)] {
                let world = with_changed_open(from, at, value, pair);
                world.assert_never_opened("changed versions");
                assert_eq!(*world.last_at_machine(), Event::Failed(Fault::Handshake));
            }
        }
    }
    // A pairing presented as a connection, and the reverse.
    for (pair, purpose) in [(true, 2), (false, 1)] {
        with_changed_open(Side::Client, 8, purpose, pair).assert_never_opened("changed purpose");
    }
}

#[test]
fn a_relay_that_adds_to_an_offer_makes_the_handshake_fail() {
    for pair in [false, true] {
        for from in [Side::Client, Side::Machine] {
            let mut world = World::new();
            world.offer("only", CODE);
            world.relay = Box::new(move |side, mut frame| {
                if side == from && matches!(Frame::decode(&frame), Ok(Frame::Open { .. })) {
                    frame.push(0);
                }
                vec![frame]
            });
            if pair {
                world.pair(CODE);
            } else {
                world.connect();
            }
            world.run();
            world.assert_never_opened("a longer offer");
            assert_eq!(*world.last_at_machine(), Event::Failed(Fault::Handshake));
        }
    }

    // The target is for Connect, which may change it.
    let mut world = World::new();
    world.relay = Box::new(|side, frame| match Frame::decode(&frame) {
        Ok(Frame::Open { circuit, payload }) if side == Side::Client => {
            let mut request = OpenRequest::decode(payload).unwrap();
            assert_eq!(request.target, "desk");
            request.target.clear();
            let payload = &request.encode();
            vec![Frame::Open { circuit, payload }.encode()]
        }
        _ => vec![frame],
    });
    world.connect();
    world.run();
    assert!(matches!(world.last_at_client(), Event::Open { .. }));
}

#[test]
fn the_newest_common_version_is_chosen_and_none_is_explained_to_both() {
    let versions = |oldest, newest| Versions { oldest, newest };
    let mut world = World::with_versions(versions(1, 2), versions(2, 9));
    world.connect();
    world.run();
    assert!(matches!(
        world.last_at_client(),
        Event::Open { version: 2, .. }
    ));

    // Sockets agree on version 1 while the ranges of the sessions do not: seen through Connect,
    // whose own versions are what a greeting is compared with.
    let mut world = World::with_versions(versions(1, 2), versions(1, 9));
    world.relay = Box::new(|side, mut frame| {
        if side == Side::Machine && matches!(Frame::decode(&frame), Ok(Frame::Open { .. })) {
            frame[HEADER + 3] = 8;
        }
        vec![frame]
    });
    world.connect();
    world.run();
    assert_eq!(
        *world.last_at_client(),
        Event::Failed(Fault::Versions {
            ours: versions(1, 2),
            theirs: versions(8, 9),
        })
    );
}

#[test]
fn a_changed_byte_anywhere_in_the_handshake_makes_it_fail() {
    // Each data frame of the handshake: the two messages, then the proof and the verdict.
    let lengths = {
        let (seen, relay) = recorder();
        let mut world = World::new();
        world.offer("only", CODE);
        world.relay = relay;
        world.pair(CODE);
        world.run();
        let seen = seen.borrow();
        seen.iter()
            .map(|(_, frame)| frame.len())
            .collect::<Vec<_>>()
    };
    assert_eq!(lengths.len(), 4);
    for (which, length) in lengths.into_iter().enumerate() {
        // Every byte of the two messages that open the session, one in eleven of the others.
        for at in (HEADER..length).step_by(if which < 2 { 1 } else { 11 }) {
            let mut world = World::new();
            world.offer("only", CODE);
            let mut index = 0;
            world.relay = Box::new(move |_, mut frame| {
                if matches!(Frame::decode(&frame), Ok(Frame::Data { .. })) {
                    if index == which {
                        frame[at] ^= 1;
                    }
                    index += 1;
                }
                vec![frame]
            });
            world.pair(CODE);
            world.run();
            let opened = world
                .at_client
                .iter()
                .any(|(_, event)| matches!(event, Event::Open { .. }));
            assert!(!opened, "message {which}, byte {at}");
        }
    }
}

type Seen = std::rc::Rc<std::cell::RefCell<Vec<(Side, Vec<u8>)>>>;

/// A relay that keeps a copy of every data frame.
fn recorder() -> (Seen, support::Relay) {
    let seen = Seen::default();
    let copy = seen.clone();
    let relay = move |side, frame: Vec<u8>| {
        if matches!(Frame::decode(&frame), Ok(Frame::Data { .. })) {
            copy.borrow_mut().push((side, frame.clone()));
        }
        vec![frame]
    };
    (seen, Box::new(relay))
}

#[test]
fn a_relay_that_puts_its_own_key_in_place_fails() {
    // It answers itself, as a machine with another key, whatever code it guesses.
    for pair in [false, true] {
        let mut world = World::new();
        let pinned = world.secret.public();
        world.secret = MachineSecret::from_bytes([66; 32]);
        world.offer("guess", OTHER_CODE);
        let goal = if pair {
            Goal::Pair(PairingKey::from_code(CODE).unwrap())
        } else {
            Goal::Connect(pinned)
        };
        world.client.open(goal, "desk").unwrap();
        world.run();
        world.assert_never_opened("the relay's own key");
    }
}

/// Takes the client's part of a recorded conversation and says it again to the machine.
fn replay(pair: bool) -> World {
    let (seen, relay) = recorder();
    let mut world = World::new();
    world.offer("only", CODE);
    world.relay = relay;
    if pair {
        world.pair(CODE);
    } else {
        world.connect();
    }
    world.run();
    world
        .client
        .circuit(1)
        .unwrap()
        .send(Lane::Main, b"run something".to_vec())
        .unwrap();
    world.run();
    assert!(matches!(world.last_at_machine(), Event::Message { .. }));

    let mut again = World::new();
    again.offer("only", CODE);
    let hello = Frame::Hello(support::GREETING).encode();
    again.machine.receive(&hello).unwrap();
    let open = OpenRequest {
        versions: Versions::CURRENT,
        purpose: if pair {
            Purpose::Pair
        } else {
            Purpose::Connect
        },
        target: String::new(),
        more: vec![],
    };
    let open = Frame::Open {
        circuit: 1,
        payload: &open.encode(),
    }
    .encode();
    again.machine.receive(&open).unwrap();
    again.machine_events();
    for (side, frame) in seen.borrow().iter() {
        if *side == Side::Client {
            again.machine.receive(frame).unwrap();
            again.machine_events();
        }
    }
    again
}

#[test]
fn a_relay_that_replays_a_client_gets_nothing() {
    for pair in [false, true] {
        let again = replay(pair);
        // The first message opens, since the machine cannot know it is old. The proof does not.
        again.assert_never_opened("replayed");
        assert_eq!(*again.last_at_machine(), Event::Failed(Fault::Altered));
        assert_eq!(again.at_machine.len(), 1);
    }
}

#[test]
fn a_relay_that_joins_two_sessions_breaks_both() {
    let mut world = World::new();
    let first = world.connect();
    let second = world.connect();
    world.relay = Box::new(move |side, mut frame| {
        if side == Side::Machine
            && let Ok(Frame::Data { circuit, .. }) = Frame::decode(&frame)
        {
            Frame::renumber(&mut frame, if circuit == first { second } else { first });
        }
        vec![frame]
    });
    world.run();
    world.assert_never_opened("crossed");

    // Two devices, each open, whose later frames are crossed.
    let (mut world, first) = World::open();
    let second = world.connect();
    world.run();
    world.relay = Box::new(move |_, mut frame| {
        if let Ok(Frame::Data { circuit, .. }) = Frame::decode(&frame) {
            Frame::renumber(&mut frame, if circuit == first { second } else { first });
        }
        vec![frame]
    });
    let message = b"for the first".to_vec();
    let live = world.machine.circuit(first).unwrap();
    live.send(Lane::Main, message).unwrap();
    world.run();
    assert_eq!(
        world.at_client.last().unwrap(),
        &(second, Event::Failed(Fault::Altered))
    );
}

/// Runs a connection up to the moment where the device signs, and gives its answer to `sign`.
fn proven_with(sign: impl FnOnce(&Challenge) -> Proof) -> World {
    let mut world = World::new();
    let circuit = world.connect();
    let mut sign = Some(sign);
    for _ in 0..10 {
        while let Some(frame) = world.client.poll_frame() {
            world.machine.receive(&frame).unwrap();
        }
        world.machine_events();
        while let Some(frame) = world.machine.poll_frame() {
            world.client.receive(&frame).unwrap();
        }
        while let Some(event) = world.client.poll_event() {
            let LinkEvent::Circuit { event, .. } = event else {
                continue;
            };
            if let Event::Sign { challenge, .. } = &event {
                let proof = sign.take().unwrap()(challenge);
                let live = world.client.circuit(circuit).unwrap();
                live.prove(&proof).unwrap();
            }
            world.at_client.push((circuit, event));
        }
    }
    world
}

#[test]
fn a_proof_is_worth_nothing_elsewhere_or_with_another_key() {
    let good = proven_with(|challenge| Device::new(7).proof(challenge));
    assert!(matches!(good.last_at_client(), Event::Open { .. }));

    // The signature of another connection, as a hostile machine could keep it.
    let mut old = None;
    proven_with(|challenge| old.insert(Device::new(7).proof(challenge)).clone());
    let replayed = proven_with(|_| old.unwrap());
    // A signature by one key, said to be of another.
    let swapped = proven_with(|challenge| Proof {
        device: Device::new(8).key(),
        ..Device::new(7).proof(challenge)
    });
    for world in [replayed, swapped] {
        world.assert_never_opened("a wrong proof");
        assert_eq!(*world.last_at_machine(), Event::Failed(Fault::Proof));
    }
}

#[test]
fn a_revoked_device_hears_it_from_the_machine_itself() {
    let (mut world, circuit) = World::open();
    let live = world.machine.circuit(circuit).unwrap();
    live.send(Lane::Main, vec![0; 100_000]).unwrap();
    live.refuse(Refusal::NotApproved).unwrap();
    assert!(!live.is_open());
    assert_eq!(live.send(Lane::Main, vec![1]), Err(Misuse::NotNow));
    world.run();
    // What waited was dropped.
    assert_eq!(
        world.at_client,
        [(circuit, Event::Refused(Refusal::NotApproved))]
    );
}

/// A machine with five commands of a device that its driver has not read yet.
fn with_unread_commands() -> (World, u32) {
    let (mut world, circuit) = World::open();
    world.machine_reads = false;
    let live = world.client.circuit(circuit).unwrap();
    for _ in 0..4 {
        live.send(Lane::Main, b"rm".to_vec()).unwrap();
    }
    let stream = live.request(b"POST /api/upload").unwrap();
    live.body(stream, b"bytes").unwrap();
    live.end(stream).unwrap();
    world.run();
    (world, circuit)
}

#[test]
fn a_revocation_also_stops_what_the_device_had_already_sent() {
    let revoke: [fn(&mut Circuit); 2] = [
        |live| live.refuse(Refusal::NotApproved).unwrap(),
        |live| live.close(CloseCode::Done),
    ];
    for revoke in revoke {
        // While the driver is not reading, or in the middle of its reading.
        for read in [0, 1] {
            let (mut world, circuit) = with_unread_commands();
            for _ in 0..read {
                assert!(matches!(
                    world.machine.poll_event(),
                    Some(LinkEvent::Circuit {
                        event: Event::Message { .. },
                        ..
                    })
                ));
            }
            revoke(world.machine.circuit(circuit).unwrap());
            assert_eq!(world.machine.poll_event(), None);
            world.machine_reads = true;
            world.run();
            assert_eq!(world.at_machine, []);
            assert!(matches!(
                world.last_at_client(),
                Event::Refused(Refusal::NotApproved) | Event::Closed(CloseCode::Done)
            ));
        }

        // The device left right after its commands. Read or revoked, they never run after it.
        let (mut world, circuit) = with_unread_commands();
        world.client.close(circuit, CloseCode::Done);
        world.run();
        revoke(world.machine.circuit(circuit).unwrap());
        world.machine_reads = true;
        world.run();
        assert_eq!(
            world.at_machine,
            [(circuit, Event::Closed(CloseCode::Done))]
        );
    }

    // Without a revocation, what a device said before it left still counts.
    let (mut world, circuit) = with_unread_commands();
    world.client.close(circuit, CloseCode::Done);
    world.machine_reads = true;
    world.run();
    assert_eq!(world.at_machine.len(), 8);
}

#[test]
fn a_dead_circuit_does_not_ask_for_a_decision() {
    // The machine closes it for its time, or the client leaves, before the driver has read.
    for by_machine in [true, false] {
        let mut world = World::new();
        world.offer("only", CODE);
        let circuit = world.pair(CODE);
        while !format!("{:?}", world.client.circuit(circuit)).contains("proved") {
            assert!(world.step());
        }
        // The proof arrives, and the driver of the machine does not read it.
        while let Some(frame) = world.client.poll_frame() {
            world.machine.receive(&frame).unwrap();
        }
        if by_machine {
            let live = world.machine.circuit(circuit).unwrap();
            assert!(format!("{live:?}").contains("judging"));
            live.close(CloseCode::Timeout);
        } else {
            world.client.close(circuit, CloseCode::Done);
            let close = world.client.poll_frame().unwrap();
            world.machine.receive(&close).unwrap();
        }
        world.run();
        world.assert_never_opened("a dead circuit");
    }
}

#[test]
fn calls_out_of_turn_change_nothing() {
    let mut world = World::new();
    let circuit = world.connect();
    let proof = world.device.proof(&any_challenge());
    let live = world.client.circuit(circuit).unwrap();
    assert_eq!(live.prove(&proof), Err(Misuse::NotNow));
    assert_eq!(live.admit(b""), Err(Misuse::NotNow));
    assert_eq!(live.refuse(Refusal::NotAllowed), Err(Misuse::WrongSide));
    assert_eq!(live.send(Lane::Main, vec![1]), Err(Misuse::NotNow));
    assert_eq!(live.request(b"{}"), Err(Misuse::NotNow));
    world.run();
    assert!(world.client.circuit(circuit).unwrap().is_open());
}

/// The challenge of some other connection.
fn any_challenge() -> Challenge {
    let mut kept = None;
    proven_with(|challenge| {
        kept = Some(challenge.clone());
        Device::new(7).proof(challenge)
    });
    kept.unwrap()
}

/// A signer that answers later, as WebCrypto and the Keystore do.
struct Later(Device);

impl DeviceSigner for Later {
    type Error = KeyError;

    fn key(&self) -> DeviceKey {
        self.0.key()
    }

    async fn sign(&self, challenge: &Challenge) -> Result<Signature, KeyError> {
        let mut asked = false;
        std::future::poll_fn(|context| {
            if std::mem::replace(&mut asked, true) {
                return std::task::Poll::Ready(());
            }
            context.waker().wake_by_ref();
            std::task::Poll::Pending
        })
        .await;
        Ok(self.0.proof(challenge).signature)
    }
}

#[test]
fn a_signer_may_answer_later() {
    let world = proven_with(|challenge| {
        let signer = Later(Device::new(7));
        let making = Proof::make(&signer, challenge, vec![]);
        let mut making = std::pin::pin!(making);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(making.as_mut().poll(&mut context).is_pending());
        match making.as_mut().poll(&mut context) {
            std::task::Poll::Ready(proof) => proof.unwrap(),
            std::task::Poll::Pending => panic!("the signer never answers"),
        }
    });
    assert!(matches!(world.last_at_client(), Event::Open { .. }));
}

#[test]
fn codes_are_typed_forgivingly_and_nothing_else_passes() {
    let key = |typed: &str| PairingKey::from_code(typed).map(|key| *key.expose());
    let plain = key(CODE).unwrap();
    assert_eq!(key("7k2m9qxdohtr"), Ok(plain));
    assert_eq!(key(" 7K2M 9QXD 0HTR\n"), Ok(plain));
    assert_eq!(key("il00-0000-0000"), key("1100-0000-0000"));
    assert_ne!(key(OTHER_CODE), Ok(plain));
    for wrong in ["", "7K2M-9QXD-0HT", "7K2M-9QXD-0HTRZ", "7K2M-9QXD-0HTU"] {
        assert_eq!(key(wrong), Err(KeyError::Code), "{wrong:?}");
    }
    // HKDF-SHA256, computed with another implementation. A change ends every code already given.
    assert_eq!(plain[..4], [0x97, 0x93, 0x71, 0xcb]);
}

#[test]
fn keys_and_signatures_of_the_wrong_kind_are_refused() {
    let good = *Device::new(7).key().as_bytes();
    assert!(DeviceKey::from_bytes(&good).is_ok());
    let mut off_the_curve = good;
    off_the_curve[64] ^= 1;
    let mut compressed = good[..33].to_vec();
    compressed[0] = 2;
    for wrong in [&off_the_curve[..], &good[..64], &compressed, &[0; 65], &[]] {
        assert_eq!(DeviceKey::from_bytes(wrong), Err(KeyError::DeviceKey));
    }
    for wrong in [&[0; 64][..], &[1; 63], &[1; 65], &[0xff; 64]] {
        assert_eq!(Signature::from_raw(wrong), Err(KeyError::Signature));
    }
    // The same signature in the form of the Android Keystore: r = 1 and s = 2.
    let mut raw = [0; 64];
    raw[31] = 1;
    raw[63] = 2;
    assert_eq!(
        Signature::from_der(&[0x30, 6, 2, 1, 1, 2, 1, 2]),
        Signature::from_raw(&raw)
    );
    assert_eq!(
        Signature::from_der(&[0x30, 6, 2, 1, 1]),
        Err(KeyError::Signature)
    );
}

#[test]
fn no_debug_output_holds_a_secret() {
    let mut world = World::new();
    world.offer("the id", CODE);
    let circuit = world.pair(CODE);
    let mut shown = String::new();
    let secret = [0xab; 32];
    let goal = Goal::Pair(PairingKey::from_bytes(secret));
    shown += &format!("{:?}", MachineSecret::from_bytes(secret));
    shown += &format!("{:?} {goal:?}", PairingKey::from_bytes(secret));
    shown += &format!("{:?}", world.codes);
    loop {
        shown += &format!("{:?} {:?}", world.client, world.machine);
        if let Ok(live) = world.client.circuit(circuit) {
            shown += &format!("{live:?}");
        }
        if !world.step() {
            break;
        }
    }
    shown += &format!("{:?} {:?}", world.at_client, world.at_machine);
    let event = Event::Message {
        lane: Lane::Main,
        bytes: b"private".to_vec(),
    };
    shown += &format!("{event:?}");
    assert!(shown.contains("open") && shown.contains("Message(Main, 7 B)"));
    let key = PairingKey::from_code(CODE).unwrap();
    for secret in [
        &secret[..],
        key.expose(),
        world.secret.expose(),
        b"private",
        b"Firefox",
    ] {
        let decimal = format!("{secret:?}");
        assert!(!shown.contains(decimal.trim_matches(['[', ']'])), "{shown}");
        let hex: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
        assert!(!shown.contains(&hex[..12]), "{shown}");
    }
    assert!(!shown.contains("7K2M"));
}

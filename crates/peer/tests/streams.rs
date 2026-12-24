//! The streams of an open circuit: limits, credit, order, and faults that stay in their circuit.

mod support;

use rustycrew_peer::*;
use support::{Seeded, World};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test as test;

fn messages(events: &[(u32, Event)]) -> Vec<&[u8]> {
    events
        .iter()
        .filter_map(|(_, event)| match event {
            Event::Message { bytes, .. } => Some(bytes.as_slice()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_message_at_the_limit_arrives_whole_and_one_byte_more_is_refused() {
    let (mut world, circuit) = World::open();
    let largest = Seeded(2).bytes(MAX_MESSAGE);
    let live = world.machine.circuit(circuit).unwrap();
    assert_eq!(
        live.send(Lane::Main, vec![0; MAX_MESSAGE + 1]),
        Err(Misuse::Size)
    );
    assert_eq!(live.send(Lane::Main, vec![]), Err(Misuse::Size));
    live.send(Lane::Main, largest.clone()).unwrap();
    live.send(Lane::Main, b"next".to_vec()).unwrap();
    world.relay = Box::new(|_, frame| {
        assert!(frame.len() <= HEADER + MAX_PAYLOAD);
        vec![frame]
    });
    world.run();
    let received = messages(&world.at_client);
    assert_eq!(received.len(), 2);
    assert!(received[0] == largest);
    assert_eq!(received[1], b"next");
}

#[test]
fn an_altered_repeated_moved_or_lost_frame_closes_the_circuit() {
    type Damage = fn(usize, Vec<u8>) -> Vec<Vec<u8>>;
    let altered: Damage = |index, mut frame| {
        if index == 1 {
            let last = frame.len() - 1;
            frame[last] ^= 0x80;
        }
        vec![frame]
    };
    let repeated: Damage = |index, frame| vec![frame; if index == 1 { 2 } else { 1 }];
    let lost: Damage = |index, frame| if index == 1 { vec![] } else { vec![frame] };
    let cut: Damage = |index, mut frame| {
        if index == 1 {
            frame.truncate(HEADER + TAG_BYTES - 1);
        }
        vec![frame]
    };
    for (what, damage, expected) in [
        ("altered", altered, 1),
        ("repeated", repeated, 2),
        ("lost", lost, 1),
        ("cut", cut, 1),
    ] {
        let (mut world, circuit) = World::open();
        let mut index = 0;
        world.relay = Box::new(move |side, frame| {
            if side == Side::Client {
                return vec![frame];
            }
            index += 1;
            damage(index - 1, frame)
        });
        for number in 0..4 {
            // Each fills more than half a frame, so each has its own.
            let live = world.machine.circuit(circuit).unwrap();
            live.send(Lane::Terminals, vec![number; MAX_CHUNK - 9])
                .unwrap();
        }
        world.run();
        assert_eq!(messages(&world.at_client).len(), expected, "{what}");
        assert_eq!(*world.last_at_client(), Event::Failed(Fault::Altered));
        assert_eq!(*world.last_at_machine(), Event::Closed(CloseCode::Protocol));
    }

    // Moved: the second before the first.
    let (mut world, circuit) = World::open();
    let mut kept = None;
    world.relay = Box::new(move |side, frame| match (side, kept.take()) {
        (Side::Client, held) => {
            kept = held;
            vec![frame]
        }
        (Side::Machine, None) => {
            kept = Some(frame);
            vec![]
        }
        (Side::Machine, Some(first)) => vec![frame, first],
    });
    let live = world.machine.circuit(circuit).unwrap();
    live.send(Lane::Main, vec![1; MAX_CHUNK - 9]).unwrap();
    live.send(Lane::Main, vec![2; MAX_CHUNK - 9]).unwrap();
    world.run();
    assert_eq!(world.at_client.len(), 1);
    assert_eq!(*world.last_at_client(), Event::Failed(Fault::Altered));
}

/// Data bytes that the machine sends until it has to stop.
fn sent_by_machine(world: &mut World) -> usize {
    let mut sent = 0;
    while let Some(frame) = world.machine.poll_frame() {
        if let Ok(Frame::Data { payload, .. }) = Frame::decode(&frame) {
            sent += payload.len();
        }
        world.client.receive(&frame).unwrap();
    }
    sent
}

#[test]
fn a_client_that_stops_reading_stops_the_machine_at_the_credit() {
    let (mut world, circuit) = World::open();
    world.client_reads = false;
    let live = world.machine.circuit(circuit).unwrap();
    for _ in 0..100 {
        live.send(Lane::Main, vec![7; 10_000]).unwrap();
    }
    let sent = sent_by_machine(&mut world);
    let credit = CIRCUIT_CREDIT as usize;
    assert!(sent <= credit && sent > credit - 2 * MAX_PAYLOAD, "{sent}");
    // Nothing leaves at zero credit, and no grant comes while events wait.
    assert_eq!(world.client.poll_frame(), None);
    assert_eq!(sent_by_machine(&mut world), 0);
    let live = world.machine.circuit(circuit).unwrap();
    assert!(live.waiting(Lane::Main) > 700_000);

    world.client_reads = true;
    world.run();
    assert_eq!(messages(&world.at_client).len(), 100);
    let live = world.machine.circuit(circuit).unwrap();
    assert_eq!(live.waiting(Lane::Main), 0);
}

#[test]
fn more_than_the_credit_or_a_grant_of_too_much_closes_the_circuit() {
    let (mut world, circuit) = World::open();
    let payload = &[0; 100];
    let grant = Frame::Credit {
        circuit,
        bytes: 1_000_000,
    }
    .encode();
    world.machine.receive(&grant).unwrap();
    world.run();
    assert_eq!(*world.last_at_machine(), Event::Failed(Fault::Credit));
    assert_eq!(*world.last_at_client(), Event::Closed(CloseCode::Credit));

    // Bytes that do not even open count first: here during the handshake.
    let mut world = World::new();
    let circuit = world.connect();
    world.step();
    let data = Frame::Data { circuit, payload }.encode();
    world.machine.receive(&data).unwrap();
    world.machine_events();
    assert_eq!(*world.last_at_machine(), Event::Failed(Fault::Handshake));
}

#[test]
fn credit_forged_by_a_relay_closes_the_circuit_instead_of_filling_memory() {
    let (mut world, circuit) = World::open();
    world.machine_reads = false;
    let live = world.client.circuit(circuit).unwrap();
    for _ in 0..100 {
        live.send(Lane::Main, vec![7; 10_000]).unwrap();
    }
    let mut arrived = 0;
    while let Some(frame) = world.client.poll_frame() {
        let Ok(Frame::Data { payload, .. }) = Frame::decode(&frame) else {
            panic!("only data is waiting");
        };
        let bytes = payload.len() as u32;
        arrived += payload.len();
        world.machine.receive(&frame).unwrap();
        let forged = Frame::Credit { circuit, bytes }.encode();
        world.client.receive(&forged).unwrap();
        if !world.machine.circuit(circuit).unwrap().is_open() {
            break;
        }
    }
    let credit = CIRCUIT_CREDIT as usize;
    assert!(arrived > credit && arrived <= credit + MAX_PAYLOAD);
    world.machine_reads = true;
    world.run();
    assert_eq!(*world.last_at_machine(), Event::Failed(Fault::Credit));
}

#[test]
fn a_refusal_does_not_wait_for_a_client_that_grants_nothing() {
    // An inner frame of one byte, encrypted.
    let refusal = 5 + 1 + TAG_BYTES;
    for (left, frames) in [(refusal, 2), (refusal - 1, 1), (0, 1)] {
        let (mut world, circuit) = World::open();
        world.client_reads = false;
        let live = world.machine.circuit(circuit).unwrap();
        for _ in 0..15 {
            live.send(Lane::Main, vec![7; MAX_CHUNK - 9]).unwrap();
        }
        // The answer of the handshake, then the admission: "desk" in an inner frame.
        let before = 48 + 5 + 4 + TAG_BYTES;
        let room = CIRCUIT_CREDIT as usize - before - sent_by_machine(&mut world);
        let live = world.machine.circuit(circuit).unwrap();
        live.send(Lane::Main, vec![7; room - left - TAG_BYTES - 9])
            .unwrap();
        assert_eq!(sent_by_machine(&mut world), room - left);

        let live = world.machine.circuit(circuit).unwrap();
        live.refuse(Refusal::NotApproved).unwrap();
        let sent: Vec<_> = std::iter::from_fn(|| world.machine.poll_frame()).collect();
        assert_eq!(sent.len(), frames, "{left} bytes of credit");
        let code = CloseCode::Done;
        assert_eq!(sent.last(), Some(&Frame::Close { circuit, code }.encode()));
        assert_eq!(
            world.machine.circuit(circuit).unwrap_err(),
            Misuse::NoCircuit
        );
    }
}

/// One letter for each frame, by what it carries.
#[test]
fn terminals_go_first_then_messages_and_one_request_frame_in_nine() {
    let (mut world, circuit) = World::open();
    let live = world.client.circuit(circuit).unwrap();
    let stream = live.request(b"GET /attachment").unwrap();
    live.end(stream).unwrap();
    world.run();
    world.at_client.clear();

    let live = world.machine.circuit(circuit).unwrap();
    live.respond(stream, b"200").unwrap();
    live.body(stream, &[1; 40_000]).unwrap();
    // Each message fills one frame.
    let full = MAX_CHUNK - 9;
    for _ in 0..5 {
        live.send(Lane::Watch, vec![2; full]).unwrap();
        live.send(Lane::Main, vec![3; full]).unwrap();
        live.send(Lane::Terminals, vec![4; full]).unwrap();
    }
    // The client reads each frame at once, so credit never decides here.
    let mut order = String::new();
    while let Some(frame) = world.machine.poll_frame() {
        world.client.receive(&frame).unwrap();
        while let Some(event) = world.client.poll_event() {
            order.push(match event {
                LinkEvent::Circuit { event, .. } => match event {
                    Event::Message { lane, .. } => match lane {
                        Lane::Terminals => 't',
                        Lane::Main => 'm',
                        Lane::Watch => 'w',
                    },
                    Event::Body { .. } => 'h',
                    _ => continue,
                },
                _ => continue,
            });
        }
        while let Some(frame) = world.client.poll_frame() {
            world.machine.receive(&frame).unwrap();
        }
    }
    assert_eq!(order, "tttttmmmhmmwwwwwhh");
}

#[test]
fn requests_take_turns_and_share_one_window() {
    let (mut world, circuit) = World::open();
    let live = world.client.circuit(circuit).unwrap();
    let streams: Vec<u32> = (0..3)
        .map(|_| {
            let stream = live.request(b"GET").unwrap();
            live.end(stream).unwrap();
            stream
        })
        .collect();
    world.run();
    world.at_client.clear();
    for stream in &streams {
        let live = world.machine.circuit(circuit).unwrap();
        live.respond(*stream, b"200").unwrap();
        assert_eq!(live.body(*stream, &[0; 200_000]).unwrap(), BODY_BUFFER - 7);
        assert_eq!(live.body(*stream, &[0; 10]).unwrap(), 0);
    }
    // The client reads its events but never takes the bodies.
    world.run();
    let bodies: Vec<(u32, usize)> = world
        .at_client
        .iter()
        .filter_map(|(_, event)| match event {
            Event::Body { stream, bytes } => Some((*stream, bytes.len())),
            _ => None,
        })
        .collect();
    let order: Vec<u32> = bodies.iter().map(|(stream, _)| *stream).collect();
    assert_eq!(order[..6], [streams.clone(), streams.clone()].concat());
    let total: usize = bodies.iter().map(|(_, length)| length).sum();
    let window = REQUEST_WINDOW as usize;
    assert!(total <= window && total > window - MAX_CHUNK, "{total}");

    // Lanes still pass, and giving up two requests lets the third end.
    let live = world.machine.circuit(circuit).unwrap();
    live.end(streams[2]).unwrap();
    live.send(Lane::Main, b"still here".to_vec()).unwrap();
    world.run();
    assert_eq!(messages(&world.at_client), [b"still here"]);
    let live = world.client.circuit(circuit).unwrap();
    live.reset(streams[0], ResetCode::Cancelled);
    live.reset(streams[1], ResetCode::Cancelled);
    world.run();
    assert_eq!(*world.last_at_client(), Event::End { stream: streams[2] });
    assert!(world.at_machine.iter().any(|(_, event)| {
        *event
            == Event::Reset {
                stream: streams[0],
                code: ResetCode::Cancelled,
            }
    }));
    let live = world.machine.circuit(circuit).unwrap();
    assert_eq!(live.body(streams[0], &[1]), Err(Misuse::NoStream));
}

/// Sends a body both ways and returns what the machine received.
fn upload(world: &mut World, circuit: u32, bytes: &[u8]) -> (usize, Option<Event>) {
    let live = world.client.circuit(circuit).unwrap();
    let stream = live.request(b"POST").unwrap();
    let mut sent = 0;
    let mut received = 0;
    loop {
        let live = world.client.circuit(circuit).unwrap();
        if sent < bytes.len() {
            match live.body(stream, &bytes[sent..]) {
                Ok(accepted) => sent += accepted,
                Err(_) => return (received, None),
            }
            if sent == bytes.len() {
                live.end(stream).unwrap();
            }
        }
        while let Some(frame) = world.client.poll_frame() {
            world.machine.receive(&frame).unwrap();
        }
        while let Some(LinkEvent::Circuit { event, .. }) = world.machine.poll_event() {
            match event {
                Event::Body {
                    stream,
                    bytes: part,
                } => {
                    assert!(part == bytes[received..received + part.len()]);
                    received += part.len();
                    let live = world.machine.circuit(circuit).unwrap();
                    live.take(stream, part.len());
                }
                Event::End { .. } | Event::Reset { .. } => return (received, Some(event)),
                _ => {}
            }
        }
        while let Some(frame) = world.machine.poll_frame() {
            world.client.receive(&frame).unwrap();
        }
    }
}

#[test]
fn an_attachment_at_the_limit_passes_and_one_byte_more_does_not_leave() {
    let (mut world, circuit) = World::open();
    let mut bytes = Seeded(3).bytes(1 << 16).repeat(MAX_BODY >> 16);
    assert_eq!(bytes.len(), MAX_BODY);
    let (received, end) = upload(&mut world, circuit, &bytes);
    assert_eq!(received, MAX_BODY);
    assert!(matches!(end, Some(Event::End { .. })));
    bytes.push(0);
    let (received, end) = upload(&mut world, circuit, &bytes);
    assert!(received < MAX_BODY);
    assert_eq!(end, None);
}

#[test]
fn a_finished_request_makes_room_only_once_it_was_taken() {
    let (mut world, circuit) = World::open();
    let live = world.client.circuit(circuit).unwrap();
    let mut streams = Vec::new();
    while let Ok(stream) = live.request(b"GET") {
        live.end(stream).unwrap();
        streams.push(stream);
    }
    assert_eq!(streams.len(), MAX_STREAMS - 3);
    assert_eq!(live.request(b"GET"), Err(Misuse::TooMany));
    world.run();
    let live = world.machine.circuit(circuit).unwrap();
    live.respond(streams[0], b"200").unwrap();
    assert_eq!(live.respond(streams[0], b"200"), Err(Misuse::NotNow));
    live.body(streams[0], b"body").unwrap();
    live.end(streams[0]).unwrap();
    assert_eq!(live.body(streams[0], b"more"), Err(Misuse::NotNow));
    world.run();
    let live = world.client.circuit(circuit).unwrap();
    assert_eq!(live.request(b"GET"), Err(Misuse::TooMany));
    live.take(streams[0], 4);
    let next = live.request(b"GET").unwrap();
    assert_eq!(next, streams.last().unwrap() + 1);
    // Given up before any of it left: the machine never hears about it.
    live.reset(next, ResetCode::Cancelled);
    let after = live.request(b"GET").unwrap();
    world.at_machine.clear();
    world.run();
    assert_eq!(
        world.at_machine,
        [(
            circuit,
            Event::Head {
                stream: after,
                bytes: b"GET".to_vec()
            }
        )]
    );
}

#[test]
fn a_link_holds_32_circuits_and_8_unfinished_handshakes() {
    let mut world = World::new();
    for _ in 0..MAX_UNFINISHED + 1 {
        world.connect();
    }
    world.run();
    let busy = Event::Closed(CloseCode::Busy);
    let refused = |world: &World| {
        world
            .at_client
            .iter()
            .filter(|(_, event)| *event == busy)
            .count()
    };
    assert_eq!(refused(&world), 1);
    while world
        .client
        .open(Goal::Connect(world.secret.public()), "desk")
        .is_ok()
    {
        world.run();
    }
    assert_eq!(refused(&world), 1);
    let opened = world
        .at_client
        .iter()
        .filter(|(_, event)| matches!(event, Event::Open { .. }))
        .count();
    assert_eq!(opened, MAX_CIRCUITS);

    // Closing one makes room, and its number never comes back.
    world.client.close(1, CloseCode::Done);
    world.run();
    let last = world.connect();
    assert_eq!(last as usize, MAX_CIRCUITS + 2);
    world.run();
    assert!(world.client.circuit(last).unwrap().is_open());
}

#[test]
fn a_fault_in_one_circuit_leaves_the_others() {
    let (mut world, first) = World::open();
    let second = world.connect();
    world.run();
    let garbage = Frame::Data {
        circuit: first,
        payload: &[9; 300],
    }
    .encode();
    world.machine.receive(&garbage).unwrap();
    // Late frames of a closed circuit are dropped.
    world.machine.receive(&garbage).unwrap();
    world.run();
    world.machine.receive(&garbage).unwrap();
    let live = world.machine.circuit(second).unwrap();
    live.send(Lane::Main, b"fine".to_vec()).unwrap();
    world.run();
    assert_eq!(
        world.last_at_client(),
        &Event::Message {
            lane: Lane::Main,
            bytes: b"fine".to_vec()
        }
    );
}

#[test]
fn what_breaks_the_socket_itself_is_an_error() {
    let hello = Frame::Hello(support::GREETING).encode();
    let pong = Frame::Pong.encode();
    let mut machine = Link::accept(Side::Machine, support::GREETING);
    assert!(matches!(
        machine.receive(&pong),
        Err(LinkError::Protocol(_))
    ));
    machine.receive(&hello).unwrap();
    assert!(machine.receive(&hello).is_err());
    assert_eq!(
        machine.receive(&[99, 0, 0, 0, 0]),
        Err(LinkError::Frame(FrameError::UnknownType(99)))
    );
    let unknown = Frame::Credit {
        circuit: 5,
        bytes: 1,
    };
    assert!(machine.receive(&unknown.encode()).is_err());

    // No common version: the answer still leaves, so that the client can say who is too old.
    let mut machine = Link::accept(Side::Machine, support::GREETING);
    let later = Greeting {
        versions: Versions {
            oldest: 2,
            newest: 3,
        },
        ..support::GREETING
    };
    assert!(matches!(
        machine.receive(&Frame::Hello(later).encode()),
        Err(LinkError::Versions { .. })
    ));
    let answer = machine.poll_frame().unwrap();
    assert_eq!(
        Frame::decode(&answer),
        Ok(Frame::Welcome(support::GREETING))
    );
}

#[test]
fn a_flood_of_pings_or_opens_does_not_pile_up() {
    let mut machine = Link::accept(Side::Machine, support::GREETING);
    let hello = Frame::Hello(support::GREETING).encode();
    machine.receive(&hello).unwrap();
    let ping = Frame::Ping { every: None }.encode();
    for _ in 0..100_000 {
        machine.receive(&ping).unwrap();
    }
    let mut waiting = 0;
    while machine.poll_frame().is_some() {
        waiting += 1;
    }
    assert_eq!(waiting, 2);

    let refused = (1..100_000).find(|circuit| {
        let open = Frame::Open {
            circuit: *circuit,
            payload: b"nonsense",
        };
        machine.receive(&open.encode()).is_err()
    });
    assert!(refused.is_some_and(|circuit| circuit < 2_000));
}

#[test]
fn a_ping_can_announce_another_interval() {
    let (mut world, _) = World::open();
    world.client.ping(Some(240));
    let ping = world.client.poll_frame().unwrap();
    world.machine.receive(&ping).unwrap();
    assert_eq!(world.machine.poll_event(), Some(LinkEvent::PingEvery(240)));
    assert_eq!(world.machine.poll_frame(), Some(Frame::Pong.encode()));
}

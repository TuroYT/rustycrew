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

/// Credit that the machine spends until it has to stop.
fn sent_by_machine(world: &mut World) -> usize {
    let mut sent = 0;
    while let Some(frame) = world.machine.poll_frame() {
        if let Ok(Frame::Data { payload, .. }) = Frame::decode(&frame) {
            sent += payload.len() + FRAME_COST;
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
        let bytes = (payload.len() + FRAME_COST) as u32;
        arrived += payload.len() + FRAME_COST;
        world.machine.receive(&frame).unwrap();
        let forged = Frame::Credit { circuit, bytes }.encode();
        world.client.receive(&forged).unwrap();
        if !world.machine.circuit(circuit).unwrap().is_open() {
            break;
        }
    }
    let credit = CIRCUIT_CREDIT as usize;
    assert!(arrived > credit && arrived <= credit + MAX_PAYLOAD + FRAME_COST);
    world.machine_reads = true;
    world.run();
    assert_eq!(*world.last_at_machine(), Event::Failed(Fault::Credit));
}

#[test]
fn a_refusal_does_not_wait_for_a_client_that_grants_nothing() {
    // An inner frame of one byte, encrypted.
    let overhead = TAG_BYTES + FRAME_COST;
    let refusal = 5 + 1 + overhead;
    for (left, frames) in [(refusal, 2), (refusal - 1, 1), (0, 1)] {
        let (mut world, circuit) = World::open();
        world.client_reads = false;
        let live = world.machine.circuit(circuit).unwrap();
        for _ in 0..15 {
            live.send(Lane::Main, vec![7; MAX_CHUNK - 9]).unwrap();
        }
        // The answer of the handshake, then the admission: "desk" in an inner frame.
        let before = 48 + FRAME_COST + 5 + 4 + overhead;
        let room = CIRCUIT_CREDIT as usize - before - sent_by_machine(&mut world);
        let live = world.machine.circuit(circuit).unwrap();
        live.send(Lane::Main, vec![7; room - left - overhead - 9])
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
fn terminals_go_first_and_whoever_let_eight_frames_pass_goes_next() {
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
    assert_eq!(order, "tttttmmmwhmmwwwwhh");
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
    assert!(matches!(machine.poll_event(), Some(LinkEvent::Greeted(_))));
    let ping = Frame::Ping { every: None }.encode();
    for _ in 0..100_000 {
        machine.receive(&ping).unwrap();
    }
    let mut waiting = 0;
    while machine.poll_frame().is_some() {
        waiting += 1;
    }
    assert_eq!(waiting, 2);

    // A client behind a relay that also carries others: they must not lose the socket for it.
    for circuit in 1..100_000 {
        let payload = b"nonsense";
        let open = Frame::Open { circuit, payload };
        machine.receive(&open.encode()).unwrap();
    }
    let waiting = std::iter::from_fn(|| machine.poll_frame()).count();
    assert!(waiting <= 1_024, "{waiting}");
    assert_eq!(machine.poll_event(), None);
    let request = open_request();
    let open = Frame::Open {
        circuit: 100_000,
        payload: &request.encode(),
    };
    machine.receive(&open.encode()).unwrap();
    assert!(matches!(
        machine.poll_event(),
        Some(LinkEvent::Asked { .. })
    ));
}

fn open_request() -> OpenRequest {
    OpenRequest {
        versions: Versions::CURRENT,
        purpose: Purpose::Connect,
        target: String::new(),
        more: vec![],
    }
}

#[test]
fn a_client_that_misuses_its_circuit_does_not_cost_the_socket_to_others() {
    let (mut world, first) = World::open();
    let payload = &open_request().encode();
    let open = |circuit| Frame::Open { circuit, payload }.encode();
    let used = [
        Frame::Data {
            circuit: 9,
            payload: b"x",
        }
        .encode(),
        Frame::Credit {
            circuit: 9,
            bytes: 1,
        }
        .encode(),
        open(9),
    ];
    let circuit = 9;
    let code = CloseCode::Protocol;
    let close = Frame::Close { circuit, code }.encode();
    // Before the machine's driver has answered. It has read the question, or not.
    for (index, frame) in used.iter().enumerate() {
        for read in [false, true] {
            let mut machine = Link::accept(Side::Machine, support::GREETING);
            let hello = Frame::Hello(support::GREETING).encode();
            machine.receive(&hello).unwrap();
            machine.poll_event().unwrap();
            machine.poll_frame().unwrap();
            machine.receive(&open(9)).unwrap();
            if read {
                assert!(matches!(
                    machine.poll_event(),
                    Some(LinkEvent::Asked { .. })
                ));
            }
            machine.receive(frame).unwrap();
            assert_eq!(machine.poll_event(), None, "frame {index}");
            assert_eq!(
                machine.answer(9, &world.secret, vec![]),
                Err(Misuse::NoCircuit)
            );
            assert_eq!(machine.poll_frame(), Some(close.clone()));
            // Late frames of it, and a number that comes back.
            for late in &used {
                machine.receive(late).unwrap();
            }
            assert_eq!(machine.poll_frame(), None);
            assert_eq!(machine.poll_event(), None);
        }
    }

    // Closed by the driver before it read the question.
    let mut machine = Link::accept(Side::Machine, support::GREETING);
    let hello = Frame::Hello(support::GREETING).encode();
    machine.receive(&hello).unwrap();
    machine.poll_event().unwrap();
    machine.receive(&open(9)).unwrap();
    machine.close(9, CloseCode::Busy);
    assert_eq!(machine.poll_event(), None);

    // A second `OPEN` on a circuit that is open ends that one, and the other goes on.
    let second = world.connect();
    world.run();
    world.machine.receive(&open(second)).unwrap();
    world.run();
    assert!(matches!(
        world.last_at_machine(),
        Event::Failed(Fault::Protocol(_))
    ));
    assert!(world.machine.circuit(second).is_err());
    let live = world.client.circuit(first).unwrap();
    live.send(Lane::Main, b"fine".to_vec()).unwrap();
    world.run();
    assert_eq!(messages(&world.at_machine), [b"fine"]);
}

#[test]
fn no_lane_is_silenced_by_a_terminal_that_never_stops() {
    let (mut world, circuit) = World::open();
    let live = world.client.circuit(circuit).unwrap();
    let stream = live.request(b"GET /attachment").unwrap();
    live.end(stream).unwrap();
    world.run();
    world.at_client.clear();
    let live = world.machine.circuit(circuit).unwrap();
    live.respond(stream, b"200").unwrap();
    // Three frames for each of the others, behind more output than the link carries.
    let full = MAX_CHUNK - 9;
    for _ in 0..3 {
        live.send(Lane::Main, vec![1; full]).unwrap();
        live.send(Lane::Watch, vec![1; full]).unwrap();
    }
    live.body(stream, &[1; 3 * (MAX_CHUNK - 5) - 7]).unwrap();
    let mut order = String::new();
    while order.len() < 45 {
        let live = world.machine.circuit(circuit).unwrap();
        while live.waiting(Lane::Terminals) < 4 * full {
            live.send(Lane::Terminals, vec![b'y'; full]).unwrap();
        }
        let frame = world.machine.poll_frame().unwrap();
        world.client.receive(&frame).unwrap();
        while let Some(event) = world.client.poll_event() {
            match event {
                LinkEvent::Circuit {
                    event: Event::Message { lane, .. },
                    ..
                } => order.push(match lane {
                    Lane::Terminals => 't',
                    Lane::Main => 'm',
                    Lane::Watch => 'w',
                }),
                LinkEvent::Circuit {
                    event: Event::Body { .. },
                    ..
                } => order.push('h'),
                _ => {}
            }
        }
        while let Some(frame) = world.client.poll_frame() {
            world.machine.receive(&frame).unwrap();
        }
    }
    let expected = "ttttttttmwhttttttmwhttttttmwhtttttttttttttttt";
    assert_eq!(order, expected);
}

#[test]
fn a_small_request_never_overtakes_an_older_one_that_waits() {
    let (mut world, circuit) = World::open();
    let live = world.client.circuit(circuit).unwrap();
    // The first upload fills the window but for a little, which the second head does not fit in.
    let first = live.request(b"POST").unwrap();
    let mut left = REQUEST_WINDOW as usize - 8 - 1_000;
    while left > 0 {
        let live = world.client.circuit(circuit).unwrap();
        left -= live.body(first, &vec![1; left]).unwrap();
        while let Some(frame) = world.client.poll_frame() {
            world.machine.receive(&frame).unwrap();
        }
    }
    let live = world.client.circuit(circuit).unwrap();
    let second = live.request(b"POST").unwrap();
    live.body(second, &[2; 10_000]).unwrap();
    live.end(second).unwrap();
    // One given up before it left: its number is never seen.
    let never = live.request(b"GET").unwrap();
    live.reset(never, ResetCode::Cancelled);
    let third = live.request(b"GET /icon").unwrap();
    live.end(third).unwrap();
    // One that the machine knows may still use what is left.
    live.body(first, b"a little more").unwrap();
    live.end(first).unwrap();
    world.run();
    let ended = |world: &World| {
        world
            .at_machine
            .iter()
            .filter_map(|(_, event)| match event {
                Event::End { stream } => Some(*stream),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(ended(&world), [first]);
    let live = world.machine.circuit(circuit).unwrap();
    live.take(first, REQUEST_WINDOW as usize);
    world.run();
    assert_eq!(ended(&world), [first, second, third]);
}

/// Uploads and small requests together, on both sides at uneven speeds: every request that was
/// started is answered, whatever the order in which the window frees up.
#[test]
fn no_request_is_lost_in_mixed_traffic() {
    for seed in 0..12 {
        let mut random = Seeded(seed);
        let (mut world, circuit) = World::open();
        let mut uploads: Vec<(u32, usize)> = vec![];
        let mut started = vec![];
        let mut to_take: Vec<(u32, usize)> = vec![];
        let mut answered = vec![];
        let mut rounds = 0;
        while started.len() < 45 || answered.len() < started.len() {
            rounds += 1;
            assert!(rounds < 5_000, "seed {seed}: {started:?}, {answered:?}");
            let live = world.client.circuit(circuit).unwrap();
            if started.len() < 45 && random.below(3) == 0 {
                let stream = live.request(b"any").unwrap();
                started.push(stream);
                match random.below(3) {
                    0 => uploads.push((stream, 1 + random.below(300_000))),
                    1 => live.end(stream).unwrap(),
                    _ => {
                        live.end(stream).unwrap();
                        if random.below(4) == 0 {
                            live.reset(stream, ResetCode::Cancelled);
                            started.pop();
                        }
                    }
                }
            }
            uploads.retain_mut(|(stream, left)| {
                *left -= live.body(*stream, &vec![0; *left]).unwrap();
                if *left == 0 {
                    live.end(*stream).unwrap();
                }
                *left > 0
            });
            for _ in 0..random.below(6) {
                if let Some(frame) = world.client.poll_frame() {
                    world.machine.receive(&frame).unwrap();
                }
            }
            while let Some(LinkEvent::Circuit { event, .. }) = world.machine.poll_event() {
                let live = world.machine.circuit(circuit).unwrap();
                match event {
                    Event::Body { stream, bytes } => to_take.push((stream, bytes.len())),
                    Event::End { stream } => {
                        live.respond(stream, b"200").unwrap();
                        live.end(stream).unwrap();
                    }
                    Event::Failed(_) | Event::Closed(_) => panic!("seed {seed}: {event:?}"),
                    _ => {}
                }
            }
            if !to_take.is_empty() && random.below(2) == 0 {
                let (stream, bytes) = to_take.swap_remove(random.below(to_take.len()));
                world.machine.circuit(circuit).unwrap().take(stream, bytes);
            }
            while let Some(frame) = world.machine.poll_frame() {
                world.client.receive(&frame).unwrap();
            }
            while let Some(LinkEvent::Circuit { event, .. }) = world.client.poll_event() {
                match event {
                    Event::End { stream } => answered.push(stream),
                    Event::Reset { .. } | Event::Failed(_) | Event::Closed(_) => {
                        panic!("seed {seed}: {event:?}")
                    }
                    _ => {}
                }
            }
        }
        answered.sort_unstable();
        assert_eq!(answered, started);
    }
}

#[test]
fn an_upload_can_be_answered_before_its_end() {
    let (mut world, circuit) = World::open();
    let live = world.client.circuit(circuit).unwrap();
    let stream = live.request(b"POST").unwrap();
    live.body(stream, &[0; BODY_BUFFER - 8]).unwrap();
    // Only what is already on its way: the machine reads the head, then one part of the body.
    while let Some(frame) = world.client.poll_frame() {
        world.machine.receive(&frame).unwrap();
    }
    let first: Vec<_> = (0..2).filter_map(|_| world.machine.poll_event()).collect();
    assert_eq!(first.len(), 2);
    let live = world.machine.circuit(circuit).unwrap();
    live.respond(stream, b"403").unwrap();
    live.body(stream, b"not here").unwrap();
    live.end(stream).unwrap();
    // The parts that wait are not wanted any more, and need no `take`.
    assert_eq!(world.machine.poll_event(), None);
    let live = world.client.circuit(circuit).unwrap();
    live.body(stream, &[0; BODY_BUFFER]).unwrap();
    world.run();
    let answer: Vec<_> = world.at_client.iter().map(|(_, event)| event).collect();
    let bytes = b"403".to_vec();
    assert_eq!(*answer[0], Event::Head { stream, bytes });
    let bytes = b"not here".to_vec();
    assert_eq!(*answer[1], Event::Body { stream, bytes });
    assert_eq!(*answer[2], Event::End { stream });
    let code = ResetCode::Answered;
    assert_eq!(*answer[3], Event::Reset { stream, code });
    assert_eq!(answer.len(), 4);
    assert_eq!(world.at_machine, []);
    // The client may still be busy with the answer. What it says about the upload is refused.
    let live = world.client.circuit(circuit).unwrap();
    assert_eq!(live.body_room(stream), 0);
    assert_eq!(live.body(stream, b"more"), Err(Misuse::NotNow));
    live.take(stream, 8);
    assert_eq!(live.body(stream, b"more"), Err(Misuse::NoStream));

    // Nothing leaked: the whole window and all the places are there again, many times over.
    for _ in 0..200 {
        let live = world.client.circuit(circuit).unwrap();
        let stream = live.request(b"POST").unwrap();
        live.body(stream, &[0; BODY_BUFFER - 8]).unwrap();
        world.at_machine.clear();
        while let Some(frame) = world.client.poll_frame() {
            world.machine.receive(&frame).unwrap();
        }
        world.machine_events();
        let live = world.machine.circuit(circuit).unwrap();
        live.respond(stream, b"403").unwrap();
        live.end(stream).unwrap();
        world.run();
        let code = ResetCode::Answered;
        assert_eq!(*world.last_at_client(), Event::Reset { stream, code });
    }
}

#[test]
fn a_client_speaks_on_one_lane_with_smaller_messages() {
    let (mut world, circuit) = World::open();
    let live = world.client.circuit(circuit).unwrap();
    for lane in [Lane::Terminals, Lane::Watch] {
        assert_eq!(live.send(lane, vec![1]), Err(Misuse::WrongSide));
    }
    let largest = Seeded(5).bytes(MAX_CLIENT_MESSAGE);
    let over = vec![0; MAX_CLIENT_MESSAGE + 1];
    assert_eq!(live.send(Lane::Main, over), Err(Misuse::Size));
    live.send(Lane::Main, largest.clone()).unwrap();
    world.run();
    assert!(messages(&world.at_machine) == [largest]);
}

#[test]
fn a_socket_without_an_open_circuit_counts_as_unfinished() {
    let mut machine = Link::accept(Side::Machine, support::GREETING);
    assert_eq!(machine.unfinished(), 1);
    let hello = Frame::Hello(support::GREETING).encode();
    machine.receive(&hello).unwrap();
    assert_eq!(machine.unfinished(), 1);
    assert!(!machine.has_open_circuit());
    // A machine that dialled Connect has none for as long as nobody comes.
    assert_eq!(Link::dial(Side::Machine, support::GREETING).unfinished(), 0);

    let (mut world, circuit) = World::open();
    assert!(world.machine.has_open_circuit());
    assert_eq!(world.machine.unfinished(), 0);
    world.connect();
    world
        .client
        .poll_frame()
        .map(|frame| world.machine.receive(&frame));
    assert_eq!(world.machine.unfinished(), 1);
    world.run();
    world.client.close(circuit, CloseCode::Done);
    world.client.close(circuit + 1, CloseCode::Done);
    world.run();
    assert_eq!(world.machine.unfinished(), 1);
}

#[test]
fn a_ping_can_announce_another_interval() {
    let (mut world, _) = World::open();
    world.client.ping(Some(240));
    let ping = world.client.poll_frame().unwrap();
    world.machine.receive(&ping).unwrap();
    assert_eq!(world.machine.poll_event(), Some(LinkEvent::PingEvery(240)));
    assert_eq!(world.machine.poll_frame(), Some(Frame::Pong.encode()));

    // A driver that is not reading finds the last one only.
    for every in 0..10_000 {
        let every = Some(every % 600);
        let ping = Frame::Ping { every }.encode();
        world.machine.receive(&ping).unwrap();
    }
    assert_eq!(world.machine.poll_event(), Some(LinkEvent::PingEvery(399)));
    assert_eq!(world.machine.poll_event(), None);
}

#[test]
fn a_ping_before_the_greeting_waits_for_it() {
    let mut client = Link::dial(Side::Client, support::GREETING);
    let mut machine = Link::accept(Side::Machine, support::GREETING);
    machine.ping(Some(60));
    machine.ping(None);
    assert_eq!(machine.poll_frame(), None);
    client.ping(None);
    let hello = client.poll_frame().unwrap();
    assert_eq!(client.poll_frame(), None);
    machine.receive(&hello).unwrap();
    let welcome = machine.poll_frame().unwrap();
    let ping = machine.poll_frame().unwrap();
    assert_eq!(machine.poll_frame(), None);
    client.receive(&welcome).unwrap();
    client.receive(&ping).unwrap();
    assert!(matches!(client.poll_event(), Some(LinkEvent::Greeted(_))));
    assert_eq!(client.poll_event(), Some(LinkEvent::PingEvery(60)));
    assert_eq!(client.poll_frame(), Some(Frame::Pong.encode()));
    let every = None;
    assert_eq!(client.poll_frame(), Some(Frame::Ping { every }.encode()));
}

#[test]
fn a_request_given_up_gives_nothing_more_to_read() {
    let (mut world, circuit) = World::open();
    let live = world.client.circuit(circuit).unwrap();
    let stream = live.request(b"POST").unwrap();
    live.body(stream, b"bytes").unwrap();
    live.end(stream).unwrap();
    live.send(Lane::Main, b"other".to_vec()).unwrap();
    while let Some(frame) = world.client.poll_frame() {
        world.machine.receive(&frame).unwrap();
    }
    let live = world.machine.circuit(circuit).unwrap();
    live.reset(stream, ResetCode::Cancelled);
    world.run();
    assert_eq!(world.at_machine.len(), 1);
    assert_eq!(messages(&world.at_machine), [b"other"]);
    let code = ResetCode::Cancelled;
    assert_eq!(world.at_client, [(circuit, Event::Reset { stream, code })]);
}

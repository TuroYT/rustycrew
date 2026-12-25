//! The outer codec: limits, unknown types, cuts and random bytes.

mod support;

use rustycrew_peer::*;
use support::{GREETING, Seeded};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test as test;

fn every_kind() -> Vec<Frame<'static>> {
    vec![
        Frame::Hello(GREETING),
        Frame::Welcome(GREETING),
        Frame::Open {
            circuit: 1,
            payload: b"",
        },
        Frame::Data {
            circuit: u32::MAX,
            payload: b"x",
        },
        Frame::Credit {
            circuit: 2,
            bytes: 1,
        },
        Frame::Close {
            circuit: 3,
            code: CloseCode::Offline,
        },
        Frame::Ping { every: None },
        Frame::Ping { every: Some(240) },
        Frame::Pong,
    ]
}

#[test]
fn every_kind_comes_back_and_none_survives_a_cut() {
    for frame in every_kind() {
        let bytes = frame.encode();
        assert_eq!(Frame::decode(&bytes), Ok(frame));
        for cut in 0..HEADER {
            assert_eq!(
                Frame::decode(&bytes[..cut]),
                Err(FrameError::Short),
                "{frame:?}"
            );
        }
        // Payloads of `Open` and `Data` are opaque here, and an empty ping is a ping.
        if !matches!(frame, Frame::Open { .. } | Frame::Ping { .. }) {
            for cut in HEADER..bytes.len() {
                assert_eq!(
                    Frame::decode(&bytes[..cut]),
                    Err(FrameError::Malformed),
                    "{frame:?}"
                );
            }
        }
    }
}

#[test]
fn a_frame_at_the_limit_passes_and_one_byte_more_does_not() {
    let payload = vec![7; MAX_PAYLOAD + 1];
    let at = |length: usize| {
        Frame::Data {
            circuit: 1,
            payload: &payload[..length],
        }
        .encode()
    };
    assert!(Frame::decode(&at(MAX_PAYLOAD)).is_ok());
    assert_eq!(
        Frame::decode(&at(MAX_PAYLOAD + 1)),
        Err(FrameError::TooLarge)
    );
}

#[test]
fn what_makes_no_sense_is_refused() {
    let refused = |bytes: &[u8]| Frame::decode(bytes).unwrap_err();
    for kind in [0, 9, 200, 255] {
        assert_eq!(refused(&[kind, 0, 0, 0, 0]), FrameError::UnknownType(kind));
    }
    // An `OPEN` has a limit of its own, since a relay cannot count it.
    let open = |length: usize| {
        Frame::Open {
            circuit: 1,
            payload: &vec![0; length],
        }
        .encode()
    };
    assert!(Frame::decode(&open(MAX_OPEN)).is_ok());
    assert_eq!(refused(&open(MAX_OPEN + 1)), FrameError::TooLarge);
    // A circuit where there is none, and none where there must be one.
    assert_eq!(refused(&[8, 0, 0, 0, 1]), FrameError::Circuit);
    assert_eq!(refused(&[4, 0, 0, 0, 0, 1]), FrameError::Circuit);
    // Empty data, no credit, two close codes, a pong that says something, a ping of three bytes.
    for bytes in [
        &[4, 0, 0, 0, 1][..],
        &[5, 0, 0, 0, 1, 0, 0, 0, 0],
        &[6, 0, 0, 0, 1, 1, 1],
        &[8, 0, 0, 0, 0, 1],
        &[7, 0, 0, 0, 0, 1, 2, 3],
    ] {
        assert_eq!(refused(bytes), FrameError::Malformed, "{bytes:?}");
    }
    // Versions upside down.
    let mut hello = Frame::Hello(GREETING).encode();
    hello[HEADER + 3] = 9;
    assert_eq!(refused(&hello), FrameError::Malformed);
}

#[test]
fn a_later_version_may_say_more_in_a_greeting_or_an_open() {
    let mut hello = Frame::Hello(GREETING).encode();
    hello.extend_from_slice(b"more");
    assert_eq!(Frame::decode(&hello), Ok(Frame::Hello(GREETING)));

    let request = OpenRequest {
        versions: Versions::CURRENT,
        purpose: Purpose::Pair,
        target: "é".repeat(MAX_TARGET / 2),
        more: vec![],
    };
    let mut bytes = request.encode();
    for cut in 0..bytes.len() {
        assert_eq!(OpenRequest::decode(&bytes[..cut]), None);
    }
    bytes.extend_from_slice(b"more");
    let later = OpenRequest {
        more: b"more".to_vec(),
        ..request.clone()
    };
    assert_eq!(later.encode(), bytes);
    assert_eq!(OpenRequest::decode(&bytes), Some(later));

    let long = OpenRequest {
        target: "a".repeat(MAX_TARGET + 1),
        ..request
    };
    assert_eq!(OpenRequest::decode(&long.encode()), None);
}

#[test]
fn versions_agree_on_the_newest_common_one() {
    let versions = |oldest, newest| Versions { oldest, newest };
    assert_eq!(versions(1, 3).agree(versions(2, 5)), Some(3));
    assert_eq!(versions(2, 5).agree(versions(1, 3)), Some(3));
    assert_eq!(versions(1, 1).agree(versions(1, 1)), Some(1));
    assert_eq!(versions(1, 2).agree(versions(3, 4)), None);
}

#[test]
fn a_relay_can_renumber_a_frame_in_place() {
    let mut bytes = Frame::Data {
        circuit: 1,
        payload: b"opaque",
    }
    .encode();
    Frame::renumber(&mut bytes, 77);
    assert_eq!(
        Frame::decode(&bytes),
        Ok(Frame::Data {
            circuit: 77,
            payload: b"opaque"
        })
    );
    Frame::renumber(&mut [1, 2], 3);
}

#[test]
fn an_interval_that_would_break_a_timer_is_brought_into_the_range() {
    for (said, read) in [
        (0, 5),
        (4, 5),
        (5, 5),
        (240, 240),
        (900, 900),
        (65_535, 900),
    ] {
        let ping = Frame::Ping { every: Some(said) }.encode();
        let every = Some(read);
        assert_eq!(Frame::decode(&ping), Ok(Frame::Ping { every }));
        let greeting = |ping_every| Greeting {
            ping_every,
            ..GREETING
        };
        let hello = Frame::Hello(greeting(said)).encode();
        assert_eq!(Frame::decode(&hello), Ok(Frame::Hello(greeting(read))));
    }
}

#[test]
fn a_meter_agrees_with_both_ends() {
    let full = vec![0; MAX_PAYLOAD];
    let data = Frame::Data {
        circuit: 1,
        payload: &full,
    };
    let mut meter = Meter::default();
    let cost = MAX_PAYLOAD + FRAME_COST;
    let fits = CIRCUIT_CREDIT as usize / cost;
    for _ in 0..fits {
        meter.count(Side::Machine, &data).unwrap();
    }
    assert_eq!(meter.count(Side::Machine, &data), Err(Breach));
    // The other direction has its own credit.
    meter.count(Side::Client, &data).unwrap();
    let grant = |bytes| Frame::Credit { circuit: 1, bytes };
    let sent = (fits * cost) as u32;
    meter.count(Side::Client, &grant(sent)).unwrap();
    assert_eq!(meter.count(Side::Client, &grant(1)), Err(Breach));
    assert_eq!(meter.count(Side::Client, &grant(u32::MAX)), Err(Breach));
    meter.count(Side::Machine, &data).unwrap();
}

#[test]
fn a_meter_bounds_everything_that_a_relay_keeps() {
    // Every side repeats each frame as long as the meter lets it.
    for side in [Side::Client, Side::Machine] {
        let mut meter = Meter::default();
        let mut passed = |frame: &Frame<'_>, limit: usize| {
            (0..=limit)
                .take_while(|_| meter.count(side, frame).is_ok())
                .count()
        };
        let open = Frame::Open {
            circuit: 1,
            payload: &[0; MAX_OPEN],
        };
        assert_eq!(passed(&open, 10), 1);
        let tiny = Frame::Data {
            circuit: 1,
            payload: &[0],
        };
        // Each needs a buffer of its own, which its cost pays for.
        assert_eq!(
            passed(&tiny, 1_000_000),
            CIRCUIT_CREDIT as usize / (1 + FRAME_COST)
        );
        let close = Frame::Close {
            circuit: 1,
            code: CloseCode::Done,
        };
        assert_eq!(passed(&close, 10), 1);
        let grant = Frame::Credit {
            circuit: 1,
            bytes: 1,
        };
        assert_eq!(meter.count(side, &grant), Err(Breach));
        // The other direction is still whole.
        let other = match side {
            Side::Client => Side::Machine,
            Side::Machine => Side::Client,
        };
        for frame in [open, tiny, close] {
            meter.count(other, &frame).unwrap();
        }
    }
}

/// Not a real fuzzer: the same 200,000 inputs each time, half random and half damaged frames.
#[test]
fn random_bytes_never_panic_and_what_decodes_encodes_back() {
    let mut random = Seeded(1);
    let kinds: Vec<_> = every_kind().iter().map(Frame::encode).collect();
    let mut accepted = 0;
    for round in 0..200_000 {
        let mut bytes = if round % 2 == 0 {
            let length = random.below(40);
            random.bytes(length)
        } else {
            kinds[random.below(kinds.len())].clone()
        };
        if round % 2 == 1 || random.below(2) == 0 {
            if let Some(kind) = bytes.first_mut().filter(|_| random.below(4) == 0) {
                *kind = random.below(10) as u8;
            }
            if !bytes.is_empty() {
                let at = random.below(bytes.len());
                bytes[at] = random.next() as u8;
            }
        }
        if let Ok(frame) = Frame::decode(&bytes) {
            accepted += 1;
            let back = frame.encode();
            assert_eq!(Frame::decode(&back), Ok(frame));
            // An interval may have been changed, and only that.
            let length = match frame {
                Frame::Hello(_) | Frame::Welcome(_) => back.len() - 2,
                Frame::Ping { .. } => HEADER,
                _ => back.len(),
            };
            assert_eq!(back[..length], bytes[..length]);
            if let Frame::Open { payload, .. } = frame {
                let _ = OpenRequest::decode(payload);
            }
        }
        let _ = OpenRequest::decode(&bytes);
        let _ = DeviceKey::from_bytes(&bytes);
        let _ = Signature::from_der(&bytes);
        let _ = Signature::from_raw(&bytes);
    }
    assert!(accepted > 40_000, "the inputs were too wild: {accepted}");
}

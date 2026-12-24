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
    };
    let mut bytes = request.encode();
    for cut in 0..bytes.len() {
        assert_eq!(OpenRequest::decode(&bytes[..cut]), None);
    }
    bytes.extend_from_slice(b"more");
    assert_eq!(OpenRequest::decode(&bytes), Some(request.clone()));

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
fn a_meter_agrees_with_both_ends() {
    let full = vec![0; MAX_PAYLOAD];
    let data = Frame::Data {
        circuit: 1,
        payload: &full,
    };
    let mut meter = Meter::default();
    let fits = CIRCUIT_CREDIT as usize / MAX_PAYLOAD;
    for _ in 0..fits {
        meter.count(Side::Machine, &data).unwrap();
    }
    assert_eq!(meter.count(Side::Machine, &data), Err(Breach));
    // The other direction has its own credit.
    meter.count(Side::Client, &data).unwrap();
    let grant = |bytes| Frame::Credit { circuit: 1, bytes };
    let sent = (fits * MAX_PAYLOAD) as u32;
    meter.count(Side::Client, &grant(sent)).unwrap();
    assert_eq!(meter.count(Side::Client, &grant(1)), Err(Breach));
    assert_eq!(meter.count(Side::Client, &grant(u32::MAX)), Err(Breach));
    meter.count(Side::Machine, &data).unwrap();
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
            // A greeting may be followed by bytes of a later version.
            assert_eq!(back, bytes[..back.len()]);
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

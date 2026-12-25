//! Looks for secret keys in every block of memory at the moment it is freed. A key found there
//! would stay readable for as long as nothing else writes over it.
//!
//! An allocator cannot be written without `unsafe`. It is in this test and never in the crate.
#![cfg(not(target_arch = "wasm32"))]
#![allow(unsafe_code)]

mod support;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use rustycrew_peer::*;
use support::{CODE, World};

struct Searching;

/// What to look for. Kept as sums so that this table is not itself a copy of a key.
static KEYS: [[AtomicUsize; 4]; 2] = [const { [const { AtomicUsize::new(0) }; 4] }; 2];
static ON: AtomicBool = AtomicBool::new(false);
static FOUND: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
const MASK: usize = 0x5555_5555_5555_5555;

fn look_for(which: usize, key: &[u8; 32]) {
    for (place, word) in KEYS[which].iter().zip(words(key)) {
        place.store(word ^ MASK, Ordering::SeqCst);
    }
}

fn words(bytes: &[u8]) -> impl Iterator<Item = usize> {
    let (words, _) = bytes.as_chunks::<8>();
    words
        .iter()
        .map(|word| usize::try_from(u64::from_le_bytes(*word)).expect("64-bit words"))
}

// SAFETY: every call goes to the system's allocator unchanged. The block is only read, before it
// is freed.
unsafe impl GlobalAlloc for Searching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // Zeroed, so that reading a part that was never written is defined.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if ON.load(Ordering::SeqCst) && layout.size() >= 32 {
            let bytes = unsafe { std::slice::from_raw_parts(block, layout.size()) };
            for (key, found) in KEYS.iter().zip(&FOUND) {
                let key = key
                    .each_ref()
                    .map(|word| (word.load(Ordering::SeqCst) ^ MASK) as u64);
                let first = key[0].to_le_bytes();
                let holds = bytes.windows(32).any(|part| {
                    part[..8] == first
                        && (1..4).all(|at| part[8 * at..8 * at + 8] == key[at].to_le_bytes())
                });
                found.fetch_add(holds.into(), Ordering::SeqCst);
            }
        }
        unsafe { System.dealloc(block, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Searching = Searching;

/// The search is one for the whole process.
fn alone() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// How many freed blocks held the pairing key and the machine's private key.
fn found_during(run: impl FnOnce()) -> [usize; 2] {
    for found in &FOUND {
        found.store(0, Ordering::SeqCst);
    }
    look_for(0, PairingKey::from_code(CODE).unwrap().expose());
    look_for(1, &[5; 32]);
    ON.store(true, Ordering::SeqCst);
    run();
    ON.store(false, Ordering::SeqCst);
    FOUND.each_ref().map(|found| found.load(Ordering::SeqCst))
}

#[test]
fn the_search_finds_a_key_that_is_not_wiped() {
    let _alone = alone();
    let key = *PairingKey::from_code(CODE).unwrap().expose();
    let found = found_during(|| {
        let careless = [&[1; 7][..], &key, &[5; 32]].concat();
        drop(std::hint::black_box(careless));
    });
    assert_eq!(found, [1, 1]);
}

#[test]
fn no_freed_memory_holds_a_pairing_key_or_the_key_of_the_machine() {
    let _alone = alone();
    let found = found_during(|| {
        let mut world = World::new();
        world.offer("first", "0000-0000-0000");
        world.offer("second", CODE);
        world.pair(CODE);
        world.run();
        assert!(matches!(world.last_at_client(), Event::Open { .. }));
        world.connect();
        world.run();
        assert!(matches!(world.last_at_client(), Event::Open { .. }));
    });
    assert_eq!(found, [0, 0], "a pairing that works");

    let found = found_during(|| {
        let mut world = World::new();
        world.offer("another", "0000-0000-0000");
        world.pair(CODE);
        world.run();
        assert!(matches!(world.last_at_client(), Event::Closed(_)));
    });
    assert_eq!(found, [0, 0], "a code that the machine does not know");

    // Dropped at every point: not one frame, the greeting only, then without the answer.
    for swallowed in 0..6 {
        let found = found_during(|| {
            let mut world = World::new();
            world.offer("only", CODE);
            let mut frames = 0;
            world.relay = Box::new(move |_, frame| {
                frames += 1;
                if frames > swallowed {
                    vec![]
                } else {
                    vec![frame]
                }
            });
            let circuit = world.pair(CODE);
            if swallowed > 0 {
                world.run();
            }
            world.client.close(circuit, CloseCode::Timeout);
        });
        assert_eq!(found, [0, 0], "nothing more after {swallowed} frames");
    }
}

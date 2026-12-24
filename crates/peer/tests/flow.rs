//! Terminal echo during heavy transfers, on simulated links with real frames and encryption.
//!
//! The machine reaches a relay at 50 Mbit/s and 10 ms; the relay reaches each phone at 5 Mbit/s.
//! The relay sends all it has at once, so whatever credit allows waits in front of the slow
//! link: the worst case for an echo. Run with `--nocapture` to see the figures.

mod support;

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
};

use rustycrew_peer::*;
use support::{Device, GREETING, Seeded};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test as test;

/// Microseconds.
type Time = u64;
const MS: Time = 1_000;
const SECOND: Time = 1_000 * MS;

#[derive(Clone, Copy)]
struct Pipe {
    bits_per_second: u64,
    delay: Time,
    /// When the last byte given to it will have left.
    busy: Time,
}

impl Pipe {
    fn new(megabits: u64, delay: Time) -> Self {
        Self {
            bits_per_second: megabits * 1_000_000,
            delay,
            busy: 0,
        }
    }

    /// Time of arrival, with the headers of WebSocket, TLS, TCP and IP.
    fn send(&mut self, now: Time, bytes: usize) -> Time {
        let bytes = bytes + 8 + 40 * bytes.div_ceil(1_400);
        let duration = bytes as u64 * 8 * SECOND / self.bits_per_second;
        self.busy = self.busy.max(now) + duration;
        self.busy + self.delay
    }
}

/// How far ahead a sender fills its own socket.
const SOCKET_AHEAD: Time = 5 * MS;

enum What {
    AtMachine(Vec<u8>),
    AtClient(usize, Vec<u8>),
    /// A key is typed on this client.
    Key(usize),
    /// A socket has room again.
    MachineRoom,
}

struct Phone {
    link: Link,
    up: Pipe,
    down: Pipe,
    /// Its screen is off: nothing leaves the relay for it.
    asleep: bool,
    held_at_relay: usize,
    meter: Meter,
    typed: Vec<Time>,
    echoes: Vec<Time>,
    downloaded: usize,
    message: Option<Time>,
    done: Option<Time>,
}

struct Net {
    now: Time,
    order: u64,
    queue: BinaryHeap<Reverse<(Time, u64)>>,
    what: BTreeMap<u64, What>,
    machine: Link,
    secret: MachineSecret,
    up: Pipe,
    down: Pipe,
    phones: Vec<Phone>,
    /// Bytes of each download still to give, by circuit and stream.
    serving: BTreeMap<(u32, u32), usize>,
    /// Size of one message that the machine sends when a phone opens its circuit.
    greeting_message: usize,
    download: usize,
}

impl Net {
    fn new(phones: usize, delay: Time) -> Self {
        let secret = MachineSecret::from_bytes([5; 32]);
        let phones = (0..phones)
            .map(|_| {
                let mut link = Link::dial(Side::Client, GREETING);
                link.open(Goal::Connect(secret.public()), "desk").unwrap();
                Phone {
                    link,
                    up: Pipe::new(5, delay),
                    down: Pipe::new(5, delay),
                    asleep: false,
                    held_at_relay: 0,
                    meter: Meter::default(),
                    typed: vec![],
                    echoes: vec![],
                    downloaded: 0,
                    message: None,
                    done: None,
                }
            })
            .collect();
        Self {
            now: 0,
            order: 0,
            queue: BinaryHeap::new(),
            what: BTreeMap::new(),
            machine: Link::dial(Side::Machine, GREETING),
            secret,
            up: Pipe::new(50, 10 * MS),
            down: Pipe::new(50, 10 * MS),
            phones,
            serving: BTreeMap::new(),
            greeting_message: 0,
            download: 0,
        }
    }

    fn at(&mut self, time: Time, what: What) {
        self.order += 1;
        self.queue.push(Reverse((time, self.order)));
        self.what.insert(self.order, what);
    }

    /// Keys at uneven moments of the first `length`.
    fn type_for(&mut self, phone: usize, length: Time) {
        let mut random = Seeded(4);
        let mut time = SECOND;
        while time < length {
            self.at(time, What::Key(phone));
            time += 90 * MS + random.below(120_000) as Time;
        }
    }

    fn run(&mut self) {
        self.drive_machine();
        for phone in 0..self.phones.len() {
            self.drive_phone(phone);
        }
        while let Some(Reverse((time, order))) = self.queue.pop() {
            self.now = time;
            match self.what.remove(&order).unwrap() {
                What::AtMachine(frame) => {
                    self.machine.receive(&frame).unwrap();
                    self.drive_machine();
                }
                What::AtClient(phone, frame) => {
                    self.phones[phone].link.receive(&frame).unwrap();
                    self.drive_phone(phone);
                }
                What::Key(phone) => {
                    let now = self.now;
                    let phone_state = &mut self.phones[phone];
                    phone_state.typed.push(now);
                    let live = phone_state.link.circuit(1).unwrap();
                    live.send(Lane::Main, vec![b'k'; 90]).unwrap();
                    self.drive_phone(phone);
                }
                What::MachineRoom => self.drive_machine(),
            }
        }
    }

    fn drive_phone(&mut self, index: usize) {
        let phone = &mut self.phones[index];
        while let Some(event) = phone.link.poll_event() {
            let LinkEvent::Circuit { circuit, event } = event else {
                continue;
            };
            let live = phone.link.circuit(circuit).unwrap();
            match event {
                Event::Sign { challenge, .. } => {
                    live.prove(&Device::new(7).proof(&challenge)).unwrap();
                }
                Event::Open { .. } if self.download > 0 => {
                    let stream = live.request(b"GET").unwrap();
                    live.end(stream).unwrap();
                }
                Event::Message {
                    lane: Lane::Terminals,
                    ..
                } => phone.echoes.push(self.now),
                Event::Message { .. } => phone.message = Some(self.now),
                Event::Body { stream, bytes } => {
                    live.take(stream, bytes.len());
                    phone.downloaded += bytes.len();
                }
                Event::End { .. } => phone.done = Some(self.now),
                Event::Failed(_) | Event::Closed(_) => panic!("{event:?}"),
                _ => {}
            }
        }
        while let Some(frame) = self.phones[index].link.poll_frame() {
            self.relay_from_phone(index, frame);
        }
    }

    fn drive_machine(&mut self) {
        while let Some(event) = self.machine.poll_event() {
            match event {
                LinkEvent::Asked { circuit, .. } => {
                    let secret = &self.secret;
                    self.machine.answer(circuit, secret, vec![]).unwrap();
                }
                LinkEvent::Circuit { circuit, event } => {
                    let live = self.machine.circuit(circuit).unwrap();
                    match event {
                        Event::Proven { .. } => {
                            live.admit(b"desk").unwrap();
                            if self.greeting_message > 0 {
                                let message = vec![1; self.greeting_message];
                                live.send(Lane::Main, message).unwrap();
                            }
                        }
                        Event::Message { .. } => {
                            live.send(Lane::Terminals, vec![b'e'; 200]).unwrap();
                        }
                        Event::Head { stream, .. } => {
                            live.respond(stream, b"200").unwrap();
                            self.serving.insert((circuit, stream), self.download);
                        }
                        Event::Failed(_) | Event::Closed(_) => panic!("{event:?}"),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        loop {
            self.serving.retain(|(circuit, stream), left| {
                let live = self.machine.circuit(*circuit).unwrap();
                let part = vec![2; live.body_room(*stream).min(*left)];
                *left -= live.body(*stream, &part).unwrap();
                if *left == 0 {
                    live.end(*stream).unwrap();
                }
                *left > 0
            });
            if self.up.busy > self.now + SOCKET_AHEAD {
                self.at(self.up.busy - SOCKET_AHEAD, What::MachineRoom);
                break;
            }
            let Some(frame) = self.machine.poll_frame() else {
                break;
            };
            let time = self.up.send(self.now, frame.len());
            self.relay_from_machine(time, frame);
        }
    }

    /// Circuit 1 of phone `n` is circuit `n + 1` of the machine.
    fn relay_from_phone(&mut self, index: usize, mut frame: Vec<u8>) {
        let phone = &mut self.phones[index];
        let arrival = phone.up.send(self.now, frame.len());
        let decoded = Frame::decode(&frame).unwrap();
        if matches!(decoded, Frame::Hello(_)) {
            let welcome = Frame::Welcome(GREETING).encode();
            let time = phone.down.send(arrival, welcome.len());
            return self.at(time, What::AtClient(index, welcome));
        }
        phone.meter.count(Side::Client, &decoded).unwrap();
        Frame::renumber(&mut frame, index as u32 + 1);
        // The relay serves its own machine link in order of arrival.
        let time = self.down.send(arrival, frame.len());
        self.at(time, What::AtMachine(frame));
    }

    fn relay_from_machine(&mut self, arrival: Time, mut frame: Vec<u8>) {
        let circuit = match Frame::decode(&frame).unwrap() {
            Frame::Hello(_) => {
                let welcome = Frame::Welcome(GREETING).encode();
                let time = self.down.send(arrival, welcome.len());
                return self.at(time, What::AtMachine(welcome));
            }
            Frame::Open { circuit, .. }
            | Frame::Data { circuit, .. }
            | Frame::Credit { circuit, .. } => circuit,
            other => panic!("{other:?}"),
        };
        let index = circuit as usize - 1;
        let phone = &mut self.phones[index];
        let decoded = Frame::decode(&frame).unwrap();
        phone.meter.count(Side::Machine, &decoded).unwrap();
        // Asleep once connected.
        if phone.asleep && phone.message.is_some() {
            phone.held_at_relay += frame.len();
            return;
        }
        Frame::renumber(&mut frame, 1);
        let time = phone.down.send(arrival, frame.len());
        self.at(time, What::AtClient(index, frame));
    }

    /// Echo times in milliseconds, sorted.
    fn echo_times(&self, phone: usize) -> Vec<f64> {
        let phone = &self.phones[phone];
        assert_eq!(phone.typed.len(), phone.echoes.len());
        let mut times: Vec<f64> = phone
            .typed
            .iter()
            .zip(&phone.echoes)
            .map(|(typed, echoed)| (echoed - typed) as f64 / MS as f64)
            .collect();
        times.sort_by(f64::total_cmp);
        times
    }
}

fn percentile(sorted: &[f64], percent: usize) -> f64 {
    sorted[(sorted.len() * percent).div_ceil(100).max(1) - 1]
}

fn show(what: &str, times: &[f64]) {
    println!(
        "{what}: {} echoes, median {:.0} ms, 95th {:.0} ms, worst {:.0} ms",
        times.len(),
        percentile(times, 50),
        percentile(times, 95),
        percentile(times, 100),
    );
}

#[test]
fn echo_stays_under_400_ms_during_a_download_of_20_mib() {
    // 80 ms there and back, then 80 ms each way: the design does not say which.
    for (what, delay) in [("80 ms round trip", 40), ("80 ms each way", 80)] {
        let mut idle = Net::new(1, delay * MS);
        idle.type_for(0, 10 * SECOND);
        idle.run();
        show(&format!("{what}, idle"), &idle.echo_times(0));

        let mut net = Net::new(1, delay * MS);
        net.download = MAX_BODY;
        net.type_for(0, 30 * SECOND);
        net.run();
        let phone = &net.phones[0];
        assert_eq!(phone.downloaded, MAX_BODY);
        let seconds = phone.done.unwrap() as f64 / SECOND as f64;
        assert!(seconds > 30.0, "the typing has to happen during it");
        let rate = MAX_BODY as f64 * 8.0 / seconds / 1e6;
        println!("{what}: 20 MiB in {seconds:.1} s, {rate:.2} Mbit/s of 5");
        let times = net.echo_times(0);
        show(&format!("{what}, download"), &times);
        assert!(percentile(&times, 95) < 400.0);
        assert!(rate > 4.0, "the window must not waste the link");
    }
}

/// The design asks nothing here. Messages have no window of their own, so an echo waits behind
/// the whole credit of the circuit.
#[test]
fn echo_during_a_message_of_8_mib() {
    let mut net = Net::new(1, 40 * MS);
    net.greeting_message = MAX_MESSAGE;
    net.type_for(0, 13 * SECOND);
    net.run();
    assert!(net.phones[0].message.unwrap() > 13 * SECOND);
    let times = net.echo_times(0);
    show("80 ms round trip, one message of 8 MiB", &times);
    assert!(percentile(&times, 95) < 600.0);
}

#[test]
fn a_client_that_stops_reading_does_not_slow_another() {
    let run = |sleeper: bool| {
        let mut net = Net::new(2, 40 * MS);
        net.download = 5 * 1024 * 1024;
        net.greeting_message = 1;
        net.phones[1].asleep = sleeper;
        net.type_for(0, 7 * SECOND);
        net.run();
        net
    };
    let together = run(false);
    let asleep = run(true);
    let seconds = |net: &Net| net.phones[0].done.unwrap() as f64 / SECOND as f64;
    println!(
        "5 MiB for one phone: {:.2} s beside a reader, {:.2} s beside a sleeper",
        seconds(&together),
        seconds(&asleep)
    );
    show("echo beside a sleeper", &asleep.echo_times(0));
    assert!(seconds(&asleep) <= seconds(&together) * 1.02);
    let held = asleep.phones[1].held_at_relay;
    println!("held by the relay for the sleeper: {held} bytes");
    assert!(held > 0 && held <= CIRCUIT_CREDIT as usize + 1024);
    assert_eq!(asleep.phones[1].done, None);
}

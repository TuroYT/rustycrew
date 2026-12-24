//! Two links with a relay between them that a test can turn hostile.
#![allow(dead_code)]

use p256::ecdsa::{self, SigningKey, signature::Signer};
use rustycrew_peer::*;

pub const GREETING: Greeting = Greeting {
    versions: Versions::CURRENT,
    instance: [1; 16],
    ping_every: 20,
};
pub const CODE: &str = "7K2M-9QXD-0HTR";

/// A device whose key is in the test instead of a browser.
pub struct Device(SigningKey);

impl Device {
    pub fn new(seed: u8) -> Self {
        Self(SigningKey::from_slice(&[seed; 32]).unwrap())
    }

    pub fn key(&self) -> DeviceKey {
        let point = self.0.verifying_key().to_sec1_point(false);
        DeviceKey::from_bytes(point.as_bytes()).unwrap()
    }

    pub fn proof(&self, challenge: &Challenge) -> Proof {
        let signature: ecdsa::Signature = self.0.sign(challenge.message());
        Proof {
            device: self.key(),
            signature: Signature::from_raw(&signature.to_bytes()).unwrap(),
            about: b"Firefox on Linux".to_vec(),
        }
    }
}

pub type Relay = Box<dyn FnMut(Side, Vec<u8>) -> Vec<Vec<u8>>>;

pub struct World {
    pub client: Link,
    pub machine: Link,
    pub secret: MachineSecret,
    pub device: Device,
    pub codes: Vec<Candidate>,
    /// What the machine says to a device that proved itself.
    pub refusal: Option<Refusal>,
    pub relay: Relay,
    /// Whether the machine's driver reads what arrives after the handshake.
    pub machine_reads: bool,
    pub client_reads: bool,
    pub at_client: Vec<(u32, Event)>,
    pub at_machine: Vec<(u32, Event)>,
}

impl World {
    pub fn new() -> Self {
        Self::with_versions(Versions::CURRENT, Versions::CURRENT)
    }

    pub fn with_versions(client: Versions, machine: Versions) -> Self {
        let versions = |versions| Greeting {
            versions,
            ..GREETING
        };
        Self {
            client: Link::dial(Side::Client, versions(client)),
            machine: Link::accept(Side::Machine, versions(machine)),
            secret: MachineSecret::from_bytes([5; 32]),
            device: Device::new(7),
            codes: vec![],
            refusal: None,
            relay: Box::new(|_, frame| vec![frame]),
            machine_reads: true,
            client_reads: true,
            at_client: vec![],
            at_machine: vec![],
        }
    }

    /// A world with one open circuit.
    pub fn open() -> (Self, u32) {
        let mut world = Self::new();
        let circuit = world.connect();
        world.run();
        assert!(world.client.circuit(circuit).unwrap().is_open());
        assert!(world.machine.circuit(circuit).unwrap().is_open());
        world.at_client.clear();
        world.at_machine.clear();
        (world, circuit)
    }

    pub fn connect(&mut self) -> u32 {
        self.client
            .open(Goal::Connect(self.secret.public()), "desk")
            .unwrap()
    }

    pub fn pair(&mut self, code: &str) -> u32 {
        self.client
            .open(Goal::Pair(PairingKey::from_code(code).unwrap()), "desk")
            .unwrap()
    }

    pub fn offer(&mut self, id: &str, code: &str) {
        self.codes.push(Candidate {
            id: id.into(),
            key: PairingKey::from_code(code).unwrap(),
        });
    }

    /// Carries frames both ways until nothing moves.
    pub fn run(&mut self) {
        while self.step() {}
    }

    pub fn step(&mut self) -> bool {
        let mut moved = false;
        while let Some(frame) = self.client.poll_frame() {
            for frame in (self.relay)(Side::Client, frame) {
                self.machine.receive(&frame).unwrap();
            }
            moved = true;
        }
        moved |= self.machine_events();
        while let Some(frame) = self.machine.poll_frame() {
            for frame in (self.relay)(Side::Machine, frame) {
                self.client.receive(&frame).unwrap();
            }
            moved = true;
        }
        moved | self.client_events()
    }

    pub fn machine_events(&mut self) -> bool {
        let mut moved = false;
        while self.machine_reads
            && let Some(event) = self.machine.poll_event()
        {
            moved = true;
            match event {
                LinkEvent::Asked { circuit, request } => {
                    let codes = if request.needs_codes() {
                        self.codes.clone()
                    } else {
                        vec![]
                    };
                    self.machine.answer(circuit, &self.secret, codes).unwrap();
                }
                LinkEvent::Circuit { circuit, event } => {
                    if matches!(event, Event::Proven { .. }) {
                        let live = self.machine.circuit(circuit).unwrap();
                        match self.refusal {
                            Some(refusal) => live.refuse(refusal).unwrap(),
                            None => live.admit(b"desk").unwrap(),
                        }
                    }
                    self.at_machine.push((circuit, event));
                }
                LinkEvent::Greeted(_) | LinkEvent::PingEvery(_) => {}
            }
        }
        moved
    }

    pub fn client_events(&mut self) -> bool {
        let mut moved = false;
        while self.client_reads
            && let Some(event) = self.client.poll_event()
        {
            moved = true;
            if let LinkEvent::Circuit { circuit, event } = event {
                if let Event::Sign { challenge, .. } = &event {
                    let proof = self.device.proof(challenge);
                    self.client.circuit(circuit).unwrap().prove(&proof).unwrap();
                }
                self.at_client.push((circuit, event));
            }
        }
        moved
    }

    pub fn last_at_client(&self) -> &Event {
        &self.at_client.last().expect("no event at the client").1
    }

    pub fn last_at_machine(&self) -> &Event {
        &self.at_machine.last().expect("no event at the machine").1
    }

    /// Neither side ever saw the circuit open.
    pub fn assert_never_opened(&self, what: &str) {
        let opened = |(_, event): &(u32, Event)| matches!(event, Event::Open { .. });
        assert!(!self.at_client.iter().any(opened), "{what}");
        let proven = |(_, event): &(u32, Event)| matches!(event, Event::Proven { .. });
        assert!(!self.at_machine.iter().any(proven), "{what}");
    }
}

/// Numbers that look random and are the same at each run.
pub struct Seeded(pub u64);

impl Seeded {
    pub fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }

    pub fn bytes(&mut self, length: usize) -> Vec<u8> {
        (0..length).map(|_| self.next() as u8).collect()
    }
}

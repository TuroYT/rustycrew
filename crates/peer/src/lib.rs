//! The encrypted channel between a RustyCrew machine and its clients, as `docs/CONNECT.md`
//! describes it.
//!
//! There is no socket, clock, thread or async runtime here. A [`Link`] is one end of a socket: a
//! browser, a tokio server or a phone gives it the messages that arrive and sends those it
//! returns. One link carries several circuits, and each circuit is one client and one machine
//! with a Noise session between them. A relay in the middle reads the frames of [`Frame`] and
//! counts them with a [`Meter`]. It holds no key.
//!
//! # Driving a link
//!
//! 1. After each call on a link, handle [`Link::poll_event`] until it is empty. Credit goes back
//!    to the sender only then, so a driver that stops reading stops the sender.
//! 2. Then send what [`Link::poll_frame`] gives while the socket has room, one binary message
//!    each. Frames are chosen and encrypted at that moment: calling it early loses the priority
//!    of terminals.
//! 3. Keep the times: close what is unfinished after [`HANDSHAKE_TIME`], ping every
//!    [`PING_EVERY`], drop the socket after [`SILENCE`]. A driver that accepts sockets also closes
//!    one on which [`Link::has_open_circuit`] has been false for [`HANDSHAKE_TIME`].
//! 4. After an error of [`Link::receive`], send the frames that are left, then close the socket.
//!
//! ```
//! use p256::ecdsa::{SigningKey, signature::Signer};
//! use rustycrew_peer::*;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let greeting = Greeting { versions: Versions::CURRENT, instance: [0; 16], ping_every: 20 };
//! let secret = MachineSecret::generate()?;
//! let mut client = Link::dial(Side::Client, greeting);
//! let mut machine = Link::accept(Side::Machine, greeting);
//!
//! // The client knows the machine's key from its pairing.
//! let circuit = client.open(Goal::Connect(secret.public()), "")?;
//! let device = SigningKey::from_slice(&[7; 32])?; // In a browser: WebCrypto.
//! let mut received = Vec::new();
//!
//! loop {
//!     let mut quiet = true;
//!     // These two loops stand for the socket.
//!     while let Some(message) = client.poll_frame() {
//!         machine.receive(&message)?;
//!         quiet = false;
//!     }
//!     while let Some(message) = machine.poll_frame() {
//!         client.receive(&message)?;
//!         quiet = false;
//!     }
//!     while let Some(event) = machine.poll_event() {
//!         match event {
//!             LinkEvent::Asked { circuit, .. } => machine.answer(circuit, &secret, vec![])?,
//!             LinkEvent::Circuit { circuit, event: Event::Proven { device, .. } } => {
//!                 // Look the device up, then:
//!                 let _ = device;
//!                 let circuit = machine.circuit(circuit)?;
//!                 circuit.admit(b"desk")?;
//!                 circuit.send(Lane::Main, b"hello".to_vec())?;
//!             }
//!             _ => {}
//!         }
//!     }
//!     while let Some(event) = client.poll_event() {
//!         match event {
//!             LinkEvent::Circuit { circuit, event: Event::Sign { challenge, .. } } => {
//!                 let signature: p256::ecdsa::Signature = device.sign(challenge.message());
//!                 let key = device.verifying_key().to_sec1_point(false);
//!                 client.circuit(circuit)?.prove(&Proof {
//!                     device: DeviceKey::from_bytes(key.as_bytes())?,
//!                     signature: Signature::from_raw(&signature.to_bytes())?,
//!                     about: vec![],
//!                 })?;
//!             }
//!             LinkEvent::Circuit { event: Event::Message { bytes, .. }, .. } => received = bytes,
//!             _ => {}
//!         }
//!     }
//!     if quiet {
//!         break;
//!     }
//! }
//! assert!(client.circuit(circuit)?.is_open());
//! assert_eq!(received, b"hello");
//! # Ok(())
//! # }
//! ```
//!
//! # What is wiped
//!
//! Private keys, pairing keys and the keys that encrypt are overwritten when dropped, the pairing
//! key inside `snow` as soon as the first message is written or read, and no `Debug` shows them.
//! `tests/wiped.rs` looks for them in all the memory that a pairing frees.
//!
//! Two things stay out of reach without `unsafe`. One is the copies that the compiler leaves on
//! the stack. The other is what the handshake of `snow` leaves in freed memory: its chaining key,
//! from which **both keys of that session can be computed**, and its last message key. Someone
//! who reads the memory of the process after a handshake, before anything else is written there,
//! can therefore read that session. They get neither the code nor the machine's private key.

mod check;
mod circuit;
mod credit;
mod event;
mod frame;
mod keys;
mod limits;
mod link;
mod noise;
mod stream;

#[cfg(test)]
mod hostile;

pub use check::KeyCheck;
pub use circuit::Circuit;
pub use credit::{Allowance, Breach, Meter, Side};
pub use event::{Event, Fault, Misuse};
pub use frame::{CloseCode, Frame, FrameError, Greeting, HEADER, OpenRequest, Purpose, Versions};
pub use keys::{
    Challenge, DeviceKey, DeviceSigner, KeyError, MachineKey, MachineSecret, PairingKey, Proof,
    Signature,
};
pub use limits::*;
pub use link::{Link, LinkError, LinkEvent};
pub use noise::{Candidate, Goal};
pub use stream::{Lane, Refusal, ResetCode};

//! Credit: how much one end may send before the other has taken what it got.

use crate::{
    frame::Frame,
    limits::{CIRCUIT_CREDIT, FRAME_COST, TAG_BYTES},
};

/// Bytes that may still travel in one direction. The sender spends before it sends. The receiver
/// and a relay keep the same count from what they see, so all three agree on a breach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowance {
    left: u32,
    window: u32,
}

/// What a `DATA` frame with this payload spends from the credit of its circuit.
pub(crate) fn cost(payload: usize) -> usize {
    payload + FRAME_COST
}

/// More bytes than were granted, more granted than the window, or a frame that its sender may
/// send only once or not any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("more bytes than the credit allows")]
pub struct Breach;

impl Allowance {
    pub fn new(window: u32) -> Self {
        Self {
            left: window,
            window,
        }
    }

    /// The direction of a circuit, as `OPEN` leaves it.
    pub fn circuit() -> Self {
        Self::new(CIRCUIT_CREDIT)
    }

    pub fn left(&self) -> u32 {
        self.left
    }

    pub fn spend(&mut self, bytes: usize) -> Result<(), Breach> {
        let bytes = u32::try_from(bytes).map_err(|_| Breach)?;
        self.left = self.left.checked_sub(bytes).ok_or(Breach)?;
        Ok(())
    }

    pub fn grant(&mut self, bytes: u32) -> Result<(), Breach> {
        let left = self.left.checked_add(bytes).ok_or(Breach)?;
        if left > self.window {
            return Err(Breach);
        }
        self.left = left;
        Ok(())
    }

    /// Whether a frame of `clear` bytes fits once encrypted.
    pub(crate) fn fits(&self, clear: usize) -> bool {
        cost(clear + TAG_BYTES) <= self.left as usize
    }
}

/// Which end of a circuit a relay has just heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Client,
    Machine,
}

/// What one end of a circuit has sent.
#[derive(Clone, Copy, Debug)]
struct Sent {
    credit: Allowance,
    opened: bool,
    closed: bool,
}

/// The relay's count of one circuit. In each direction it lets through at most one `OPEN`, one
/// `CLOSE` and [`CIRCUIT_CREDIT`] of `DATA`, where each frame also costs [`FRAME_COST`]. So that
/// is all a relay can hold back for a slow reader, buffers included, if it does two things:
///
/// - close the circuit at the first breach;
/// - add up the `CREDIT` frames that wait for the same reader and send their sum as one. Each is
///   small, but they are not counted here and their number has no limit.
#[derive(Clone, Copy, Debug)]
pub struct Meter {
    client: Sent,
    machine: Sent,
}

impl Default for Meter {
    fn default() -> Self {
        let sent = Sent {
            credit: Allowance::circuit(),
            opened: false,
            closed: false,
        };
        Self {
            client: sent,
            machine: sent,
        }
    }
}

impl Meter {
    /// Call it for every frame of the circuit, before forwarding it.
    pub fn count(&mut self, from: Side, frame: &Frame<'_>) -> Result<(), Breach> {
        let (sender, other) = match from {
            Side::Client => (&mut self.client, &mut self.machine),
            Side::Machine => (&mut self.machine, &mut self.client),
        };
        if sender.closed {
            return Err(Breach);
        }
        match frame {
            Frame::Open { .. } if sender.opened => Err(Breach),
            Frame::Open { .. } => {
                sender.opened = true;
                Ok(())
            }
            Frame::Data { payload, .. } => sender.credit.spend(cost(payload.len())),
            Frame::Credit { bytes, .. } => other.credit.grant(*bytes),
            Frame::Close { .. } => {
                sender.closed = true;
                Ok(())
            }
            Frame::Hello(_) | Frame::Welcome(_) | Frame::Ping { .. } | Frame::Pong => Ok(()),
        }
    }
}

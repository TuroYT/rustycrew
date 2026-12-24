//! Credit: how much one end may send before the other has taken what it got.

use crate::{
    frame::Frame,
    limits::{CIRCUIT_CREDIT, TAG_BYTES},
};

/// Bytes that may still travel in one direction. The sender spends before it sends. The receiver
/// and a relay keep the same count from what they see, so all three agree on a breach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowance {
    left: u32,
    window: u32,
}

/// More bytes than were granted, or more granted than the window.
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

    /// Whether `clear` bytes fit once encrypted.
    pub(crate) fn fits(&self, clear: usize) -> bool {
        clear + TAG_BYTES <= self.left as usize
    }
}

/// Which end of a circuit a relay has just heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Client,
    Machine,
}

/// The relay's count of one circuit. What it holds back for a slow reader can never exceed
/// [`CIRCUIT_CREDIT`] in each direction, because it closes the circuit at the first breach.
#[derive(Clone, Copy, Debug)]
pub struct Meter {
    to_machine: Allowance,
    to_client: Allowance,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            to_machine: Allowance::circuit(),
            to_client: Allowance::circuit(),
        }
    }
}

impl Meter {
    /// Call it for every frame received, before forwarding it.
    pub fn count(&mut self, from: Side, frame: &Frame<'_>) -> Result<(), Breach> {
        let (sent, granted) = match from {
            Side::Client => (&mut self.to_machine, &mut self.to_client),
            Side::Machine => (&mut self.to_client, &mut self.to_machine),
        };
        match frame {
            Frame::Data { payload, .. } => sent.spend(payload.len()),
            Frame::Credit { bytes, .. } => granted.grant(*bytes),
            _ => Ok(()),
        }
    }
}

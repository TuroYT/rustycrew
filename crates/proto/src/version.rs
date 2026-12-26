//! Which clients and servers can talk to each other.
//!
//! One client serves machines of several ages, so both sides announce a range: the version
//! they speak and the oldest one they still accept. Inside the range:
//!
//! - a field added later has a default;
//! - an enum that clients receive has a value for what a newer server says: a neutral one it
//!   already had, or `Unknown`, which cannot be serialized and so is never sent back.

use crate::{Hello, SessionInfo};
use serde::Serialize;

/// Raised by a change that the other side can notice.
pub const PROTOCOL_VERSION: u32 = 3;
/// The oldest client this server works with. Raise it when a change breaks older clients.
pub const OLDEST_CLIENT: u32 = 3;
/// The oldest server this client works with: those of the two minor releases before it.
pub const OLDEST_SERVER: u32 = 3;

/// The one that must be updated before the two can talk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Client,
    Server,
}

/// What one side announces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: u32,
    /// The oldest version of the other side it still accepts.
    pub oldest: u32,
}

impl Offer {
    /// This version, as a client.
    pub const CLIENT: Self = Self {
        version: PROTOCOL_VERSION,
        oldest: OLDEST_SERVER,
    };

    /// Whether a client with this offer can use `server`, or else who is too old.
    pub fn accepts(self, server: Self) -> Result<(), Side> {
        if server.version < self.oldest {
            Err(Side::Server)
        } else if self.version < server.oldest {
            Err(Side::Client)
        } else {
            Ok(())
        }
    }
}

impl SessionInfo {
    pub fn offer(&self) -> Offer {
        Offer {
            version: self.protocol,
            oldest: self.oldest_client,
        }
    }
}

impl Hello {
    pub fn offer(&self) -> Offer {
        Offer {
            version: self.protocol,
            oldest: self.oldest_client,
        }
    }
}

/// Whether a value that was read holds nothing that only a newer version knows.
pub fn is_known<T: Serialize + ?Sized>(value: &T) -> bool {
    serde_json::to_writer(std::io::sink(), value).is_ok()
}

#[cfg(test)]
#[path = "version_tests.rs"]
mod tests;

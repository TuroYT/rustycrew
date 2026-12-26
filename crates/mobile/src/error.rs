//! What can go wrong, in words that the shell shows as they are.

use rustycrew_peer::{Misuse, Versions};

/// Kotlin gets one class per case, with the sentence as its message.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CoreError {
    #[error("\"{0}\" is not an address. It looks like http://192.168.1.4:4577.")]
    BadAddress(String),
    #[error("A pairing code has 12 letters and digits, such as 7K2M-9QXD-0HTR.")]
    BadCode,
    #[error("This is not a pairing link of RustyCrew.")]
    NotALink,
    #[error(
        "{address} does not answer ({reason}). Check that RustyCrew runs there and that this phone is on the same network or on Tailscale."
    )]
    Unreachable { address: String, reason: String },
    #[error(
        "{address} answers, but not as a RustyCrew machine that this app can talk to ({reason}). Check the address, and update RustyCrew there."
    )]
    NotAMachine { address: String, reason: String },
    #[error("The certificate of {address} was refused: {reason}.")]
    Certificate { address: String, reason: String },
    #[error("{0} has too many connections waiting. Try again in a minute.")]
    Busy(String),
    #[error(
        "Another machine answers at {0}. Its key is not the one of the machine you approved, so nothing was sent to it."
    )]
    WrongMachine(String),
    #[error("The code is wrong, already used or expired. Create a new one with rustycrew pair.")]
    CodeRefused,
    #[error("This phone is no longer approved on {0}. Pair it again to use this machine.")]
    NotApproved(String),
    #[error("{0} is already approved on this phone.")]
    AlreadyPaired(String),
    #[error("RustyCrew on {0} is too old for this app. Update it there, then try again.")]
    UpdateMachine(String),
    #[error("This app is too old for {0}. Update the app, then try again.")]
    UpdateApp(String),
    #[error("The connection to {0} dropped. Try again.")]
    Dropped(String),
    #[error("{0} is offline. It has to be on, with RustyCrew running.")]
    Offline(String),
    #[error("{0} is not in the list of your Connect account. Link it again there.")]
    NotListed(String),
    #[error("That is not the address of a Connect server: {0}.")]
    BadConnect(String),
    #[error("{address} cannot be reached: {reason}.")]
    ConnectUnreachable { address: String, reason: String },
    #[error(
        "{address} does not answer like a Connect server ({reason}). Check the address, and that its proxy lets WebSockets through."
    )]
    NotConnect { address: String, reason: String },
    /// What the server says about a refusal, which is not the app's own word.
    #[error("{address} says: {message}")]
    Connect { address: String, message: String },
    #[error("This phone is signed in at {0}.")]
    OtherConnect(String),
    #[error(
        "Your session at {0} has ended. Sign in again in the list of machines to reach them from anywhere."
    )]
    SignedOut(String),
    #[error("This machine is reached through {0}. Sign in there first.")]
    NeedsConnect(String),
    #[error("This machine is no longer in the list.")]
    UnknownMachine,
    #[error("The phone's key store failed: {0}")]
    Keystore(String),
    #[error("The list of machines could not be read or saved: {0}")]
    Storage(String),
    #[error("GitHub answered something else than a release of RustyCrew: {0}")]
    BadRelease(String),
    #[error("The app could not start its network part: {0}")]
    Start(String),
}

impl CoreError {
    /// Which side is too old, when no version fits.
    pub(crate) fn versions(ours: Versions, theirs: Versions, place: &str) -> Self {
        if theirs.newest < ours.oldest {
            Self::UpdateMachine(place.to_owned())
        } else {
            Self::UpdateApp(place.to_owned())
        }
    }

    /// The circuit ended under a call, which only happens when the other end closed it.
    pub(crate) fn ended(_: Misuse, place: &str) -> Self {
        Self::Dropped(place.to_owned())
    }

    /// The same failure, met on the way to a Connect server.
    pub(crate) fn of_connect(self, origin: &str) -> Self {
        let address = origin.to_owned();
        match self {
            Self::Unreachable { reason, .. } => Self::ConnectUnreachable { address, reason },
            Self::NotAMachine { reason, .. } => Self::NotConnect { address, reason },
            other => other,
        }
    }

    /// How much a failure says when every address of a machine failed. The highest is shown.
    pub(crate) fn weight(&self) -> u8 {
        match self {
            Self::Unreachable { .. } => 0,
            Self::NotAMachine { .. }
            | Self::Dropped(_)
            | Self::NotListed(_)
            | Self::ConnectUnreachable { .. }
            | Self::NotConnect { .. } => 1,
            Self::Certificate { .. } | Self::Offline(_) => 2,
            Self::WrongMachine(_) => 3,
            Self::Busy(_) | Self::SignedOut(_) => 4,
            _ => 5,
        }
    }
}

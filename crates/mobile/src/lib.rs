//! The core of the RustyCrew app, as `docs/ANDROID.md` describes it.
//!
//! It knows the approved machines, reaches them over the LAN, Tailscale or the user's Connect
//! server, pairs with new ones and carries the messages of the page. The encrypted session is the one of `rustycrew-peer`.
//! The shell, written in Kotlin, holds the private keys behind [`Keystore`] and the encrypted
//! file behind [`Vault`]: the core asks for signatures and never sees a private key.
//!
//! Nothing here is specific to Android except `android.rs`, so the tests run on any computer.

// The code that UniFFI generates needs it. No other module of the workspace has this exception.
#![allow(unsafe_code)]

mod address;
#[cfg(target_os = "android")]
mod android;
mod answer;
mod bridge;
mod connect;
mod core;
mod error;
mod http;
mod machines;
mod pairing;
mod remote;
mod routes;
mod session;
mod shell;
mod socket;
mod update;
mod watch;
mod wire;

#[cfg(test)]
mod tests;

pub use address::{PairingLink, is_local_network, is_this_phone, read_pairing_link};
pub use answer::{Answered, TextPart, visible_text};
pub use connect::{ConnectAccount, ConnectMachine, ConnectMachines, SignedIn};
pub use core::{Core, Forgotten};
pub use error::CoreError;
pub use machines::Machine;
pub use routes::{Route, RouteKind};
pub use session::{Session, SessionState};
pub use shell::{Keystore, Page, ShareLimits, ShellError, Vault, set_language, share_limits};
pub use update::{Update, newer_release};
pub use watch::{
    NoticeId, NoticeKind, PhoneCommand, PhoneNotice, Watch, WatchState, Watched, Watcher,
};

uniffi::setup_scaffolding!();

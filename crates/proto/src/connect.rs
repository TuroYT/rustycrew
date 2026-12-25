//! The link of a machine to a RustyCrew Connect server. See `docs/CONNECT.md`.

use crate::Millis;
use serde::{Deserialize, Serialize};

/// Where the machine stands with Connect.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectStatus {
    /// The server that this machine is linked to.
    pub link: Option<ConnectLink>,
    /// A link that is being made.
    pub request: Option<ConnectRequest>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectLink {
    /// `https://connect.example.com`
    pub url: String,
    /// The name of the account there.
    pub account: String,
    pub state: ConnectState,
    /// Why it is not online, written to be shown as it is.
    #[serde(default)]
    pub problem: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectState {
    /// The first attempt goes on.
    Connecting,
    Online,
    /// It tries again by itself.
    Offline,
    /// Someone removed the machine on the server. It has to be linked again.
    Removed,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// The machine waits for somebody to open its link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectRequest {
    pub url: String,
    /// 8 characters, e.g. `7K2M-9QXD`, to type on the server's page `/add`.
    pub code: String,
    /// `{url}/add#{code}`
    pub link: String,
    /// Square matrix of the QR code for `link`, row by row.
    pub qr: Vec<Vec<bool>>,
    pub expires_at: Millis,
    pub step: ConnectStep,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum ConnectStep {
    /// Nobody has opened the link yet.
    Waiting,
    /// This account wants the machine. Nothing is stored before `ConnectAnswer`.
    Asked {
        account: String,
        /// The browser that asks, and where from.
        browser: String,
        address: String,
    },
    /// The answer was yes, and the server is noting it.
    Adding,
    /// It came to nothing, for this reason.
    Ended { message: String },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// How unlinking went.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectUnlinked {
    pub url: String,
    /// The server was told. Otherwise it still lists the machine, which cannot be reached there.
    pub told: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_of_a_newer_server_are_told_apart() {
        let state: ConnectState = serde_json::from_str("\"dreaming\"").unwrap();
        assert_eq!(state, ConnectState::Unknown);
        let step: ConnectStep = serde_json::from_str(r#"{"at":"singing","song":1}"#).unwrap();
        assert_eq!(step, ConnectStep::Unknown);
        let step = serde_json::to_string(&ConnectStep::Waiting).unwrap();
        assert_eq!(step, r#"{"at":"waiting"}"#);
    }
}

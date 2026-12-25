//! The link of a machine to a RustyCrew Connect server. See `docs/CONNECT.md`.

use crate::{Access, Millis};
use serde::{Deserialize, Serialize};

/// Where the machine stands with Connect.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectStatus {
    /// The server that this machine is linked to.
    pub link: Option<ConnectLink>,
    /// A link that is being made.
    pub request: Option<ConnectRequest>,
    #[serde(default)]
    pub browsers: BrowserRule,
}

/// What browsers may do that come through the pages of Connect. The programs of a browser come
/// from that server, so its owner could change them: some want to allow less than an app gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserRule {
    /// As much as each one was approved for.
    #[default]
    Full,
    /// Watching, at most.
    Watch,
    /// Nothing at all.
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Off,
}

impl BrowserRule {
    /// What is left of the access of a browser. `None` when it may not come in.
    pub fn allows(self, approved: Access) -> Option<Access> {
        match self {
            Self::Full => Some(approved),
            Self::Watch => Some(Access::ReadOnly),
            Self::Off => None,
        }
    }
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
    /// `{url}/add#{code}`. When `approves` is set, 12 characters of a pairing code follow.
    pub link: String,
    /// What the browser that opens `link` may do on this machine, besides listing it. Typing
    /// `code` alone gives nothing.
    #[serde(default)]
    pub approves: Option<Access>,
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
        let rule: BrowserRule = serde_json::from_str("\"sometimes\"").unwrap();
        assert_eq!(rule, BrowserRule::Off);
    }

    #[test]
    fn the_rule_only_takes_away() {
        use Access::{Full, ReadOnly};
        for (rule, full, watching) in [
            (BrowserRule::Full, Some(Full), Some(ReadOnly)),
            (BrowserRule::Watch, Some(ReadOnly), Some(ReadOnly)),
            (BrowserRule::Off, None, None),
        ] {
            assert_eq!((rule.allows(Full), rule.allows(ReadOnly)), (full, watching));
        }
    }
}

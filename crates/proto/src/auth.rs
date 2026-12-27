//! Pairing and devices.
//!
//! HTTP routes, all JSON:
//! - `POST /api/pair` with [`PairRequest`], sets the session cookie, returns [`PairResponse`].
//! - `GET /api/session` returns [`SessionInfo`], or 401.
//! - `POST /api/logout`.
//! - `POST /api/attachments?name=…` with the raw bytes, returns [`crate::Attachment`].
//! - `GET /api/attachments/{id}` returns the bytes.
//! - `POST /api/call` with one [`crate::rpc::Call`], returns its [`crate::Outcome`]. Bearer token only.
//! - `GET /ws` upgrades to the WebSocket.
//! - `GET /peer` upgrades to the encrypted session of `docs/CONNECT.md`. Not for web pages.
//! - `GET /healthz` returns 200 without authentication.
//!
//! The browser sends its session as an `HttpOnly` cookie, the CLI as a bearer token. The app
//! proves inside its session that it holds its key.

use crate::{DeviceId, Millis};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    #[default]
    Full,
    /// Can watch every thread but change nothing and open no terminal.
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    ReadOnly,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRequest {
    pub code: String,
    /// Shown in the device list, e.g. `Firefox on Android`.
    pub device_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponse {
    pub device: Device,
    /// Bearer token, only filled when the request asks for it with `?token=1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub device: Device,
    pub server_name: String,
    pub server_version: String,
    pub protocol: u32,
    /// The oldest client this server still works with. See [`crate::version`].
    #[serde(default)]
    pub oldest_client: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub access: Access,
    pub created_at: Millis,
    pub last_seen_at: Millis,
    /// The device making the request.
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub client: ClientKind,
    /// The device whose code approved this one, which may be gone since. `None` when the code
    /// was made on the machine itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<DeviceId>,
}

/// The devices that `chosen` approved, directly or through each other. Whoever stole a device
/// may have paired others with it.
pub fn approved_by<'a>(devices: &'a [Device], chosen: &[&Device]) -> Vec<&'a Device> {
    let mut makers: Vec<&DeviceId> = chosen.iter().map(|device| &device.id).collect();
    let mut found = Vec::new();
    loop {
        let next = devices.iter().find(|device| {
            let maker = device.approved_by.as_ref();
            !makers.contains(&&device.id) && maker.is_some_and(|maker| makers.contains(&maker))
        });
        let Some(device) = next else {
            return found;
        };
        makers.push(&device.id);
        found.push(device);
    }
}

/// What a device is approved with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    /// A session token: a browser or a program.
    #[default]
    Browser,
    /// The RustyCrew app, with a key that never leaves the phone.
    App,
    /// A browser on the pages of a Connect server, with a key that it cannot read. The machine
    /// may allow it less, see [`crate::BrowserRule`].
    ConnectBrowser,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Tablet,
    Mobile,
    #[default]
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Desktop,
}

impl DeviceKind {
    /// Guessed from the name a device gave when it paired, e.g. `Firefox on Android`.
    pub fn from_name(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
        if has(&["ipad", "tablet"]) {
            Self::Tablet
        } else if has(&["iphone", "android", "mobile", "phone"]) {
            Self::Mobile
        } else {
            Self::Desktop
        }
    }
}

/// What the device list shows besides [`Device`] itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub id: DeviceId,
    pub kind: DeviceKind,
    /// Has an open connection to the server right now.
    pub connected: bool,
}

/// Whether only the computer itself can open this address: no phone can, so it gets no QR code.
pub fn is_local_only(address: &str) -> bool {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => match authority.rsplit_once(':') {
            // A bare IPv6 address has several colons and no port.
            Some((host, _)) if !host.contains(':') => host,
            _ => authority,
        },
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| {
            let ip = ip.to_canonical();
            ip.is_loopback() || ip.is_unspecified()
        })
}

/// Returned once. The code is never shown again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pairing {
    pub code: String,
    /// `{origin}/#pair={code}`: the secret stays in the fragment, out of server logs.
    pub url: String,
    pub expires_at: Millis,
    /// Square matrix of the QR code for `url`, row by row.
    pub qr: Vec<Vec<bool>>,
}

#[cfg(test)]
mod local_addresses {
    use super::is_local_only;

    #[test]
    fn loopback_addresses_are_for_this_computer_only() {
        for local in [
            "http://127.0.0.1:4577",
            "http://LocalHost:4577",
            "https://localhost./x",
            "http://crew.localhost:4577",
            "http://[::1]:4577/",
            "http://[::ffff:127.0.0.1]:4577",
            "::1",
            "127.0.0.2",
            "http://0.0.0.0:80",
            "http://user@127.0.0.1:4577/#pair=A",
        ] {
            assert!(is_local_only(local), "{local}");
        }
        for remote in [
            "http://192.168.1.4:4577",
            "https://crew.example.com",
            "http://10.0.0.2",
            "http://127.example.com",
            "http://localhost.example.com",
            "http://127.0.0.1@192.168.1.4",
            "fd00::1",
            "",
        ] {
            assert!(!is_local_only(remote), "{remote}");
        }
    }
}

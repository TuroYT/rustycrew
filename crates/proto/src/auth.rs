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
//! - `GET /healthz` returns 200 without authentication.
//!
//! The browser sends its session as an `HttpOnly` cookie, the CLI as a bearer token.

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

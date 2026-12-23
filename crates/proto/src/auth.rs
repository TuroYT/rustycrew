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

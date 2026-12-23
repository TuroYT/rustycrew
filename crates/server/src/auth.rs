//! Device sessions, pairing codes, and checks on `Host` and `Origin`.

use crate::Shared;
use axum::http::HeaderMap;
use rustycrew_proto::*;

pub struct Auth {}

#[allow(unused_variables, clippy::todo)]
impl Auth {
    pub fn new() -> Self {
        todo!()
    }
    pub async fn create_pairing(
        app: &Shared,
        origin: &str,
        access: Access,
    ) -> Result<Pairing, RpcError> {
        todo!()
    }
    /// From the session cookie or the `Authorization: Bearer` header.
    pub async fn device(app: &Shared, headers: &HeaderMap) -> Option<Device> {
        todo!()
    }
    /// Drops the device and closes its sockets.
    pub async fn revoke(app: &Shared, id: &DeviceId) -> Result<(), RpcError> {
        todo!()
    }

    /// A token that lets one thread's agent call `/mcp`. Valid until revoked or restart.
    pub fn mcp_token(&self, thread: &ThreadId) -> String {
        todo!()
    }
    pub fn mcp_thread(&self, token: &str) -> Option<ThreadId> {
        todo!()
    }
    pub fn mcp_revoke(&self, thread: &ThreadId) {
        todo!()
    }
}

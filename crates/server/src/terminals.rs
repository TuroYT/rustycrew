//! Terminals of every project and thread, and which clients watch them.

use crate::{Shared, hub::ClientId};
use rustycrew_proto::{rpc::*, *};

pub struct Terminals {}

#[allow(unused_variables, clippy::todo)]
impl Terminals {
    pub fn new() -> Self {
        todo!()
    }
    pub fn list(&self) -> Vec<TerminalInfo> {
        todo!()
    }
    pub async fn open(&self, app: &Shared, call: TerminalOpen) -> Result<TerminalInfo, RpcError> {
        todo!()
    }
    pub fn attach(
        &self,
        app: &Shared,
        client: ClientId,
        id: &TerminalId,
    ) -> Result<TerminalReplay, RpcError> {
        todo!()
    }
    pub fn detach(&self, client: ClientId, id: &TerminalId) {
        todo!()
    }
    /// The client disconnected.
    pub fn detach_all(&self, client: ClientId) {
        todo!()
    }
    pub fn input(&self, id: &TerminalId, data: &str) -> Result<(), RpcError> {
        todo!()
    }
    pub fn resize(
        &self,
        app: &Shared,
        id: &TerminalId,
        cols: u16,
        rows: u16,
    ) -> Result<(), RpcError> {
        todo!()
    }
    pub fn close(&self, app: &Shared, id: &TerminalId) -> Result<(), RpcError> {
        todo!()
    }
    /// Closes terminals of a deleted thread or project.
    pub fn close_for(&self, app: &Shared, thread: Option<&ThreadId>, project: Option<&ProjectId>) {
        todo!()
    }
}

//! Fan-out of changes to connected clients.
//!
//! Consistency rule: whoever changes a thread holds its [`Gate`] while it saves and
//! publishes, and whoever takes a snapshot holds the same gate while it reads and
//! registers. A subscriber therefore sees a snapshot at `seq` N, then N+1, N+2, …

use rustycrew_proto::*;
use tokio::sync::mpsc;

/// Frames waiting for one slow client before it is told it lagged.
pub const CLIENT_BUFFER: usize = 1024;

/// One connected WebSocket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClientId(pub u64);

#[derive(Clone)]
pub struct Hub {}

/// Exclusive access to one thread's change stream.
pub struct Gate {}

#[allow(unused_variables, clippy::todo)]
impl Hub {
    pub fn new() -> Self {
        todo!()
    }

    /// Registers a client. When its buffer is full, frames are dropped and it receives one `Lagged`.
    pub fn connect(&self) -> (ClientId, mpsc::Receiver<ServerFrame>) {
        todo!()
    }
    pub fn disconnect(&self, client: ClientId) {
        todo!()
    }
    pub fn disconnect_all_of(&self, clients: &[ClientId]) {
        todo!()
    }

    /// To every client.
    pub fn shell(&self, change: ShellChange) {
        todo!()
    }

    /// Waits for the thread's gate.
    pub async fn gate(&self, thread: &ThreadId) -> Gate {
        todo!()
    }
    pub fn unsubscribe(&self, client: ClientId, thread: &ThreadId) {
        todo!()
    }

    /// Sends one frame to one client.
    pub fn send(&self, client: ClientId, frame: ServerFrame) {
        todo!()
    }
}

#[allow(unused_variables, clippy::todo)]
impl Gate {
    /// Sequence number of the last published change.
    pub fn seq(&self) -> u64 {
        todo!()
    }
    pub fn subscribe(&mut self, client: ClientId) {
        todo!()
    }
    /// Numbers the change and sends it to every subscriber. Save it to the store first,
    /// except for `Append`, whose text must be in the live overlay.
    pub fn publish(&mut self, change: ThreadChange) {
        todo!()
    }

    /// Items whose newest text is not in the store yet. Snapshots prefer these over stored rows.
    pub fn live(&self) -> Vec<Item> {
        todo!()
    }
    pub fn live_set(&mut self, item: Item) {
        todo!()
    }
    pub fn live_append(&mut self, id: &ItemId, text: &str) {
        todo!()
    }
    pub fn live_clear(&mut self, id: &ItemId) {
        todo!()
    }
}

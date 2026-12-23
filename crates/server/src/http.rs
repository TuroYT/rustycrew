//! Routes, middleware and the WebSocket loop.

use crate::{Config, Shared};

/// A bound server, ready to run.
pub struct Server {
    pub app: Shared,
}

#[allow(unused_variables, clippy::todo)]
impl Server {
    /// Opens the store, binds the port and starts background work.
    pub async fn bind(config: Config) -> anyhow::Result<Self> {
        todo!()
    }
    pub fn local_addr(&self) -> std::net::SocketAddr {
        todo!()
    }
    /// Serves until `stop` resolves, then ends agents and terminals.
    pub async fn run(self, stop: impl Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
        todo!()
    }
}

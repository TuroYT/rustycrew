//! The RustyCrew server. See `docs/ARCHITECTURE.md`.

pub mod api;
pub mod assets;
pub mod auth;
pub mod catalog;
pub mod config;
pub mod engine;
pub mod http;
pub mod hub;
pub mod mcp;
pub mod scheduler;
pub mod terminals;
#[cfg(test)]
mod testing;
mod util;

pub use config::Config;

use rustycrew_store::Store;
use std::sync::Arc;

/// Everything a request handler may need. Shared by every task.
pub struct App {
    pub config: Config,
    /// Changes on every start.
    pub boot_id: String,
    pub store: Store,
    pub hub: hub::Hub,
    pub catalog: catalog::Catalog,
    pub engine: engine::Engine,
    pub terminals: terminals::Terminals,
    pub auth: auth::Auth,
}

pub type Shared = Arc<App>;

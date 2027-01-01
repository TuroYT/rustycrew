//! The RustyCrew server. See `docs/ARCHITECTURE.md`.

pub mod api;
pub mod auth;
pub mod awake;
pub mod browser;
pub mod catalog;
pub mod config;
pub mod connect;
pub mod counting;
pub mod dictation;
pub mod engine;
pub mod http;
pub mod hub;
pub mod mcp;
mod pdf;
pub mod resets;
pub mod scheduler;
mod secrets;
pub mod t3;
pub mod terminals;
mod tooling;
pub mod updates;
mod util;

pub use config::Config;
pub use pdf::worker as pdf_worker;
pub use rustycrew_assets as assets;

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
    pub browser: browser::Browser,
    pub auth: auth::Auth,
    pub connect: connect::Connect,
    pub dictation: dictation::Dictation,
    /// The count of what past conversations used.
    pub counting: counting::Counting,
    /// What is known of the rate limit resets of each account.
    pub resets: resets::Accounts,
    /// Keeps the machine awake while agents work.
    pub awake: awake::KeepAwake,
    /// What is known of newer releases.
    pub updates: updates::Updates,
    /// The private key by which devices recognise this machine.
    pub machine: rustycrew_peer::MachineSecret,
}

pub type Shared = Arc<App>;

impl App {
    /// The data folder without a server on it: calls work, and nothing runs by itself. For the
    /// command line while the server is stopped. The caller holds the [`config::HomeLock`].
    pub fn offline(config: Config, store: Store) -> anyhow::Result<Shared> {
        Ok(Arc::new(Self {
            boot_id: String::new(),
            store,
            hub: hub::Hub::new(),
            catalog: catalog::Catalog::new(),
            engine: engine::Engine::new(),
            terminals: terminals::Terminals::new(),
            browser: browser::Browser::default(),
            auth: auth::Auth::new(),
            connect: connect::Connect::default(),
            dictation: dictation::Dictation::default(),
            counting: counting::Counting::default(),
            // Of nobody: no device connects to it.
            resets: Default::default(),
            awake: Default::default(),
            updates: Default::default(),
            machine: rustycrew_peer::MachineSecret::generate()?,
            config,
        }))
    }
}

//! The contract between the RustyCrew server and its clients.
//!
//! Everything here is plain data that compiles for the host and for `wasm32`.
//! Wire format: JSON text frames over one WebSocket (see [`wire`]), plus a few
//! HTTP routes for pairing and uploads (see [`auth`]).

pub mod agent;
pub mod auth;
pub mod browser;
pub mod connect;
pub mod crew;
pub mod dictation;
pub mod files;
pub mod git;
pub mod host;
pub mod ids;
pub mod import;
pub mod keys;
pub mod media;
pub mod model;
pub mod news;
pub mod order;
pub mod place;
pub mod pr;
pub mod request;
pub mod rpc;
pub mod schedule;
pub mod secret;
pub mod session;
pub mod settings;
pub mod settings_patch;
pub mod shortcuts;
pub mod snooze;
pub mod thread;
pub mod tools;
pub mod unseen;
pub mod usage;
pub mod version;
pub mod wire;

pub use agent::*;
pub use auth::*;
pub use browser::*;
pub use connect::*;
pub use crew::{
    CREW_ACTIONS, CREW_LINE_CHARS, CREW_PREVIEW_CHARS, Crew, CrewAction, CrewId, CrewMember,
    CrewPhase, CrewRun, CrewState, CrewWork,
};
pub use dictation::*;
pub use files::*;
pub use git::*;
pub use host::*;
pub use ids::*;
pub use import::*;
pub use keys::Keybinding;
pub use media::*;
pub use model::*;
pub use news::*;
pub use pr::*;
pub use request::*;
pub use schedule::*;
pub use secret::*;
pub use session::*;
pub use settings::*;
pub use settings_patch::SettingsPatch;
pub use snooze::*;
pub use thread::*;
pub use tools::*;
pub use unseen::{in_order, visible};
pub use usage::*;
pub use version::{OLDEST_CLIENT, OLDEST_SERVER, PROTOCOL_VERSION, Side};
pub use wire::*;

/// Product name shown in every user-facing place.
pub const PRODUCT: &str = "RustyCrew";
/// Longest message a user can send, in characters.
pub const MAX_MESSAGE_CHARS: usize = 120_000;
/// Largest single upload, in bytes.
pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
/// Most files attached to one message.
pub const MAX_ATTACHMENTS: usize = 20;

/// Milliseconds since the Unix epoch, UTC.
pub type Millis = i64;

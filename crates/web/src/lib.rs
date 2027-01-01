//! The RustyCrew web client. See `docs/WEB.md`.
//!
//! A library, so that its logic can be tested on the host; `main.rs` mounts it.

mod actions;
pub mod app;
pub mod clock;
pub mod commands;
pub mod composer;
mod connect;
mod connection;
pub mod crew;
#[cfg(any(debug_assertions, feature = "demo"))]
mod demo;
pub mod dictation;
mod fleet;
pub mod fuzzy;
#[cfg(test)]
mod guide;
pub mod highlight;
mod host;
pub mod keys;
pub mod layout;
pub mod net;
mod new_thread;
pub mod notify;
mod pairing;
mod palette;
pub mod panel;
pub mod paths;
mod phone;
pub mod prefs;
mod pull_requests;
mod remote;
pub mod router;
mod schedules;
mod sessions;
pub mod settings;
mod sidebar;
mod sound;
pub mod state;
mod t3_import;
pub mod thread;
pub mod thread_actions;
mod tone;
mod trust;
pub mod ui;
mod usage;
mod welcome;

/// Takes over the page.
pub fn mount() {
    console_error_panic_hook::set_once();
    prefs::apply_language();
    leptos::mount::mount_to_body(app::Root);
}

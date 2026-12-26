//! What the server told us, as signals.
//!
//! [`shell::Shell`] holds what every screen shares, [`thread::ThreadState`] one open
//! conversation. The rules that apply server frames to them have no browser
//! dependency and are tested on the host.

pub mod git;
pub mod open;
pub mod pages;
pub mod review;
pub mod shell;
pub mod sidebar;
pub mod terminals;
pub mod thread;

use leptos::prelude::*;

/// Sets a signal only when the value differs, so nothing downstream runs for nothing.
pub(crate) fn put<S, T>(signal: &S, value: T)
where
    S: WithUntracked<Value = T> + Set<Value = T>,
    T: PartialEq,
{
    if signal.with_untracked(|now| *now != value) {
        signal.set(value);
    }
}

//! Approves this browser on a machine that was just added, with the code that its link carried.

use super::api;
use crate::remote::{self, vault};
use gloo_timers::future::TimeoutFuture;
use rustycrew_connect_api::Machine;
use rustycrew_proto::ErrorCode;
use web_sys::AbortController;

/// How long the machine may take to connect after it was added.
const TRIES: u32 = 60;
const EACH_MS: u32 = 1000;

/// Returns whether this browser can open the machine `id` now. It can still be approved later,
/// so a failure is no reason to stop anybody.
pub async fn approve_here(id: &str, code: &str) -> bool {
    for _ in 0..TRIES {
        if let Some(machine) = listed(id).await {
            let Some(key) = vault::from_hex(&machine.key) else {
                return false;
            };
            // Added again: the approval of the last time still stands.
            if matches!(vault::load(&key).await, Ok(Some(_))) {
                return true;
            }
            if machine.online {
                match remote::approve(code, id, &machine.name, key).await {
                    Ok(()) => return true,
                    // It did not answer yet.
                    Err(error) if error.code == ErrorCode::External => {}
                    Err(_) => return false,
                }
            }
        }
        TimeoutFuture::new(EACH_MS).await;
    }
    false
}

async fn listed(id: &str) -> Option<Machine> {
    let controller = AbortController::new().ok()?;
    let list = api::machines("", &controller.signal()).await.ok()?;
    list.machines.into_iter().find(|machine| machine.id == id)
}

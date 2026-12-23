//! Starts scheduled prompts.

use crate::Shared;

/// Called once by the HTTP server after `Engine::start`. Must not block: long work goes to a task.
pub fn start(_app: &Shared) {}

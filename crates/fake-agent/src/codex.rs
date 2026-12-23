//! The Codex side of the fake agent.

use std::process::ExitCode;

pub fn run(_args: &[String]) -> ExitCode {
    eprintln!("rustycrew-fake-agent does not speak the Codex protocol yet");
    ExitCode::FAILURE
}

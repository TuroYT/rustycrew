//! The Agent Client Protocol side of the fake agent.

use std::process::ExitCode;

pub fn run(_args: &[String]) -> ExitCode {
    eprintln!("rustycrew-fake-agent does not speak the Agent Client Protocol protocol yet");
    ExitCode::FAILURE
}

//! Looking at an Agent Client Protocol agent without talking to a model: start it,
//! open an empty session in an empty folder, read what it says, and let it go.

use super::{
    machine::{Machine, Setup},
    settings::Wanted,
    wait_until,
    workspace::Root,
};
use crate::{
    Launch, Tooling,
    probe::{Probe, unavailable},
    process::{Output, Process, program_name},
    rpc::Peer,
};
use rustycrew_proto::*;
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// Agents announce their commands just after the session. Not all of them do.
const COMMANDS_WAIT: Duration = Duration::from_millis(1500);

/// Fills `found` as the agent answers, so that a slow agent still tells what it has said.
pub(crate) async fn detect(launch: &Launch, folder: &Path, found: &mut Probe) {
    let mut process = match Process::spawn(launch, &[], folder) {
        Ok(process) => process,
        Err(error) => {
            found.status = unavailable(&error);
            return;
        }
    };
    let setup = Setup {
        name: program_name(&launch.command),
        root: Root::new(folder),
        resume: None,
        fork: false,
        mcp: None,
        tools: Tooling::default(),
        wanted: Wanted::default(),
        mode: PermissionMode::default(),
    };
    let mut machine = Machine::new(setup, Peer::new(process.outbox(), true));
    machine.connect();
    let mut commands_by: Option<Instant> = None;
    loop {
        if let Some(failure) = machine.failure() {
            let message = failure.message.clone();
            found.status = match failure.class {
                FailureClass::Auth => AgentStatus::SignedOut { hint: message },
                _ => AgentStatus::Error { message },
            };
            break;
        }
        if machine.is_ready() {
            found.status = AgentStatus::Ready;
            if machine.commands().is_some() {
                break;
            }
            commands_by.get_or_insert_with(|| Instant::now() + COMMANDS_WAIT);
        }
        tokio::select! {
            output = process.next() => match output {
                Output::Line(line) => {
                    machine.frame(&line);
                    // Kept as it comes: time may run out before the end.
                    if found.version.is_none() {
                        found.version = machine.agent().and_then(|agent| agent.version.clone());
                    }
                }
                Output::Exited(exit) => {
                    if !machine.is_ready() {
                        found.status = AgentStatus::Error { message: exit.describe() };
                    }
                    break;
                }
            },
            () = wait_until(commands_by) => break,
        }
    }
    if let Some((models, current)) = machine.models() {
        found.models = models;
        found.default_model = current;
    }
    found.commands = machine.commands().map(<[_]>::to_vec).unwrap_or_default();
    process.kill();
}

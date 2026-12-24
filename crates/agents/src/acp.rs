//! Any agent that speaks the Agent Client Protocol on stdio: OpenCode, Gemini CLI and
//! the rest of the registry.
//!
//! One long-lived process per session. [`machine`] holds the conversation, this file the
//! process: launching it, ending it, and noticing when it stops answering.
//!
//! A turn that started always ends with `TurnEnded`, before `Exited` when the process
//! dies. The protocol has no portable permission mode, so requests are answered here
//! according to the mode. It cannot take a message while a turn runs: later prompts wait.

mod agent;
mod detect;
mod machine;
mod permission;
mod settings;
mod text;
mod tools;
mod workspace;

use crate::{
    process::{Output, Process},
    rpc::Peer,
    *,
};
pub(crate) use detect::detect;
use machine::{Machine, Setup};
use settings::Wanted;
use std::time::{Duration, Instant as StdInstant};
use tokio::time::{Instant, sleep_until};
use workspace::Root;

/// Time to close the conversation before the process is told to stop.
const EXIT_GRACE: Duration = Duration::from_secs(5);

pub fn capabilities() -> Capabilities {
    Capabilities {
        steer: false,
        resume: true,
        fork: false,
        images: true,
        plan: true,
        mcp: true,
        // No native "auto": the agent has no reviewer of its own to trust.
        modes: vec![
            PermissionMode::Supervised,
            PermissionMode::AcceptEdits,
            PermissionMode::FullAccess,
        ],
        disabled_modes: vec![DisabledMode {
            mode: PermissionMode::Auto,
            reason: "This agent has no reviewer that approves actions by itself.".to_owned(),
        }],
    }
}

pub async fn start(spec: SessionSpec) -> Result<Session, AgentError> {
    let process = Process::spawn(&spec.launch, &[], &spec.cwd)?;
    let peer = Peer::new(process.outbox(), true);
    let setup = Setup {
        name: program_name(&spec.launch.command),
        root: Root::new(&spec.cwd),
        resume: spec.resume.clone(),
        fork: spec.fork,
        mcp: spec.mcp.clone(),
        wanted: Wanted::new(spec.model.clone(), spec.effort.clone(), spec.plan),
        mode: spec.mode,
    };
    let (commands, inbox) = mpsc::channel(256);
    let (outlet, events) = mpsc::channel(1024);
    let driver = Driver {
        process,
        machine: Machine::new(setup, peer),
        inbox,
        outlet,
    };
    tokio::spawn(driver.run());
    Ok(Session { commands, events })
}

struct Driver {
    process: Process,
    machine: Machine,
    inbox: mpsc::Receiver<AgentCommand>,
    outlet: mpsc::Sender<AgentEvent>,
}

/// Why a session is over.
enum End {
    /// Nobody holds the session any more.
    Dropped,
    Requested,
    Failed(String),
}

impl Driver {
    async fn run(mut self) {
        self.machine.connect();
        let (error, grace) = match self.drive().await {
            // Dropping the process kills it.
            End::Dropped => return,
            End::Requested => (None, EXIT_GRACE),
            // Something went wrong: no time to lose on a process that does not answer.
            End::Failed(error) => (Some(error), Duration::ZERO),
        };
        self.process.shutdown(grace).await;
        self.machine.end(error);
        self.flush().await;
    }

    async fn drive(&mut self) -> End {
        loop {
            if !self.flush().await {
                return End::Dropped;
            }
            if let Some(failure) = self.machine.failure() {
                return End::Failed(failure.message.clone());
            }
            tokio::select! {
                command = self.inbox.recv() => match command {
                    None => return End::Dropped,
                    Some(command) => {
                        let last = matches!(command, AgentCommand::Shutdown);
                        self.machine.command(command);
                        if last {
                            self.flush().await;
                            return End::Requested;
                        }
                    }
                },
                output = self.process.next() => match output {
                    Output::Line(line) => self.machine.frame(&line),
                    Output::Exited(exit) => return End::Failed(exit.describe()),
                },
                () = wait_until(self.machine.deadline()) => self.machine.expire(),
            }
        }
    }

    /// Returns whether somebody still listens.
    async fn flush(&mut self) -> bool {
        for event in self.machine.take() {
            if self.outlet.send(event).await.is_err() {
                return false;
            }
        }
        true
    }
}

/// What to call the agent until it says its own name: the file name of its command.
pub(crate) fn program_name(command: &str) -> String {
    std::path::Path::new(command).file_name().map_or_else(
        || command.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

async fn wait_until(deadline: Option<StdInstant>) {
    match deadline {
        Some(deadline) => sleep_until(Instant::from_std(deadline)).await,
        None => std::future::pending().await,
    }
}

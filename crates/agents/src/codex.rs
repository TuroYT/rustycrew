//! Codex, driven through `codex app-server`: JSON-RPC over stdio, one message per line.
//!
//! One long-lived process per session. [`machine`] holds the conversation, this file
//! the process: launching it, moving messages and ending it.
//!
//! A turn that started always ends with `TurnEnded`, before `Exited` when the process
//! dies.

pub(crate) mod history;
mod items;
mod machine;
mod patch;
mod text;
mod usage;

use crate::{
    process::{Output, Process},
    rpc::{CallError, Peer},
    *,
};
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use machine::{Config, Machine, Out, Start, TOKEN_VAR, Tag};
use serde_json::Value;
use std::time::Duration;
use tokio::time::{Instant, sleep_until};

/// Starting may include connecting to the user's own MCP servers.
const START_LIMIT: Duration = Duration::from_secs(60);
/// Time to save the conversation before being told to stop.
const EXIT_GRACE: Duration = Duration::from_secs(5);

pub fn capabilities() -> Capabilities {
    Capabilities {
        steer: true,
        resume: true,
        fork: true,
        images: true,
        // Codex has no mode where it plans and waits for approval.
        plan: false,
        mcp: true,
        stop_tasks: false,
        // Codex asks about every patch unless it is told never to ask: letting edits
        // through while commands wait has no setting.
        modes: vec![
            PermissionMode::Supervised,
            PermissionMode::Auto,
            PermissionMode::FullAccess,
        ],
        disabled_modes: vec![DisabledMode {
            mode: PermissionMode::AcceptEdits,
            reason: "Codex cannot accept edits and still ask before other actions.".to_owned(),
        }],
    }
}

pub async fn start(spec: SessionSpec) -> Result<Session, AgentError> {
    let process = launch(&spec)?;
    let config = Config::new(
        spec.model.clone(),
        spec.effort.clone(),
        spec.tuning.service_tier.clone(),
        spec.mode,
    );
    let begin = Start {
        resume: spec.resume.clone(),
        fork: spec.fork,
        mcp: spec.mcp.as_ref().map(|mcp| mcp.url.clone()),
        tools: spec.tools.clone(),
    };
    let (commands, inbox) = mpsc::channel(256);
    let (outlet, events) = mpsc::channel(1024);
    let mut machine = Machine::new(&spec.cwd, config, begin);
    for warning in spec.tools.warnings {
        machine.warn(warning);
    }
    let driver = Driver {
        peer: Peer::new(process.outbox(), false),
        machine,
        calls: FuturesUnordered::new(),
        command: spec.launch.command,
        process,
        inbox,
        outlet,
    };
    tokio::spawn(driver.run());
    Ok(Session { commands, events })
}

fn launch(spec: &SessionSpec) -> Result<Process, AgentError> {
    let mut launch = spec.launch.clone();
    if let Some(mcp) = &spec.mcp {
        // Other users can read command lines: the token stays in the environment.
        launch.env.insert(TOKEN_VAR.to_owned(), mcp.bearer.clone());
    }
    Process::spawn(&launch, &["app-server".to_owned()], &spec.cwd)
}

type Call = BoxFuture<'static, (Tag, Result<Value, CallError>)>;

struct Driver {
    process: Process,
    peer: Peer,
    machine: Machine,
    /// Requests sent and not answered yet.
    calls: FuturesUnordered<Call>,
    command: String,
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
        let error = match self.drive().await {
            // Dropping the process kills it.
            End::Dropped => return,
            End::Requested => None,
            End::Failed(error) => Some(error),
        };
        self.peer.close();
        self.process.shutdown(EXIT_GRACE).await;
        self.machine.end(error);
        self.flush().await;
    }

    async fn drive(&mut self) -> End {
        let deadline = Instant::now() + START_LIMIT;
        loop {
            if !self.flush().await {
                return End::Dropped;
            }
            if let Some(error) = self.machine.fatal() {
                return End::Failed(error.to_owned());
            }
            // Answers go first: a line that follows an answer may depend on it.
            tokio::select! {
                biased;
                Some((tag, answer)) = self.calls.next() => self.machine.answered(tag, answer),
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
                    Output::Line(line) => self.line(&line),
                    Output::Exited(exit) => return End::Failed(exit.describe()),
                },
                () = sleep_until(deadline), if !self.machine.is_ready() => {
                    let limit = START_LIMIT.as_secs();
                    return End::Failed(format!(
                        "{} did not start within {limit} seconds. Is it Codex?",
                        self.command
                    ));
                }
            }
        }
    }

    fn line(&mut self, line: &str) {
        if let Some(incoming) = self.peer.receive(line) {
            self.machine.incoming(incoming);
        }
    }

    /// Returns whether somebody still listens.
    async fn flush(&mut self) -> bool {
        let effects = self.machine.take();
        for out in effects.out {
            match out {
                Out::Call {
                    tag,
                    method,
                    params,
                } => {
                    let answer = self.peer.request(method, params);
                    self.calls
                        .push(Box::pin(async move { (tag, answer.await) }));
                }
                Out::Reply { id, answer } => self.peer.respond(&id, answer),
                Out::Note { method, params } => self.peer.notify(method, params),
            }
        }
        for event in effects.events {
            if self.outlet.send(event).await.is_err() {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_only_what_works() {
        let capabilities = capabilities();
        assert!(capabilities.steer && capabilities.resume && capabilities.fork);
        assert!(!capabilities.plan);
        assert!(!capabilities.modes.contains(&PermissionMode::AcceptEdits));
        assert_eq!(capabilities.modes.len(), 3);
    }
}

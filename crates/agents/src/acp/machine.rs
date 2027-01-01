//! The state of one Agent Client Protocol conversation, without any process.
//!
//! Lines and commands go in. Frames go out through the [`Peer`] given at creation,
//! events come out of [`Machine::take`]. Answers to requests are collected after every
//! line, in the order the agent wrote them, so a late answer never overtakes an update.

mod turn;
mod updates;

use crate::{
    acp::{
        agent::{AUTH_REQUIRED, Agent, RESOURCE_NOT_FOUND},
        settings::{Change, Initial, Kind, Settings, Source, Wanted},
        workspace::Root,
    },
    rpc::{CallError, Incoming, Peer, RpcError},
    text::cut,
    *,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    pin::{Pin, pin},
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};
use tokio::task::unconstrained;
use turn::{Ask, Turn};
use updates::{Retry, ToolRow};

/// Starting may include connecting to the user's own MCP servers and reopening a long
/// conversation.
const START_LIMIT: Duration = Duration::from_secs(60);
/// Less than the server waits before it kills the process itself.
const CANCEL_GRACE: Duration = Duration::from_secs(5);
const MESSAGE_CHARS: usize = 300;
/// The name RustyCrew gives MCP servers it offers.
const MCP_NAME: &str = "rustycrew";

/// What the agent was started for.
pub(super) struct Setup {
    /// What to call the agent when it does not say.
    pub name: String,
    pub root: Root,
    pub resume: Option<String>,
    /// With `resume`: the conversation should be branched, which this protocol cannot do.
    pub fork: bool,
    pub mcp: Option<McpEndpoint>,
    pub tools: Tooling,
    pub wanted: Wanted,
    pub mode: PermissionMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    New,
    Load,
    Resume,
}

/// A request waiting for its answer.
enum Call {
    Initialize,
    Open(Open),
    Setting(Change),
    Prompt { turn: u64 },
    Close,
}

type Answer = Pin<Box<dyn Future<Output = Result<Value, CallError>> + Send>>;

struct Pending {
    call: Call,
    answer: Answer,
}

pub(super) struct Machine {
    peer: Peer,
    calls: Vec<Pending>,
    events: Vec<AgentEvent>,
    name: String,
    root: Root,
    resume: Option<String>,
    fork: bool,
    mcp: Option<McpEndpoint>,
    tooling: Tooling,
    wanted: Wanted,
    mode: PermissionMode,
    /// Nothing may change until a person approved a plan, whatever the mode.
    planning: bool,
    /// Values asked for already, which are not asked for again.
    tried: Vec<(Kind, String)>,
    agent: Option<Agent>,
    session: Option<String>,
    /// The agent replays the conversation before it answers: that is not news.
    loading: bool,
    settings: Settings,
    initial: Option<Initial>,
    models_sent: Option<(Vec<ModelInfo>, Option<String>)>,
    commands_sent: Option<Vec<SlashCommand>>,
    context_sent: Option<ContextUsage>,
    held: VecDeque<Prompt>,
    turn: Option<Turn>,
    turns: u64,
    asks: Vec<Ask>,
    asked: u64,
    notices: u64,
    /// Text rows, tool rows: for keys that never repeat.
    rows: u64,
    text: Option<updates::TextRow>,
    /// The turn whose task list has a row.
    todo: Option<u64>,
    /// The last plan the agent sent.
    steps: Vec<PlanStep>,
    tools: HashMap<String, ToolRow>,
    retry: Option<Retry>,
    failure: Option<Failure>,
    start_by: Option<Instant>,
    /// The process ended or is ending: nothing new starts.
    over: bool,
}

impl Machine {
    pub fn new(setup: Setup, peer: Peer) -> Self {
        Self {
            peer,
            calls: Vec::new(),
            events: Vec::new(),
            name: setup.name,
            root: setup.root,
            resume: setup.resume,
            fork: setup.fork,
            mcp: setup.mcp,
            tooling: setup.tools,
            planning: setup.wanted.plan,
            wanted: setup.wanted,
            mode: setup.mode,
            tried: Vec::new(),
            agent: None,
            session: None,
            loading: false,
            settings: Settings::default(),
            initial: None,
            models_sent: None,
            commands_sent: None,
            context_sent: None,
            held: VecDeque::new(),
            turn: None,
            turns: 0,
            asks: Vec::new(),
            asked: 0,
            notices: 0,
            rows: 0,
            text: None,
            todo: None,
            steps: Vec::new(),
            tools: HashMap::new(),
            retry: None,
            failure: None,
            start_by: None,
            over: false,
        }
    }

    /// What to publish since the last call.
    pub fn take(&mut self) -> Vec<AgentEvent> {
        std::mem::take(&mut self.events)
    }

    /// Why the session cannot go on, if it cannot.
    pub fn failure(&self) -> Option<&Failure> {
        self.failure.as_ref()
    }

    pub fn agent(&self) -> Option<&Agent> {
        self.agent.as_ref()
    }

    /// A session exists and nothing else has to happen before the first prompt.
    pub fn is_ready(&self) -> bool {
        self.session.is_some() && !self.loading && !self.config_busy()
    }

    pub fn models(&self) -> Option<(Vec<ModelInfo>, Option<String>)> {
        self.settings.models()
    }

    pub fn commands(&self) -> Option<&[SlashCommand]> {
        self.commands_sent.as_deref()
    }

    /// Greets a new process.
    pub fn connect(&mut self) {
        self.start_by = Some(Instant::now() + START_LIMIT);
        self.call(
            Call::Initialize,
            "initialize",
            json!({
                "protocolVersion": 1,
                // Agents run their own tools and terminals and report what they did.
                "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
                "clientInfo": { "name": "rustycrew", "version": env!("CARGO_PKG_VERSION") },
            }),
        );
    }

    /// The next time something happens without a line arriving.
    pub fn deadline(&self) -> Option<Instant> {
        let cancel = self.turn.as_ref().and_then(|turn| turn.cancel_by);
        [self.start_by, cancel].into_iter().flatten().min()
    }

    /// Called when [`Machine::deadline`] has passed.
    pub fn expire(&mut self) {
        let now = Instant::now();
        let name = self.name();
        if self.start_by.is_some_and(|by| by <= now) {
            self.start_by = None;
            let seconds = START_LIMIT.as_secs();
            self.fail(Failure::from(format!(
                "{name} did not start within {seconds} seconds. Is it an Agent Client Protocol agent?"
            )));
        }
        if let Some(turn) = self
            .turn
            .as_mut()
            .filter(|turn| turn.cancel_by.is_some_and(|by| by <= now))
        {
            turn.cancel_by = None;
            self.fail(Failure::from(format!(
                "{name} did not stop when asked, so it was ended"
            )));
        }
    }

    pub fn command(&mut self, command: AgentCommand) {
        match command {
            AgentCommand::Prompt(prompt) => {
                self.held.push_back(prompt);
                if self.wanted.plan && !self.config_busy() {
                    // The agent may have refused its planning mode, or left it, since.
                    self.tried.retain(|(kind, _)| *kind != Kind::Mode);
                }
                self.settle_settings();
            }
            AgentCommand::Interrupt => self.interrupt(),
            AgentCommand::Respond { request_id, answer } => self.respond(&request_id, &answer),
            // The protocol has no such request: see `Capabilities::stop_tasks`.
            AgentCommand::StopTask { .. } => {}
            AgentCommand::Configure {
                model,
                effort,
                mode,
                plan,
                ..
            } => self.configure(Wanted::new(model, effort, plan), mode),
            // Ending the process is the caller's work.
            AgentCommand::Shutdown => self.farewell(),
        }
    }

    /// Handles one line of the agent's output.
    pub fn frame(&mut self, line: &str) {
        match self.peer.receive(line) {
            Some(Incoming::Request { id, method, params }) => {
                self.incoming(&id, &method, &params);
            }
            Some(Incoming::Notification { method, params }) if method == "session/update" => {
                self.session_update(&params);
            }
            Some(Incoming::Notification { .. }) | None => {}
        }
        self.settle();
    }

    /// Settles everything after the process ended. `error` is `None` when that was asked for.
    pub fn end(&mut self, error: Option<String>) {
        self.over = true;
        self.peer.close();
        self.settle();
        let error = error.map(|error| self.failure.clone().unwrap_or_else(|| error.into()));
        let cancelled = self.turn.as_ref().is_some_and(|turn| turn.cancelled);
        let (status, told) = if cancelled || error.is_none() {
            (TurnStatus::Interrupted, None)
        } else {
            (TurnStatus::Failed, error.clone())
        };
        if self.turn.is_some() {
            self.finish_turn(status, told.clone(), None);
        }
        for _ in std::mem::take(&mut self.held) {
            self.ended(status, told.clone(), None);
        }
        let error = error.map(|failure| failure.message);
        self.emit(AgentEvent::Exited { error });
    }

    /// Asks the agent to wind down before its process is ended.
    pub fn farewell(&mut self) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.agent.as_ref().is_some_and(|agent| agent.close) {
            self.call(
                Call::Close,
                "session/close",
                json!({ "sessionId": session }),
            );
        } else if self.turn.is_some() {
            self.peer
                .notify("session/cancel", json!({ "sessionId": session }));
        }
    }

    /// For what only GitHub Copilot does. It calls itself "Copilot".
    fn is_copilot(&self) -> bool {
        let says = |name: &str| name.to_ascii_lowercase().contains("copilot");
        says(&self.name) || self.agent.as_ref().is_some_and(|agent| says(&agent.name))
    }

    fn name(&self) -> String {
        match &self.agent {
            Some(agent) => agent.name.clone(),
            None => self.name.clone(),
        }
    }

    fn emit(&mut self, event: AgentEvent) {
        self.events.push(event);
    }

    fn fail(&mut self, failure: Failure) {
        if self.failure.is_none() {
            self.failure = Some(failure);
        }
    }

    fn notice(&mut self, level: NoticeLevel, text: impl Into<String>) {
        self.notices += 1;
        let key = format!("notice:{}", self.notices);
        let body = ItemBody::Notice {
            level,
            text: text.into(),
        };
        self.emit(AgentEvent::Item {
            key,
            parent: None,
            body,
        });
    }

    fn call(&mut self, call: Call, method: &str, params: Value) {
        let answer = Box::pin(self.peer.request(method, params));
        self.calls.push(Pending { call, answer });
    }

    fn config_busy(&self) -> bool {
        self.calls
            .iter()
            .any(|pending| matches!(pending.call, Call::Setting(_)))
    }

    /// Handles the answers that arrived, oldest request first.
    fn settle(&mut self) {
        let mut waiting = Vec::new();
        let mut arrived = Vec::new();
        for mut pending in std::mem::take(&mut self.calls) {
            match poll_now(&mut pending.answer) {
                Some(result) => arrived.push((pending.call, result)),
                None => waiting.push(pending),
            }
        }
        self.calls = waiting;
        for (call, result) in arrived {
            self.answered(call, result);
        }
    }

    fn answered(&mut self, call: Call, result: Result<Value, CallError>) {
        let result = match result {
            Ok(value) => Ok(value),
            Err(CallError::Rpc(error)) => Err(error),
            // The process ended: its exit is reported on its own.
            Err(CallError::Closed) => return,
        };
        match call {
            Call::Initialize => self.initialized(result),
            Call::Open(how) => self.opened(how, result),
            Call::Setting(change) => self.changed(&change, result),
            Call::Prompt { turn } => self.prompted(turn, result),
            Call::Close => {}
        }
    }

    fn incoming(&mut self, id: &Value, method: &str, params: &Value) {
        match method {
            "session/request_permission" => self.permission(id, params),
            // Files and terminals are the agent's own business: none were offered.
            _ => self
                .peer
                .respond(id, Err(RpcError::method_not_found(method))),
        }
    }
}

/// What an agent whose message is only "Internal error" has to say.
fn details(error: &RpcError) -> Option<&str> {
    let details = error.data.as_ref()?["details"].as_str()?;
    (!details.trim().is_empty()).then_some(details)
}

/// Whether the agent has no session with the id it was asked for. The protocol has a code for a
/// missing resource, but OpenCode and Gemini CLI only say it in words.
fn is_missing(error: &RpcError) -> bool {
    const WORDS: [&str; 3] = [
        "session not found",
        "invalid session identifier",
        "no previous sessions found",
    ];
    let says = |text: &str| {
        let text = text.to_ascii_lowercase();
        WORDS.iter().any(|words| text.contains(words))
    };
    error.code == RESOURCE_NOT_FOUND || says(&error.message) || details(error).is_some_and(says)
}

/// Opening a session.
impl Machine {
    fn initialized(&mut self, result: Result<Value, RpcError>) {
        let reply = result.map_err(|error| {
            format!(
                "{} could not start: {}",
                self.name,
                cut(&error.message, MESSAGE_CHARS)
            )
        });
        match reply.and_then(|reply| Agent::parse(&reply, &self.name)) {
            Ok(agent) => {
                self.agent = Some(agent);
                self.open_session();
            }
            Err(error) => self.fail(error.into()),
        }
    }

    fn open_session(&mut self) {
        let (load, resume, http) = self.agent.as_ref().map_or((false, false, false), |agent| {
            (agent.load, agent.resume, agent.http)
        });
        if self.mcp.is_some() && !http {
            let name = self.name();
            self.notice(
                NoticeLevel::Info,
                format!(
                    "{name} cannot load RustyCrew's tools: it does not take MCP servers over HTTP."
                ),
            );
        }
        let left_out = self.tooling.acp_servers(http).1.join(", ");
        if !left_out.is_empty() {
            let name = self.name();
            self.notice(
                NoticeLevel::Warning,
                format!(
                    "{name} does not take MCP servers over HTTP. It starts without {left_out}."
                ),
            );
        }
        match self.resume.clone() {
            Some(_) if self.fork => {
                let name = self.name();
                self.fail(format!("{name} cannot branch a conversation").into());
            }
            Some(id) if resume => self.open(Open::Resume, Some(&id)),
            Some(id) if load => {
                self.loading = true;
                self.open(Open::Load, Some(&id));
            }
            Some(_) => {
                let name = self.name();
                // Not in a later try either.
                self.emit(AgentEvent::ConversationLost);
                self.fail(format!("{name} cannot reopen earlier conversations").into());
            }
            None => self.open(Open::New, None),
        }
    }

    fn open(&mut self, how: Open, session: Option<&str>) {
        let method = match how {
            Open::New => "session/new",
            Open::Load => "session/load",
            Open::Resume => "session/resume",
        };
        let mut params = json!({
            "cwd": self.root.agent_path(),
            "mcpServers": self.mcp_servers(),
        });
        if let Some(session) = session {
            params["sessionId"] = session.into();
        }
        self.call(Call::Open(how), method, params);
    }

    /// The servers of the settings and RustyCrew's own tools, when the agent can reach them.
    /// Tokens travel in the message only: they are never logged.
    fn mcp_servers(&self) -> Vec<Value> {
        let http = self.agent.as_ref().is_some_and(|agent| agent.http);
        let (mut servers, _) = self.tooling.acp_servers(http);
        if let Some(mcp) = self.mcp.as_ref().filter(|_| http) {
            servers.push(json!({
                "type": "http",
                "name": MCP_NAME,
                "url": mcp.url,
                "headers": [{ "name": "Authorization", "value": format!("Bearer {}", mcp.bearer) }],
            }));
        }
        servers
    }

    fn opened(&mut self, how: Open, result: Result<Value, RpcError>) {
        self.loading = false;
        match result {
            Ok(reply) => {
                let session = match how {
                    Open::New => reply["sessionId"].as_str().map(str::to_owned),
                    Open::Load | Open::Resume => self.resume.clone(),
                };
                match session {
                    Some(session) => self.begin_session(session, &reply),
                    None => {
                        let name = self.name();
                        self.fail(Failure::from(format!(
                            "{name} did not say which session it opened"
                        )));
                    }
                }
            }
            Err(error) if error.code == AUTH_REQUIRED => {
                let hint = self
                    .agent
                    .as_ref()
                    .map(|agent| agent.sign_in_hint(&error.message));
                let hint = hint.unwrap_or_else(|| cut(&error.message, MESSAGE_CHARS).to_owned());
                self.fail(Failure::new(FailureClass::Auth, hint));
            }
            Err(error) if how == Open::New => {
                let name = self.name();
                let why = cut(&error.message, MESSAGE_CHARS);
                self.fail(Failure::from(format!(
                    "{name} could not start a session: {why}"
                )));
            }
            Err(error) => {
                // Gone, or never saved: whoever asked starts a new one that is told what was
                // said. Anything else may work the next time.
                self.emit(if is_missing(&error) {
                    AgentEvent::ConversationLost
                } else {
                    // Every agent has its own words.
                    AgentEvent::ConversationRefused
                });
                let name = self.name();
                let why = cut(details(&error).unwrap_or(&error.message), MESSAGE_CHARS);
                self.fail(Failure::from(format!(
                    "{name} could not reopen the earlier conversation: {why}"
                )));
            }
        }
    }

    fn begin_session(&mut self, session: String, reply: &Value) {
        self.start_by = None;
        self.settings = Settings::from_session(reply);
        // `session/new` names a default of its own, not the model Copilot is set to.
        self.settings.confirm_model = self.is_copilot();
        if self.initial.is_none() {
            self.initial = Some(self.settings.initial());
        }
        self.session = Some(session.clone());
        self.emit(AgentEvent::SessionReady { native_id: session });
        self.emit_models();
        self.settle_settings();
    }
}

/// The model, effort and mode.
impl Machine {
    fn configure(&mut self, wanted: Wanted, mode: PermissionMode) {
        self.mode = mode;
        self.planning = wanted.plan;
        if wanted != self.wanted {
            self.wanted = wanted;
            self.tried.clear();
        }
        self.settle_settings();
    }

    /// Makes the next change that is due, or lets prompts through when there is none.
    fn settle_settings(&mut self) {
        if self.over
            || self.failure.is_some()
            || self.session.is_none()
            || self.loading
            || self.turn.is_some()
            || self.config_busy()
        {
            return;
        }
        let initial = self.initial.clone().unwrap_or_default();
        let mut notes = Vec::new();
        let change = self
            .settings
            .next_change(&self.wanted, &initial, &mut self.tried, &mut notes);
        for note in notes {
            self.notice(NoticeLevel::Warning, note);
        }
        match change {
            Some(change) => self.send_change(change),
            None => {
                self.emit_models();
                self.release_prompts();
            }
        }
    }

    fn send_change(&mut self, change: Change) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let (method, params) = match &change.source {
            Source::Option(id) => (
                "session/set_config_option",
                json!({ "sessionId": session, "configId": id, "value": change.value }),
            ),
            Source::Legacy { method, field } => (
                *method,
                json!({ "sessionId": session, *field: change.value }),
            ),
        };
        self.call(Call::Setting(change), method, params);
    }

    fn changed(&mut self, change: &Change, result: Result<Value, RpcError>) {
        match result {
            Ok(reply) => {
                if !self.settings.replace_options(&reply["configOptions"]) {
                    self.settings.set_current(change.kind, &change.value);
                }
            }
            Err(error) => {
                let name = self.name();
                let (what, value) = (change.kind.what(), cut(&change.value, MESSAGE_CHARS));
                let why = cut(&error.message, MESSAGE_CHARS);
                self.notice(
                    NoticeLevel::Warning,
                    format!("{name} did not accept the {what} {value}: {why}"),
                );
            }
        }
        self.emit_models();
        self.settle_settings();
    }

    fn emit_models(&mut self) {
        let Some(models) = self.settings.models() else {
            return;
        };
        if self.models_sent.as_ref() != Some(&models) {
            self.models_sent = Some(models.clone());
            let (models, current) = models;
            self.emit(AgentEvent::Models { models, current });
        }
    }

    /// The model in use, for turns to report.
    fn current_model(&self) -> Option<String> {
        self.settings.models().and_then(|(_, current)| current)
    }
}

/// Nobody is woken later, so an answer that is there has to be seen now: also when Tokio wants
/// the task to give way, which its channels otherwise tell with "not yet".
fn poll_now<T>(answer: &mut Pin<Box<dyn Future<Output = T> + Send>>) -> Option<T> {
    match pin!(unconstrained(answer)).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}

#[cfg(test)]
mod tests;

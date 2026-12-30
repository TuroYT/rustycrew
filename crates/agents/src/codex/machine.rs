//! The state of one Codex conversation, without any I/O.
//!
//! Commands, answers and lines go in, events and messages come out of
//! [`Machine::take`]. The driver around it only moves bytes.

mod agents;

use super::{
    items::{self, MAX_OUTPUT, Shape},
    patch,
    usage::{self, Meter},
};
use crate::{
    changes::Root,
    now,
    probe::codex_model,
    rpc::{CallError, Incoming, RpcError},
    text::{cut, one_line},
    *,
};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Pages of models read at most: a server that never stops paging is not served.
const MAX_MODEL_PAGES: u32 = 20;
const MCP_NAME: &str = "rustycrew";
/// Name of the variable that holds the bearer token of RustyCrew's MCP server.
pub(super) const TOKEN_VAR: &str = "RUSTYCREW_MCP_TOKEN";
const NOTICE_CHARS: usize = 600;

/// The settings a turn runs with.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Config {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<String>,
    pub mode: PermissionMode,
}

impl Config {
    pub fn new(
        model: Option<String>,
        effort: Option<String>,
        service_tier: Option<String>,
        mode: PermissionMode,
    ) -> Self {
        let chosen = |value: Option<String>| value.filter(|value| !value.is_empty());
        Self {
            model: chosen(model),
            effort: chosen(effort),
            service_tier: chosen(service_tier),
            mode,
        }
    }
}

/// How the thread starts, apart from its settings.
#[derive(Clone, Debug, Default)]
pub(super) struct Start {
    pub resume: Option<String>,
    pub fork: bool,
    /// Address of RustyCrew's MCP server.
    pub mcp: Option<String>,
}

/// Codex's words for a permission mode.
struct Policy {
    approval: &'static str,
    reviewer: &'static str,
    /// For a thread.
    sandbox: &'static str,
    /// For a turn.
    sandbox_type: &'static str,
}

/// Codex asks about patches unless it is told never to, so a mode that only lets edits
/// through has no equivalent: it is not offered.
fn policy(mode: PermissionMode) -> Policy {
    match mode {
        PermissionMode::Supervised | PermissionMode::AcceptEdits | PermissionMode::Unknown => {
            Policy {
                approval: "untrusted",
                reviewer: "user",
                sandbox: "workspace-write",
                sandbox_type: "workspaceWrite",
            }
        }
        PermissionMode::Auto => Policy {
            approval: "on-request",
            reviewer: "auto_review",
            sandbox: "workspace-write",
            sandbox_type: "workspaceWrite",
        },
        PermissionMode::FullAccess => Policy {
            approval: "never",
            reviewer: "user",
            sandbox: "danger-full-access",
            sandbox_type: "dangerFullAccess",
        },
    }
}

/// What a request in flight is for.
#[derive(Debug)]
pub(super) enum Tag {
    Initialize,
    Account,
    Models(u32),
    /// The configuration of the user.
    Usual,
    Limits,
    Thread,
    StartTurn,
    /// The message steers the turn with this number. It comes back if that fails.
    Steer(Prompt, u64),
    Interrupt,
    /// What the user said when refusing something.
    Feedback,
}

/// What to send, in order.
#[derive(Debug)]
pub(super) enum Out {
    Call {
        tag: Tag,
        method: &'static str,
        params: Value,
    },
    Reply {
        id: Value,
        answer: Result<Value, RpcError>,
    },
    Note {
        method: &'static str,
        params: Value,
    },
}

#[derive(Debug, Default)]
pub(super) struct Effects {
    pub events: Vec<AgentEvent>,
    pub out: Vec<Out>,
}

/// What the running conversation is set to, as far as Codex was told.
#[derive(Debug, Default)]
struct Applied {
    mode: Option<PermissionMode>,
    model: Option<String>,
    effort: Option<String>,
    service_tier: Option<String>,
}

/// What the conversation was created with.
#[derive(Debug, Default)]
struct Base {
    model: Option<String>,
    effort: Option<String>,
}

#[derive(Debug)]
struct Entry {
    info: ModelInfo,
    default_effort: Option<String>,
    /// What Codex runs when its configuration names no model.
    is_default: bool,
}

#[derive(Debug)]
enum Catalog {
    Loading,
    Ready,
}

#[derive(Debug, Default)]
struct Turn {
    /// `turn/start` was sent, or Codex started by itself. False while prompts are held.
    sent: bool,
    id: Option<String>,
    interrupting: bool,
    interrupt_sent: bool,
    /// Messages that came with the first one, before the turn was sent.
    joined: usize,
    /// Messages sent into the turn that Codex has yet to repeat, which is when it reads them.
    steers: Vec<String>,
    usage: Option<TokenUsage>,
    model: Option<String>,
    error: Option<Failure>,
}

#[derive(Debug)]
struct TextRow {
    thought: bool,
    text: String,
    /// The row exists for the client: nothing is shown before there is text.
    shown: bool,
}

#[derive(Debug)]
enum Row {
    Text(TextRow),
    Tool(Box<ToolCall>),
    /// The conversation is being summarised. Holds the tokens it had.
    Compacting(Option<u64>),
}

/// What answering a request means.
#[derive(Debug)]
enum AskKind {
    /// Allow or refuse.
    Decision {
        session: bool,
    },
    /// Codex's own description of what it wants, handed back when granted.
    Permissions(Value),
    Questions(Vec<String>),
    /// An MCP server asks to run one of its tools. `persist` tells that Codex can
    /// remember an approval for the rest of the conversation.
    ToolCall {
        persist: bool,
    },
}

#[derive(Debug)]
struct Ask {
    /// As Codex sent it.
    id: Value,
    kind: AskKind,
}

#[derive(Debug)]
pub(super) struct Machine {
    root: Root,
    cwd: String,
    config: Config,
    start: Start,
    thread: Option<String>,
    base: Base,
    /// The model that the user's configuration names, once Codex told it: `Some(None)` if none.
    usual: Option<Option<String>>,
    applied: Applied,
    catalog: Vec<Entry>,
    models: Catalog,
    models_sent: bool,
    turn: Option<Turn>,
    turns: u64,
    held: Vec<Prompt>,
    /// Turns that did not complete. Whoever sent messages into them has them back.
    given_back: BTreeSet<u64>,
    /// The mode the conversation was asked to start with.
    asked_mode: PermissionMode,
    /// The conversation was not opened with the usual model, as far as is known.
    may_differ: bool,
    /// Keyed by `turn id/item id`.
    rows: BTreeMap<String, Row>,
    /// Agents that Codex started, by their conversation.
    children: BTreeMap<String, agents::Child>,
    asks: BTreeMap<String, Ask>,
    meter: Meter,
    fatal: Option<String>,
    closed: bool,
    notices: u64,
    effects: Effects,
}

impl Machine {
    pub fn new(cwd: &Path, config: Config, start: Start) -> Self {
        Self {
            root: Root::new(cwd),
            cwd: cwd.to_string_lossy().into_owned(),
            asked_mode: config.mode,
            may_differ: false,
            config,
            start,
            thread: None,
            base: Base::default(),
            usual: None,
            applied: Applied::default(),
            catalog: Vec::new(),
            models: Catalog::Loading,
            models_sent: false,
            turn: None,
            turns: 0,
            held: Vec::new(),
            given_back: BTreeSet::new(),
            rows: BTreeMap::new(),
            children: BTreeMap::new(),
            asks: BTreeMap::new(),
            meter: Meter::default(),
            fatal: None,
            closed: false,
            notices: 0,
            effects: Effects::default(),
        }
    }

    /// What to send and publish since the last call.
    pub fn take(&mut self) -> Effects {
        std::mem::take(&mut self.effects)
    }

    /// Why the session cannot go on, when Codex made that clear.
    pub fn fatal(&self) -> Option<&str> {
        self.fatal.as_deref()
    }

    /// The conversation is open: prompts go through.
    pub fn is_ready(&self) -> bool {
        self.thread.is_some()
    }

    /// Greets the process.
    pub fn connect(&mut self) {
        let params = json!({
            "clientInfo": {
                "name": MCP_NAME,
                "title": PRODUCT,
                "version": env!("CARGO_PKG_VERSION"),
            },
            // Questions to the user are part of the experimental interface.
            "capabilities": { "experimentalApi": true },
        });
        self.call(Tag::Initialize, "initialize", params);
    }

    /// Settles everything after the process ended. `error` is `None` when that was asked for.
    pub fn end(&mut self, error: Option<String>) {
        self.closed = true;
        let error = error.map(|error| self.fatal.take().unwrap_or(error));
        if let Some(turn) = &self.turn {
            let interrupted = turn.interrupting || error.is_none();
            let status = if interrupted {
                TurnStatus::Interrupted
            } else {
                TurnStatus::Failed
            };
            let error = error.clone().filter(|_| !interrupted);
            self.finish_turn(status, error.map(Failure::from));
        }
        self.emit(AgentEvent::Exited { error });
    }

    fn emit(&mut self, event: AgentEvent) {
        self.effects.events.push(event);
    }

    fn item(&mut self, key: &str, body: ItemBody) {
        self.emit(AgentEvent::Item {
            key: key.to_owned(),
            parent: None,
            body,
        });
    }

    fn notice(&mut self, level: NoticeLevel, text: impl Into<String>) {
        self.notices += 1;
        let key = format!("notice:{}", self.notices);
        self.item(
            &key,
            ItemBody::Notice {
                level,
                text: text.into(),
            },
        );
    }

    fn call(&mut self, tag: Tag, method: &'static str, params: Value) {
        self.effects.out.push(Out::Call {
            tag,
            method,
            params,
        });
    }

    fn reply(&mut self, id: Value, answer: Result<Value, RpcError>) {
        self.effects.out.push(Out::Reply { id, answer });
    }

    fn fail(&mut self, error: impl Into<String>) {
        self.fatal.get_or_insert_with(|| error.into());
    }
}

/// Commands.
impl Machine {
    pub fn command(&mut self, command: AgentCommand) {
        match command {
            AgentCommand::Prompt(prompt) => self.prompt(prompt),
            AgentCommand::Interrupt => self.interrupt(),
            AgentCommand::Respond { request_id, answer } => self.respond(&request_id, answer),
            // Codex has no such request: see `Capabilities::stop_tasks`.
            AgentCommand::StopTask { .. } => {}
            AgentCommand::Configure {
                model,
                effort,
                tuning,
                mode,
                ..
            } => self.config = Config::new(model, effort, tuning.service_tier, mode),
            // Ending the process is the driver's work.
            AgentCommand::Shutdown => {
                if self.turn.as_ref().is_some_and(|turn| turn.sent) {
                    self.interrupt();
                }
            }
        }
    }

    fn prompt(&mut self, prompt: Prompt) {
        if self.turn.is_none() {
            self.start_turn(false);
        }
        self.held.push(prompt);
        self.release_prompts();
    }

    fn start_turn(&mut self, sent: bool) {
        self.turns += 1;
        self.turn = Some(Turn {
            sent,
            ..Turn::default()
        });
    }

    /// Prompts go out as a turn, or steer the one that runs. They wait until there is a
    /// conversation, and until Codex told the id of the turn.
    fn release_prompts(&mut self) {
        let (Some(turn), Some(thread)) = (&mut self.turn, self.thread.clone()) else {
            return;
        };
        if self.held.is_empty() || turn.interrupting {
            return;
        }
        if !turn.sent {
            turn.sent = true;
            let prompts = std::mem::take(&mut self.held);
            turn.joined = prompts.len().saturating_sub(1);
            self.begin(&thread, &prompts);
        } else if let Some(id) = turn.id.clone() {
            let prompts = std::mem::take(&mut self.held);
            let texts = prompts.iter().map(|prompt| prompt.text.clone());
            turn.steers.extend(texts);
            for prompt in prompts {
                self.steer(&thread, &id, prompt);
            }
        }
    }

    fn begin(&mut self, thread: &str, prompts: &[Prompt]) {
        let mut params = json!({
            "threadId": thread,
            "input": prompts.iter().flat_map(input).collect::<Vec<_>>(),
            "summary": "auto",
        });
        for (name, value) in self.overrides() {
            params[name] = value;
        }
        self.call(Tag::StartTurn, "turn/start", params);
    }

    fn steer(&mut self, thread: &str, turn: &str, prompt: Prompt) {
        let params = json!({
            "threadId": thread,
            "input": input(&prompt),
            "expectedTurnId": turn,
        });
        self.call(Tag::Steer(prompt, self.turns), "turn/steer", params);
    }

    /// Settings that differ from the last turn's. Codex keeps them, so they are only
    /// sent when they change: a mode sent every time would also replace what the
    /// user's own configuration says about the sandbox.
    fn overrides(&mut self) -> Map<String, Value> {
        let mut over = Map::new();
        if self.applied.mode != Some(self.config.mode) {
            let policy = policy(self.config.mode);
            over.insert("approvalPolicy".into(), policy.approval.into());
            over.insert("approvalsReviewer".into(), policy.reviewer.into());
            over.insert(
                "sandboxPolicy".into(),
                json!({ "type": policy.sandbox_type }),
            );
            self.applied.mode = Some(self.config.mode);
        }
        let model = self
            .config
            .model
            .clone()
            .or_else(|| self.usual_model())
            .or_else(|| self.base.model.clone());
        if let Some(model) = &model
            && self.applied.model.as_ref() != Some(model)
        {
            over.insert("model".into(), model.clone().into());
            self.applied.model = Some(model.clone());
        }
        if let Some(effort) = self.wanted_effort(model.as_deref())
            && self.applied.effort.as_ref() != Some(&effort)
        {
            over.insert("effort".into(), effort.clone().into());
            self.applied.effort = Some(effort);
        }
        if let Some(tier) = &self.config.service_tier
            && self.applied.service_tier.as_ref() != Some(tier)
        {
            over.insert("serviceTier".into(), tier.clone().into());
            self.applied.service_tier = Some(tier.clone());
        }
        over
    }

    /// What Codex runs without a choice, where the conversation itself may have another one:
    /// it was resumed, or began with a choice that was taken back.
    fn usual_model(&self) -> Option<String> {
        if !self.may_differ {
            return None;
        }
        let own = self.usual.as_ref()?.clone();
        own.or_else(|| {
            let default = self.catalog.iter().find(|entry| entry.is_default)?;
            Some(default.info.id.clone())
        })
    }

    /// The chosen effort when the model has it, otherwise what the model starts with.
    fn wanted_effort(&self, model: Option<&str>) -> Option<String> {
        let entry = model.and_then(|model| self.catalog.iter().find(|e| e.info.id == model));
        if let Some(effort) = &self.config.effort
            && entry.is_none_or(|entry| entry.info.efforts.iter().any(|known| known.id == *effort))
        {
            return Some(effort.clone());
        }
        let own = entry.and_then(|entry| entry.default_effort.clone());
        own.or_else(|| {
            let same = model.is_some() && model == self.base.model.as_deref();
            self.base.effort.clone().filter(|_| same)
        })
    }

    fn interrupt(&mut self) {
        self.held.clear();
        let Some(turn) = &mut self.turn else { return };
        turn.interrupting = true;
        if !turn.sent {
            return self.finish_turn(TurnStatus::Interrupted, None);
        }
        self.cancel_asks();
        self.send_interrupt();
    }

    /// Needs the id of the turn: until it is known, learning it sends this.
    fn send_interrupt(&mut self) {
        let (Some(turn), Some(thread)) = (&mut self.turn, &self.thread) else {
            return;
        };
        let Some(id) = turn
            .id
            .clone()
            .filter(|_| turn.interrupting && !turn.interrupt_sent)
        else {
            return;
        };
        turn.interrupt_sent = true;
        let params = json!({ "threadId": thread, "turnId": id });
        self.call(Tag::Interrupt, "turn/interrupt", params);
    }

    fn respond(&mut self, request_id: &str, answer: RequestAnswer) {
        // Codex may have stopped waiting meanwhile.
        let Some(ask) = self.asks.remove(request_id) else {
            return;
        };
        let (response, feedback) = decide(&ask.kind, answer);
        let text = feedback.filter(|text| !text.trim().is_empty());
        let turn = self.turn.as_ref().and_then(|turn| turn.id.clone());
        // What the user said goes first: the turn may end as soon as it has its answer.
        if let (Some(text), Some(thread), Some(id)) = (text, self.thread.clone(), turn) {
            let params = json!({
                "threadId": thread,
                "input": [{ "type": "text", "text": text }],
                "expectedTurnId": id,
            });
            self.call(Tag::Feedback, "turn/steer", params);
        }
        self.reply(ask.id, Ok(response));
    }

    /// Codex stops waiting for what it asked.
    fn cancel_asks(&mut self) {
        for (id, ask) in std::mem::take(&mut self.asks) {
            self.reply(ask.id, Ok(cancelled(&ask.kind)));
            self.emit(AgentEvent::RequestCancelled { id });
        }
    }
}

/// How the user's answer reads to Codex, and the message to send after it.
fn decide(kind: &AskKind, answer: RequestAnswer) -> (Value, Option<String>) {
    let (allowed, session, feedback) = match answer {
        RequestAnswer::Allow { scope } => (true, scope != AllowScope::Once, None),
        RequestAnswer::ApprovePlan { .. } => (true, false, None),
        RequestAnswer::Deny { feedback } => (false, false, feedback),
        RequestAnswer::RejectPlan { feedback } => (false, false, Some(feedback)),
        RequestAnswer::Answers { answers } => {
            let AskKind::Questions(ids) = kind else {
                return (cancelled(kind), None);
            };
            return (answered(ids, &answers), None);
        }
    };
    let response = match kind {
        AskKind::Decision { session: wide } => {
            let decision = match (allowed, session && *wide) {
                (true, true) => "acceptForSession",
                (true, false) => "accept",
                (false, _) => "decline",
            };
            json!({ "decision": decision })
        }
        AskKind::Permissions(permissions) if allowed => {
            json!({ "permissions": permissions, "scope": if session { "session" } else { "turn" } })
        }
        AskKind::ToolCall { persist } => {
            let meta = (allowed && session && *persist).then(|| json!({ "persist": "session" }));
            let action = if allowed { "accept" } else { "decline" };
            json!({ "action": action, "content": null, "_meta": meta })
        }
        AskKind::Permissions(_) | AskKind::Questions(_) => cancelled(kind),
    };
    (response, feedback)
}

fn cancelled(kind: &AskKind) -> Value {
    match kind {
        AskKind::Decision { .. } => json!({ "decision": "cancel" }),
        AskKind::Permissions(_) => json!({ "permissions": {}, "scope": "turn" }),
        AskKind::Questions(ids) => answered(ids, &BTreeMap::new()),
        AskKind::ToolCall { .. } => json!({ "action": "cancel", "content": null }),
    }
}

/// Every question gets an entry, answered or not.
fn answered(ids: &[String], answers: &BTreeMap<String, Vec<String>>) -> Value {
    let all = ids.iter().map(|id| {
        (
            id.clone(),
            json!({ "answers": answers.get(id).cloned().unwrap_or_default() }),
        )
    });
    json!({ "answers": all.collect::<Map<String, Value>>() })
}

fn input(prompt: &Prompt) -> Vec<Value> {
    let mut input = Vec::new();
    if !prompt.text.is_empty() || prompt.images.is_empty() {
        input.push(json!({ "type": "text", "text": prompt.text }));
    }
    for image in &prompt.images {
        let data = BASE64_STANDARD.encode(&image.data);
        input.push(json!({ "type": "image", "url": format!("data:{};base64,{data}", image.mime) }));
    }
    input
}

/// Answers to our requests.
impl Machine {
    pub fn answered(&mut self, tag: Tag, answer: Result<Value, CallError>) {
        let answer = match answer {
            Ok(value) => Ok(value),
            Err(CallError::Rpc(error)) => Err(error),
            // The process ended: the driver reports how.
            Err(CallError::Closed) => return,
        };
        match tag {
            Tag::Initialize => self.initialized(answer),
            Tag::Account => self.account(answer),
            Tag::Models(page) => self.model_page(page, answer),
            Tag::Usual => {
                if let Ok(answer) = answer {
                    let own = answer["config"]["model"].as_str();
                    let own = own.filter(|own| !own.is_empty());
                    self.usual = Some(own.map(str::to_owned));
                }
            }
            Tag::Limits => {
                if let Ok(result) = answer {
                    self.limits(&result["rateLimits"]);
                }
            }
            Tag::Thread => self.opened(answer),
            Tag::StartTurn => self.turn_sent(answer),
            Tag::Steer(prompt, turn) => self.steered(prompt, turn, answer),
            // The turn is over already, which turn/completed tells.
            Tag::Interrupt => {}
            Tag::Feedback => {
                if answer.is_err() {
                    self.notice(
                        NoticeLevel::Warning,
                        "Codex did not take your feedback. Send it again as a message.",
                    );
                }
            }
        }
    }

    fn initialized(&mut self, answer: Result<Value, RpcError>) {
        if let Err(error) = answer {
            return self.fail(format!("Codex refused the connection: {}", error.message));
        }
        self.effects.out.push(Out::Note {
            method: "initialized",
            params: Value::Null,
        });
        self.call(Tag::Account, "account/read", json!({}));
    }

    fn account(&mut self, answer: Result<Value, RpcError>) {
        // Failing to ask is not failing to be signed in: the conversation tells.
        if let Ok(account) = &answer
            && account["account"].is_null()
            && account["requiresOpenaiAuth"] == true
        {
            return self
                .fail("Codex is not signed in. Run `codex login` in a terminal, then try again.");
        }
        self.call(
            Tag::Models(0),
            "model/list",
            json!({ "limit": 100, "includeHidden": false }),
        );
        self.call(
            Tag::Usual,
            "config/read",
            json!({ "cwd": self.cwd, "includeLayers": false }),
        );
        self.call(Tag::Limits, "account/rateLimits/read", Value::Null);
        let (method, params) = self.thread_request();
        self.call(Tag::Thread, method, params);
    }

    fn thread_request(&mut self) -> (&'static str, Value) {
        self.asked_mode = self.config.mode;
        self.may_differ = self.config.model.is_some() || self.start.resume.is_some();
        let policy = policy(self.config.mode);
        let mut params = json!({
            "cwd": self.cwd,
            "approvalPolicy": policy.approval,
            "approvalsReviewer": policy.reviewer,
            "sandbox": policy.sandbox,
        });
        if let Some(model) = &self.config.model {
            params["model"] = model.clone().into();
        }
        if let Some(url) = &self.start.mcp {
            // The token stays in the environment.
            params["config"] = json!({
                format!("mcp_servers.{MCP_NAME}.url"): url,
                format!("mcp_servers.{MCP_NAME}.bearer_token_env_var"): TOKEN_VAR,
            });
        }
        let Some(id) = &self.start.resume else {
            params["serviceName"] = MCP_NAME.into();
            return ("thread/start", params);
        };
        params["threadId"] = id.clone().into();
        // The history is in the server's store, not needed again.
        params["excludeTurns"] = true.into();
        let method = if self.start.fork {
            "thread/fork"
        } else {
            "thread/resume"
        };
        (method, params)
    }

    fn opened(&mut self, answer: Result<Value, RpcError>) {
        let response = match answer {
            Ok(response) => response,
            Err(error) => {
                return self.fail(format!(
                    "Codex could not open the conversation: {}",
                    error.message
                ));
            }
        };
        let Some(id) = response["thread"]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
        else {
            return self.fail("Codex did not say which conversation it opened.");
        };
        let text = |key: &str| response[key].as_str().map(str::to_owned);
        self.base = Base {
            model: text("model"),
            effort: text("reasoningEffort"),
        };
        self.applied = Applied {
            // The user may have chosen another one meanwhile: the first turn then says so.
            mode: Some(self.asked_mode),
            model: self.base.model.clone(),
            effort: self.base.effort.clone(),
            service_tier: text("serviceTier"),
        };
        self.thread = Some(id.to_owned());
        self.check_policy(&response);
        self.emit(AgentEvent::SessionReady {
            native_id: id.to_owned(),
        });
        self.publish_models();
        self.release_prompts();
    }

    /// The user's own configuration may override what was asked for.
    fn check_policy(&mut self, response: &Value) {
        let asked = policy(self.asked_mode);
        let differs = |value: &Value, asked: &str| !value.is_null() && value != asked;
        let (approval, sandbox) = (&response["approvalPolicy"], &response["sandbox"]["type"]);
        if differs(approval, asked.approval)
            || differs(&response["approvalsReviewer"], asked.reviewer)
            || differs(sandbox, asked.sandbox_type)
        {
            let name = |value: &Value| value.as_str().unwrap_or("custom").to_owned();
            self.notice(
                NoticeLevel::Warning,
                format!(
                    "Codex runs with its own permissions ({} approvals, {} sandbox), not the ones {PRODUCT} asked for. Check your Codex configuration.",
                    name(approval),
                    name(sandbox),
                ),
            );
        }
    }

    fn model_page(&mut self, page: u32, answer: Result<Value, RpcError>) {
        if let Ok(list) = answer {
            self.catalog.extend(
                list["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(entry),
            );
            let next = list["nextCursor"]
                .as_str()
                .filter(|cursor| !cursor.is_empty());
            if let Some(cursor) = next.filter(|_| page + 1 < MAX_MODEL_PAGES) {
                let params = json!({ "limit": 100, "includeHidden": false, "cursor": cursor });
                return self.call(Tag::Models(page + 1), "model/list", params);
            }
        }
        self.models = Catalog::Ready;
        self.publish_models();
    }

    /// Once the models and the conversation are known: the current one comes from both.
    fn publish_models(&mut self) {
        if self.models_sent || self.thread.is_none() || !matches!(self.models, Catalog::Ready) {
            return;
        }
        self.models_sent = true;
        if self.catalog.is_empty() {
            return;
        }
        let models = self
            .catalog
            .iter()
            .map(|entry| entry.info.clone())
            .collect();
        let current = self
            .config
            .model
            .clone()
            .or_else(|| self.base.model.clone());
        self.emit(AgentEvent::Models { models, current });
    }

    fn turn_sent(&mut self, answer: Result<Value, RpcError>) {
        match answer {
            Ok(response) => {
                if let Some(turn) = &mut self.turn
                    && turn.id.is_none()
                {
                    turn.id = response["turn"]["id"].as_str().map(str::to_owned);
                }
                if let Some(turn) = &mut self.turn {
                    let count = std::mem::take(&mut turn.joined);
                    self.prompts_read(count);
                }
                self.turn_known();
            }
            Err(error) => {
                // What was never taken in must not be believed set.
                self.applied = Applied::default();
                let interrupting = self.turn.as_ref().is_some_and(|turn| turn.interrupting);
                if interrupting {
                    self.finish_turn(TurnStatus::Interrupted, None);
                } else {
                    self.finish_turn(TurnStatus::Failed, Some(error.message.into()));
                }
            }
        }
    }

    /// The turn has an id: held messages can steer it, an interruption can go out.
    fn turn_known(&mut self) {
        self.release_prompts();
        self.send_interrupt();
    }

    fn prompts_read(&mut self, count: usize) {
        if count > 0 {
            self.emit(AgentEvent::PromptsRead { count });
        }
    }

    /// Codex repeats what the user said when it hands it to the model.
    fn user_message(&mut self, item: &Value) {
        let Some(turn) = &mut self.turn else { return };
        let content = item["content"].as_array().into_iter().flatten();
        let text: Vec<&str> = content.filter_map(|part| part["text"].as_str()).collect();
        let text = text.concat();
        if let Some(at) = turn.steers.iter().position(|steer| *steer == text) {
            turn.steers.drain(..=at);
            self.prompts_read(at + 1);
        }
    }

    fn steered(&mut self, prompt: Prompt, number: u64, answer: Result<Value, RpcError>) {
        let stopping = self.turn.as_ref().is_some_and(|turn| turn.interrupting);
        let given_back = self.given_back.contains(&number) || (stopping && number == self.turns);
        if answer.is_ok() || given_back {
            return;
        }
        if let Some(turn) = self.turn.as_mut().filter(|_| number == self.turns)
            && let Some(at) = turn.steers.iter().position(|steer| *steer == prompt.text)
        {
            turn.steers.remove(at);
        }
        // The turn is over, or cannot take messages: it goes with the next one.
        self.held.insert(0, prompt);
        self.resume_held();
    }

    /// Messages that came while a turn ended start the next one.
    fn resume_held(&mut self) {
        if self.held.is_empty() || self.turn.is_some() || self.thread.is_none() || self.closed {
            return;
        }
        self.start_turn(false);
        self.emit(AgentEvent::TurnStarted);
        self.release_prompts();
    }

    fn limits(&mut self, snapshot: &Value) {
        let limits = usage::limits(snapshot, now());
        if !limits.is_empty() {
            self.emit(AgentEvent::Limits { limits });
        }
    }
}

fn compacted(state: CompactState, before: Option<u64>) -> ItemBody {
    ItemBody::Compacted {
        state,
        before,
        after: None,
        reason: None,
    }
}

fn entry(model: &Value) -> Option<Entry> {
    let effort = model["defaultReasoningEffort"].as_str();
    Some(Entry {
        info: codex_model(model)?,
        default_effort: effort
            .filter(|effort| !effort.is_empty())
            .map(str::to_owned),
        is_default: model["isDefault"] == true,
    })
}

/// Lines from Codex.
impl Machine {
    pub fn incoming(&mut self, incoming: Incoming) {
        match incoming {
            Incoming::Notification { method, params } => self.notification(&method, &params),
            Incoming::Request { id, method, params } => self.server_request(id, &method, &params),
        }
    }

    fn mine(&self, params: &Value) -> bool {
        match params["threadId"].as_str() {
            Some(thread) => self.thread.as_deref() == Some(thread),
            None => true,
        }
    }

    /// Whether a notification belongs to the turn that runs. Codex only talks about the
    /// current one, but a late word about a finished turn must not touch the next.
    fn current(&self, params: &Value) -> bool {
        let Some(turn) = &self.turn else { return false };
        match (params["turnId"].as_str(), &turn.id) {
            (Some(said), Some(mine)) => said == mine,
            _ => true,
        }
    }

    fn notification(&mut self, method: &str, params: &Value) {
        if method == "serverRequest/resolved" {
            return self.resolved(params);
        }
        if !self.mine(params) {
            self.child_notification(method, params);
            return;
        }
        match method {
            "turn/started" => self.turn_started(&params["turn"]),
            "turn/completed" => self.turn_completed(&params["turn"]),
            "item/started" if self.current(params) => self.item_started(params),
            "item/completed" if self.current(params) => self.item_completed(params),
            "item/agentMessage/delta" | "item/plan/delta" if self.current(params) => {
                self.text_delta(params, false);
            }
            "item/reasoning/summaryTextDelta" if self.current(params) => {
                self.text_delta(params, true);
            }
            "item/reasoning/summaryPartAdded" if self.current(params) => self.part_added(params),
            "item/commandExecution/outputDelta" if self.current(params) => {
                self.output_delta(params)
            }
            "item/fileChange/patchUpdated" if self.current(params) => self.patch_updated(params),
            "turn/plan/updated" if self.current(params) => self.plan_updated(params),
            "thread/tokenUsage/updated" => self.tokens(params),
            "account/rateLimits/updated" => self.limits(&params["rateLimits"]),
            "error" => self.error(params),
            "warning" => self.warning(&params["message"]),
            "configWarning" => self.config_warning(params),
            "model/rerouted" => self.rerouted(params),
            "mcpServer/startupStatus/updated" => self.mcp_status(params),
            _ => {}
        }
    }

    /// The agent works on something nobody asked for just now.
    fn turn_started(&mut self, turn: &Value) {
        let id = turn["id"].as_str().map(str::to_owned);
        match &mut self.turn {
            None => {
                self.start_turn(true);
                if let Some(turn) = &mut self.turn {
                    turn.id = id;
                }
                self.emit(AgentEvent::TurnStarted);
            }
            Some(mine) if mine.id.is_none() => {
                mine.id = id;
                self.turn_known();
            }
            Some(_) => {}
        }
    }

    fn turn_completed(&mut self, turn: &Value) {
        let Some(mine) = &self.turn else { return };
        let said = turn["id"].as_str();
        if !mine.sent || said.is_some_and(|said| mine.id.as_deref().is_some_and(|id| id != said)) {
            return;
        }
        let stored = mine.error.clone();
        let (status, error) = match turn["status"].as_str() {
            Some("interrupted") => (TurnStatus::Interrupted, None),
            Some("failed") => {
                let error = Some(turn["error"].as_object().map_or_else(
                    || stored.unwrap_or_else(|| usage::failure(&Value::Null)),
                    |_| usage::failure(&turn["error"]),
                ));
                (TurnStatus::Failed, error)
            }
            Some("inProgress") => return,
            _ => (TurnStatus::Completed, None),
        };
        self.finish_turn(status, error);
    }

    fn finish_turn(&mut self, status: TurnStatus, error: Option<Failure>) {
        let Some(turn) = self.turn.take() else { return };
        if status != TurnStatus::Completed || turn.interrupting {
            self.given_back.insert(self.turns);
            self.held.clear();
        }
        self.cancel_asks();
        let now = now();
        for (key, row) in std::mem::take(&mut self.rows) {
            match row {
                Row::Text(row) if row.shown => self.item(&key, text_body(&row, false)),
                Row::Tool(call) if call.status == ToolStatus::Running => {
                    self.item(&key, ItemBody::Tool(items::abandoned(*call, now)));
                }
                Row::Compacting(before) => {
                    self.item(&key, compacted(CompactState::Stopped, before));
                }
                Row::Text(_) | Row::Tool(_) => {}
            }
        }
        self.emit(AgentEvent::TurnEnded {
            status,
            error,
            usage: turn.usage,
            model: turn.model.or_else(|| self.applied.model.clone()),
        });
        self.resume_held();
    }

    fn row_key(params: &Value) -> Option<String> {
        let turn = params["turnId"].as_str()?;
        let item = params["itemId"]
            .as_str()
            .or(params["item"]["id"].as_str())?;
        Some(format!("{turn}/{item}"))
    }

    fn item_started(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        if params["item"]["type"] == "userMessage" {
            return self.user_message(&params["item"]);
        }
        if self.note_agents(params, false) {
            return;
        }
        match items::shape(&params["item"], &self.root, false, now()) {
            Shape::Text { thought, text } => {
                let mut row = TextRow {
                    thought,
                    text,
                    shown: false,
                };
                self.show_text(&key, &mut row);
                self.rows.insert(key, Row::Text(row));
            }
            Shape::Tool(call) => {
                self.item(&key, ItemBody::Tool((*call).clone()));
                self.rows.insert(key, Row::Tool(call));
            }
            Shape::Compacted => {
                let before = self.meter.used();
                self.item(&key, compacted(CompactState::Running, before));
                self.rows.insert(key, Row::Compacting(before));
            }
            Shape::Ignore => {}
        }
    }

    fn item_completed(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        if self.note_agents(params, true) {
            return;
        }
        let before = self.rows.remove(&key);
        match items::shape(&params["item"], &self.root, true, now()) {
            Shape::Text { thought, text } => {
                let before = match before {
                    Some(Row::Text(row)) => Some(row),
                    _ => None,
                };
                let shown = before.as_ref().is_some_and(|row| row.shown);
                let text = if text.is_empty() {
                    before.map(|row| row.text).unwrap_or_default()
                } else {
                    text
                };
                if !text.trim().is_empty() || shown {
                    let row = TextRow {
                        thought,
                        text,
                        shown: true,
                    };
                    self.item(&key, text_body(&row, false));
                }
            }
            Shape::Tool(mut call) => {
                if let Some(Row::Tool(before)) = before {
                    // The streamed output stands when the final item brings none.
                    if call.output.is_empty() {
                        call.output = before.output;
                        call.output_truncated = before.output_truncated;
                    }
                }
                self.item(&key, ItemBody::Tool(*call));
            }
            Shape::Compacted => {
                let tokens = match before {
                    Some(Row::Compacting(tokens)) => tokens,
                    _ => None,
                };
                self.item(&key, compacted(CompactState::Done, tokens));
            }
            Shape::Ignore => {}
        }
    }

    /// The first text makes the row appear, the next ones are appended.
    fn show_text(&mut self, key: &str, row: &mut TextRow) {
        if !row.shown && !row.text.is_empty() {
            row.shown = true;
            self.item(key, text_body(row, true));
        }
    }

    fn text_delta(&mut self, params: &Value, thought: bool) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        let Some(delta) = params["delta"].as_str().filter(|delta| !delta.is_empty()) else {
            return;
        };
        self.append_text(&key, thought, delta);
    }

    fn append_text(&mut self, key: &str, thought: bool, delta: &str) {
        let row = self.rows.entry(key.to_owned()).or_insert_with(|| {
            Row::Text(TextRow {
                thought,
                text: String::new(),
                shown: false,
            })
        });
        let Row::Text(row) = row else { return };
        row.text.push_str(delta);
        let event = if row.shown {
            AgentEvent::Append {
                key: key.to_owned(),
                text: delta.to_owned(),
            }
        } else {
            row.shown = true;
            AgentEvent::Item {
                key: key.to_owned(),
                parent: None,
                body: text_body(row, true),
            }
        };
        self.emit(event);
    }

    /// Summaries of a thought are separate paragraphs.
    fn part_added(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        if matches!(self.rows.get(&key), Some(Row::Text(row)) if !row.text.is_empty() && !row.text.ends_with("\n\n"))
        {
            self.append_text(&key, true, "\n\n");
        }
    }

    fn output_delta(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        let Some(delta) = params["delta"].as_str() else {
            return;
        };
        let Some(Row::Tool(call)) = self.rows.get_mut(&key) else {
            return;
        };
        let delta = crate::text::plain(delta);
        let room = MAX_OUTPUT.saturating_sub(call.output.len());
        let kept = fit(&delta, room);
        if kept.len() < delta.len() {
            // The final item carries the output cut in the middle.
            call.output_truncated = true;
        }
        if kept.is_empty() {
            return;
        }
        call.output.push_str(kept);
        let text = kept.to_owned();
        self.emit(AgentEvent::Append { key, text });
    }

    fn patch_updated(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        let changes = patch::changes(&params["changes"], &self.root);
        let Some(Row::Tool(call)) = self.rows.get_mut(&key) else {
            return;
        };
        call.title = patch::title(&changes);
        call.changes = changes;
        let body = ItemBody::Tool((**call).clone());
        self.item(&key, body);
    }

    fn plan_updated(&mut self, params: &Value) {
        let steps = params["plan"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|step| {
                let text = step["step"].as_str()?.trim();
                let status = match step["status"].as_str() {
                    Some("completed") => StepStatus::Done,
                    Some("inProgress") => StepStatus::Active,
                    _ => StepStatus::Pending,
                };
                Some(PlanStep {
                    text: text.to_owned(),
                    status,
                })
            })
            .collect();
        let key = format!("todo:{}", self.turns);
        self.item(&key, ItemBody::Todo { steps });
    }

    fn tokens(&mut self, params: &Value) {
        let reading = self.meter.read(&params["tokenUsage"]);
        if self.current(params)
            && let Some(turn) = &mut self.turn
        {
            turn.usage
                .get_or_insert_with(TokenUsage::default)
                .add(&reading.spent);
        }
        if let Some(context) = reading.context {
            self.emit(AgentEvent::Context(context));
        }
    }

    fn error(&mut self, params: &Value) {
        let text = usage::error_text(&params["error"]);
        if params["willRetry"] == true {
            let text = format!(
                "Codex hit an error and is trying again: {}",
                one_line(&text, NOTICE_CHARS)
            );
            let key = format!("retry:{}", self.turns);
            let level = NoticeLevel::Warning;
            return self.item(&key, ItemBody::Notice { level, text });
        }
        if let Some(turn) = &mut self.turn {
            turn.error = Some(usage::failure(&params["error"]));
        }
        if usage::is_usage_limit(&params["error"]) {
            // The windows show how long it lasts.
            self.call(Tag::Limits, "account/rateLimits/read", Value::Null);
        }
    }

    fn warning(&mut self, message: &Value) {
        if let Some(text) = message.as_str().filter(|text| !text.trim().is_empty()) {
            self.notice(NoticeLevel::Warning, one_line(text, NOTICE_CHARS));
        }
    }

    fn config_warning(&mut self, params: &Value) {
        let part = |key: &str| {
            params[key]
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let text = match (part("summary"), part("details")) {
            (Some(summary), Some(details)) => format!("{summary}: {details}"),
            (Some(only), None) | (None, Some(only)) => only.to_owned(),
            (None, None) => return,
        };
        self.notice(
            NoticeLevel::Warning,
            format!("Codex configuration: {}", one_line(&text, NOTICE_CHARS)),
        );
    }

    fn rerouted(&mut self, params: &Value) {
        let (Some(from), Some(to)) = (params["fromModel"].as_str(), params["toModel"].as_str())
        else {
            return;
        };
        self.notice(
            NoticeLevel::Info,
            format!("Codex used {to} instead of {from} for this turn."),
        );
        if let Some(turn) = &mut self.turn {
            turn.model = Some(to.to_owned());
        }
    }

    fn mcp_status(&mut self, params: &Value) {
        if params["status"] != "failed" {
            return;
        }
        let name = params["name"].as_str().unwrap_or("An MCP server");
        let reason = params["error"].as_str().unwrap_or("no reason given");
        self.notice(
            NoticeLevel::Warning,
            format!(
                "MCP server {name} did not start: {}",
                one_line(reason, NOTICE_CHARS)
            ),
        );
    }
}

fn text_body(row: &TextRow, streaming: bool) -> ItemBody {
    let text = row.text.clone();
    if row.thought {
        ItemBody::Reasoning { text, streaming }
    } else {
        ItemBody::Assistant { text, streaming }
    }
}

/// The longest start of `text` that fits in `max` bytes.
fn fit(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// What Codex asks of us.
impl Machine {
    fn server_request(&mut self, id: Value, method: &str, params: &Value) {
        match method {
            "item/commandExecution/requestApproval" => self.command_approval(id, params),
            "item/fileChange/requestApproval" => self.file_approval(id, params),
            "item/permissions/requestApproval" => self.permissions_approval(id, params),
            "item/tool/requestUserInput" => self.questions(id, params),
            "mcpServer/elicitation/request" => self.elicitation(id, params),
            other => self.reply(id, Err(RpcError::method_not_found(other))),
        }
    }

    /// Registers what the user must answer. A request outside any turn belongs to work
    /// Codex started by itself.
    fn ask(&mut self, id: Value, kind: AskKind, item_key: Option<String>, body: RequestBody) {
        if self.turn.is_none() {
            self.start_turn(true);
            self.emit(AgentEvent::TurnStarted);
        }
        let key = id.to_string();
        self.asks.insert(key.clone(), Ask { id, kind });
        self.emit(AgentEvent::Request {
            id: key,
            item_key,
            body,
        });
    }

    /// The row the request is about, when it was shown.
    fn row_of(&self, params: &Value) -> Option<String> {
        Self::row_key(params).filter(|key| self.rows.contains_key(key) || self.has_child_row(key))
    }

    fn command_approval(&mut self, id: Value, params: &Value) {
        let command = params["command"].as_str().unwrap_or_default();
        let network = &params["networkApprovalContext"];
        let (tool, kind, title) = match (network["host"].as_str(), network["protocol"].as_str()) {
            (Some(host), protocol) => (
                "network",
                ToolKind::Web,
                format!("{} access to {host}", protocol.unwrap_or("Network")),
            ),
            (None, _) if params["kind"] == "writeStdin" => (
                "shell",
                ToolKind::Command,
                "Send input to a running command".to_owned(),
            ),
            (None, _) if command.trim().is_empty() => {
                ("shell", ToolKind::Command, "Run a command".to_owned())
            }
            (None, _) => ("shell", ToolKind::Command, items::command_title(command)),
        };
        let body = RequestBody::Approval {
            tool: tool.to_owned(),
            kind,
            title,
            reason: reason(params),
            input: asked_command(params),
            changes: Vec::new(),
            can_allow_session: can_allow_session(params),
            can_allow_project: false,
        };
        let kind = AskKind::Decision {
            session: can_allow_session(params),
        };
        let item_key = self.row_of(params);
        self.ask(id, kind, item_key, body);
    }

    fn file_approval(&mut self, id: Value, params: &Value) {
        let item_key = self.row_of(params);
        let changes = match item_key.as_ref().and_then(|key| self.rows.get(key)) {
            Some(Row::Tool(call)) => call.changes.clone(),
            _ => Vec::new(),
        };
        let reason = reason(params).or_else(|| {
            let root = params["grantRoot"].as_str()?;
            Some(format!(
                "Codex asks to write anywhere in {}.",
                self.root.shorten(root)
            ))
        });
        let body = RequestBody::Approval {
            tool: "apply_patch".to_owned(),
            kind: ToolKind::Edit,
            title: patch::title(&changes),
            reason,
            input: Value::Null,
            changes,
            can_allow_session: can_allow_session(params),
            can_allow_project: false,
        };
        let kind = AskKind::Decision {
            session: can_allow_session(params),
        };
        self.ask(id, kind, item_key, body);
    }

    /// Codex asks before an MCP tool runs, in the words of an MCP server asking for
    /// input. Only that plain question is answered; forms nobody can fill here are
    /// declined.
    fn elicitation(&mut self, id: Value, params: &Value) {
        let meta = &params["_meta"];
        let plain = params["requestedSchema"]["properties"]
            .as_object()
            .is_none_or(Map::is_empty);
        if params["mode"] != "form" || meta["codex_approval_kind"] != "mcp_tool_call" || !plain {
            return self.reply(id, Ok(json!({ "action": "decline", "content": null })));
        }
        let server = params["serverName"].as_str().unwrap_or("mcp");
        let tool = meta["tool_name"].as_str().unwrap_or("tool");
        let name = meta["tool_title"]
            .as_str()
            .filter(|title| !title.trim().is_empty());
        let persist = match &meta["persist"] {
            Value::String(mode) => mode == "session",
            Value::Array(modes) => modes.iter().any(|mode| mode == "session"),
            _ => false,
        };
        let body = RequestBody::Approval {
            tool: format!("mcp__{server}__{tool}"),
            kind: ToolKind::Mcp,
            title: one_line(&format!("{server}: {}", name.unwrap_or(tool)), NOTICE_CHARS),
            reason: reason(&json!({ "reason": params["message"] })),
            input: meta["tool_params"].clone(),
            changes: Vec::new(),
            can_allow_session: persist,
            can_allow_project: false,
        };
        self.ask(id, AskKind::ToolCall { persist }, None, body);
    }

    fn permissions_approval(&mut self, id: Value, params: &Value) {
        let body = RequestBody::Approval {
            tool: "permissions".to_owned(),
            kind: ToolKind::Other,
            title: "Extra permissions".to_owned(),
            reason: reason(params),
            input: params["permissions"].clone(),
            changes: Vec::new(),
            can_allow_session: true,
            can_allow_project: false,
        };
        let kind = AskKind::Permissions(params["permissions"].clone());
        let item_key = self.row_of(params);
        self.ask(id, kind, item_key, body);
    }

    fn questions(&mut self, id: Value, params: &Value) {
        let questions: Vec<Question> = params["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(question)
            .collect();
        if questions.is_empty() {
            return self.reply(id, Ok(json!({ "answers": {} })));
        }
        let ids = questions
            .iter()
            .map(|question| question.id.clone())
            .collect();
        let item_key = self.row_of(params);
        self.ask(
            id,
            AskKind::Questions(ids),
            item_key,
            RequestBody::Questions { questions },
        );
    }

    /// Somebody else answered, or Codex gave up.
    fn resolved(&mut self, params: &Value) {
        let Some(id) = params.get("requestId").filter(|id| !id.is_null()) else {
            return;
        };
        if self.asks.remove(&id.to_string()).is_some() {
            self.emit(AgentEvent::RequestCancelled { id: id.to_string() });
        }
    }
}

/// What a request says beside the command and does not change what runs, or is told elsewhere.
const TOLD: [&str; 11] = [
    "threadId",
    "turnId",
    "itemId",
    "approvalId",
    "startedAtMs",
    "reason",
    // Best guesses at what the command does.
    "commandActions",
    "availableDecisions",
    // Rules for later, which a yes does not accept.
    "proposedExecpolicyAmendment",
    "proposedNetworkPolicyAmendments",
    "networkApprovalContext",
];

/// What the user agrees to: the whole command, wrapper included, its folder, and everything that
/// this version does not know, such as rights outside the sandbox.
fn asked_command(params: &Value) -> Value {
    let mut input = json!({ "command": params["command"].as_str().unwrap_or_default() });
    for (key, value) in params.as_object().into_iter().flatten() {
        let is_usual = match key.as_str() {
            "command" => true,
            "kind" => value == "command",
            // This computer.
            "environmentId" => value == "local",
            key => TOLD.contains(&key),
        };
        if !is_usual && !value.is_null() {
            input[key] = value.clone();
        }
    }
    input
}

fn reason(params: &Value) -> Option<String> {
    let text = params["reason"].as_str()?.trim();
    (!text.is_empty()).then(|| cut(text, NOTICE_CHARS).to_owned())
}

/// Codex lists what it accepts. A list without the choice means there is none.
fn can_allow_session(params: &Value) -> bool {
    match params["availableDecisions"].as_array() {
        Some(list) => list.iter().any(|decision| decision == "acceptForSession"),
        None => true,
    }
}

fn question(question: &Value) -> Option<Question> {
    let id = question["id"].as_str().filter(|id| !id.is_empty())?;
    let options: Vec<QuestionOption> = question["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| {
            Some(QuestionOption {
                label: option["label"].as_str()?.to_owned(),
                description: option["description"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    Some(Question {
        id: id.to_owned(),
        header: question["header"].as_str().unwrap_or_default().to_owned(),
        text: question["question"].as_str().unwrap_or_default().to_owned(),
        // Without options, free text is the only way to answer.
        allow_other: question["isOther"] == true || options.is_empty(),
        options,
        multiple: false,
    })
}

#[cfg(test)]
mod tests;

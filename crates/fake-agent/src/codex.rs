//! The Codex side of the fake agent: `app-server`, JSON-RPC one message per line.
//!
//! It refuses what the real server refuses: calls before the handshake, values that
//! are not Codex's own, unknown threads, efforts a model does not take.
//!
//! Slash prompts inject faults without involving the scenarios:
//!
//! - `/unauthorized`, `/limit`: the turn fails with these errors
//! - `/errored`: the turn fails after an `error` notification, without details of its own
//! - `/retry`: two retried errors, then an answer
//! - `/warn`: warnings, a rerouted model and an MCP server that did not start
//! - `/foreign`: the events of another thread, which must change nothing
//! - `/childask`: an approval request that belongs to another thread
//! - `/stale`: a message of a turn that is over
//! - `/probe`: requests the client cannot answer itself, then a permissions request
//! - `/mcp`: the question Codex asks before an MCP server's tool runs
//!
//! A goal takes two turns after the one that set it, or never ends when it says `forever`.
//!
//! Environment: `RUSTYCREW_FAKE_SIGNED_OUT` (not signed in), `RUSTYCREW_FAKE_MANAGED`
//! (permissions the user did not choose), `RUSTYCREW_FAKE_STARTED_FIRST` (`turn/started`
//! before the answer to `turn/start`), `RUSTYCREW_FAKE_PAGE` (models per page),
//! `RUSTYCREW_FAKE_OLD` (no goals and no compacting on request), `RUSTYCREW_FAKE_NO_STEER` (a turn that cannot take messages), `RUSTYCREW_FAKE_MODEL` (the
//! model that the user's configuration names).

mod data;

use crate::{
    scenario::{
        Channel, End, Outcome, Policy, Progress, Question, Stage, Step, Stop, Tool, Verdict, play,
        scaled,
    },
    session::{Session, new_id},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::mpsc,
    time::{Duration, Instant},
};

const CONTEXT_WINDOW: u64 = 258_400;
const INPUT_PER_TURN: u64 = 1000;
const CACHED_PER_TURN: u64 = 800;
const NOT_INITIALIZED: i64 = -32002;
const INVALID_PARAMS: i64 = -32602;
const INVALID_REQUEST: i64 = -32600;
const NOT_FOUND: i64 = -32601;

pub fn run(_args: &[String]) -> ExitCode {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            eprintln!("the working folder is not readable: {error}");
            return ExitCode::FAILURE;
        }
    };
    ExitCode::from(Codex::new(cwd).serve())
}

/// Codex's words for what is allowed.
#[derive(Clone, Debug)]
struct Settings {
    model: String,
    effort: String,
    approval: String,
    reviewer: String,
    /// Camel case, as turns and thread responses write it.
    sandbox: String,
    /// In plan mode, which lasts until a turn names the other one.
    plans: bool,
}

/// What Codex works on by itself, turn after turn.
#[derive(Clone, Debug)]
struct Goal {
    objective: String,
    status: String,
    turns: u64,
}

/// What `thread/compact/start` puts in the place of a message.
const COMPACT: &str = "\0compact";
/// How the client tells that a plan is approved.
const APPROVED: &str = "The user approved your plan.";

/// The text being written.
struct Message {
    id: String,
    channel: Channel,
    text: String,
}

/// How a turn ends.
enum Finish {
    Done,
    Failed {
        error: Value,
        /// The turn carries the error itself, as well as the notification before it.
        carried: bool,
    },
    Crash,
}

impl From<End> for Finish {
    fn from(end: End) -> Self {
        match end {
            End::Done => Self::Done,
            End::Failed(message) => Self::Failed {
                error: data::error(&message, &json!("other")),
                carried: true,
            },
            End::Limited(message) => Self::Failed {
                error: data::error(&message, &json!("usageLimitExceeded")),
                carried: true,
            },
            End::Crash => Self::Crash,
        }
    }
}

struct Codex {
    input: mpsc::Receiver<String>,
    closed: bool,
    /// The client said `initialized`.
    ready: bool,
    answered_initialize: bool,
    cwd: PathBuf,
    session: Option<Session>,
    settings: Settings,
    managed: bool,
    started_first: bool,
    no_steer: bool,
    page: usize,
    mcp: String,
    images: Vec<String>,
    signed_out: bool,

    /// Turns the client started, with what it said.
    queue: VecDeque<String>,
    /// Messages that steer the turn.
    steers: VecDeque<String>,
    turn: Option<String>,
    /// `turn/started` goes out after the answer to `turn/start`.
    announce: Option<String>,
    interrupted: bool,
    answers: HashMap<String, Value>,
    requests: u64,
    ids: u64,
    turns: u64,
    message: Option<Message>,
    /// The item of every tool call, as it was announced.
    tools: HashMap<String, Value>,
    /// The thread of a subagent, while it works.
    child: Option<String>,
    allowed: HashSet<&'static str>,
    turn_tokens: u64,
    background: Option<Instant>,
    goal: Option<Goal>,
    old: bool,
}

impl Codex {
    fn new(cwd: PathBuf) -> Self {
        let (tx, input) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        let flag = |name: &str| std::env::var_os(name).is_some();
        let page = std::env::var("RUSTYCREW_FAKE_PAGE")
            .ok()
            .and_then(|page| page.parse().ok())
            .filter(|page| *page > 0)
            .unwrap_or(2);
        Self {
            input,
            closed: false,
            ready: false,
            answered_initialize: false,
            cwd,
            session: None,
            settings: Settings {
                model: "fake-large".to_owned(),
                effort: "medium".to_owned(),
                approval: "on-request".to_owned(),
                reviewer: "user".to_owned(),
                sandbox: "workspaceWrite".to_owned(),
                plans: false,
            },
            managed: flag("RUSTYCREW_FAKE_MANAGED"),
            started_first: flag("RUSTYCREW_FAKE_STARTED_FIRST"),
            no_steer: flag("RUSTYCREW_FAKE_NO_STEER"),
            page,
            mcp: "none".to_owned(),
            images: Vec::new(),
            signed_out: flag("RUSTYCREW_FAKE_SIGNED_OUT"),
            queue: VecDeque::new(),
            steers: VecDeque::new(),
            turn: None,
            announce: None,
            interrupted: false,
            answers: HashMap::new(),
            requests: 0,
            ids: 0,
            turns: 0,
            message: None,
            tools: HashMap::new(),
            child: None,
            allowed: HashSet::new(),
            turn_tokens: 0,
            background: None,
            goal: None,
            old: flag("RUSTYCREW_FAKE_OLD"),
        }
    }

    fn serve(mut self) -> u8 {
        loop {
            if let Some(prompt) = self.queue.pop_front() {
                if let Some(code) = self.turn(&prompt) {
                    return code;
                }
                continue;
            }
            if self.closed {
                return 0;
            }
            let due = self.background;
            match due.map(|due| due.saturating_duration_since(Instant::now())) {
                Some(Duration::ZERO) => self.background_turn(),
                wait => self.listen(wait.unwrap_or(Duration::from_secs(3600))),
            }
            // Stop has nothing to stop here.
            self.interrupted = false;
        }
    }

    /// Plays one turn. Returns an exit code when the process must end.
    fn turn(&mut self, prompt: &str) -> Option<u8> {
        self.turn_tokens = 0;
        if let Some(session) = &mut self.session {
            session.prompts.push(prompt.to_owned());
            session.save();
        }
        let finish = match prompt.trim() {
            "/unauthorized" => Ok(failed(
                "Your access token could not be refreshed.",
                &json!("unauthorized"),
            )),
            "/limit" => Ok(failed(
                "You've hit your usage limit. Try again later.",
                &json!("usageLimitExceeded"),
            )),
            "/errored" => {
                let error = data::error("The model is overloaded", &json!("serverOverloaded"));
                self.event("error", json!({ "error": error, "willRetry": false }));
                Ok(Finish::Failed {
                    error: Value::Null,
                    carried: false,
                })
            }
            "/retry" => self.retries(),
            "/warn" => self.warnings(),
            "/foreign" => self.foreign(),
            "/childask" => self.child_ask(),
            "/stale" => self.stale(),
            "/probe" => self.probe(),
            "/mcp" => self.mcp_tool(),
            COMPACT => self.compact().map(|()| Finish::Done),
            text if text.starts_with(APPROVED) => play(self, "edit").map(Finish::from),
            _ => play(self, prompt).map(Finish::from),
        };
        match finish {
            Ok(Finish::Done) => self.complete("completed", &Value::Null),
            Ok(Finish::Failed { error, carried }) => {
                self.message = None;
                if carried {
                    self.event("error", json!({ "error": error, "willRetry": false }));
                }
                self.complete("failed", &error);
            }
            Ok(Finish::Crash) => {
                eprintln!("fake agent: crashed as asked");
                print!("{{\"method\":\"item/agentMessage/del");
                let _ = std::io::stdout().flush();
                return Some(3);
            }
            Err(Stop::Interrupted) => {
                self.message = None;
                self.complete("interrupted", &Value::Null);
            }
            Err(Stop::Closed) => return Some(1),
        }
        None
    }

    /// Reports what the turn used, then ends it.
    fn complete(&mut self, status: &str, error: &Value) {
        self.interrupted = false;
        self.close_message();
        self.report_tokens();
        self.event(
            "account/rateLimits/updated",
            json!({ "rateLimits": rate_limits() }),
        );
        let turn = self.turn.take().unwrap_or_default();
        let mut done = json!({ "id": turn, "status": status, "items": [], "error": null });
        if !error.is_null() {
            done["error"] = error.clone();
        }
        send(&notification(
            "turn/completed",
            json!({ "threadId": self.thread_id(), "turn": done }),
        ));
        // After a stop, Codex waits for the next message of the user.
        if status == "completed" {
            self.pursue();
        }
    }

    /// Begins the next turn of an active goal soon.
    fn pursue(&mut self) {
        let active = self
            .goal
            .as_ref()
            .is_some_and(|goal| goal.status == "active");
        if active && !self.settings.plans && self.turn.is_none() {
            self.background = Some(Instant::now() + scaled(Duration::from_millis(50)));
        }
    }

    fn tell_goal(&self) {
        let goal = self.goal_now();
        send(&notification(
            "thread/goal/updated",
            json!({ "threadId": self.thread_id(), "turnId": self.turn, "goal": goal }),
        ));
    }

    fn goal_now(&self) -> Value {
        self.goal.as_ref().map_or(Value::Null, |goal| {
            json!({
                "threadId": self.thread_id(), "objective": goal.objective, "status": goal.status,
                "tokenBudget": null, "tokensUsed": goal.turns * 15, "timeUsedSeconds": 1,
                "createdAt": 4_000_000_000_i64, "updatedAt": 4_000_000_000_i64,
            })
        })
    }

    fn set_goal(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let objective = params["objective"].as_str();
        if objective.is_some_and(|text| text.trim().is_empty()) {
            return Err((
                INVALID_REQUEST,
                "goal objective must not be empty".to_owned(),
            ));
        }
        if let Some(objective) = objective {
            self.goal = Some(Goal {
                objective: objective.to_owned(),
                status: "active".to_owned(),
                turns: 0,
            });
        }
        let Some(goal) = &mut self.goal else {
            return Err((INVALID_REQUEST, "no goal is set".to_owned()));
        };
        if let Some(status) = params["status"].as_str() {
            status.clone_into(&mut goal.status);
        }
        self.tell_goal();
        self.pursue();
        Ok(json!({ "goal": self.goal_now() }))
    }

    /// Codex would stop a turn that runs to do this, so nobody may ask then.
    fn start_compacting(&mut self) -> Result<Value, (i64, String)> {
        if self.turn.is_some() {
            return Err((
                INVALID_REQUEST,
                "this would stop the running turn".to_owned(),
            ));
        }
        self.turns += 1;
        let turn = format!("turn-{}", self.turns);
        self.announce = Some(turn.clone());
        self.turn = Some(turn);
        self.queue.push_back(COMPACT.to_owned());
        Ok(json!({}))
    }

    fn report_tokens(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        session.output_tokens += self.turn_tokens;
        let turns = u64::try_from(session.prompts.len()).unwrap_or_default();
        let breakdown = |input: u64, cached: u64, output: u64| {
            json!({
                "totalTokens": input + output, "inputTokens": input, "cachedInputTokens": cached,
                "cacheWriteInputTokens": 0, "outputTokens": output, "reasoningOutputTokens": 0,
            })
        };
        let usage = json!({
            "total": breakdown(
                INPUT_PER_TURN * turns,
                CACHED_PER_TURN * turns,
                session.output_tokens,
            ),
            "last": breakdown(INPUT_PER_TURN, CACHED_PER_TURN, self.turn_tokens),
            "modelContextWindow": CONTEXT_WINDOW,
        });
        self.event("thread/tokenUsage/updated", json!({ "tokenUsage": usage }));
    }

    /// The agent starts a turn nobody asked for.
    fn background_turn(&mut self) {
        self.background = None;
        self.turns += 1;
        let turn = format!("turn-{}", self.turns);
        self.begin_turn(&turn);
        let mut works = 50;
        let text = match &mut self.goal {
            Some(goal) if goal.status == "active" => {
                goal.turns += 1;
                let text = format!("Step {} towards: {}", goal.turns, goal.objective);
                if goal.turns == 2 && !goal.objective.contains("forever") {
                    goal.status = "complete".to_owned();
                }
                if goal.objective.contains("forever") {
                    // Long enough to be stopped.
                    works = 6000;
                }
                self.tell_goal();
                text
            }
            // Paused after this turn was planned.
            Some(_) => "Nothing to do for the goal.".to_owned(),
            None => "The background task is done.".to_owned(),
        };
        let told = self
            .open(Channel::Answer)
            .and_then(|()| self.write(&text))
            .and_then(|()| self.pause(scaled(Duration::from_millis(works))))
            .and_then(|()| self.close());
        match told {
            Ok(()) => self.complete("completed", &Value::Null),
            Err(_) => self.complete("interrupted", &Value::Null),
        }
    }

    fn begin_turn(&mut self, turn: &str) {
        self.turn = Some(turn.to_owned());
        send(&notification(
            "turn/started",
            json!({
                "threadId": self.thread_id(),
                "turn": { "id": turn, "status": "inProgress", "items": [], "error": null },
            }),
        ));
    }

    fn thread_id(&self) -> String {
        self.session
            .as_ref()
            .map_or_else(String::new, |session| session.id.clone())
    }
}

/// Faults.
impl Codex {
    /// Errors Codex recovers from by itself.
    fn retries(&mut self) -> Step<Finish> {
        for attempt in 1..=2 {
            let error = data::error(
                &format!("Reconnecting... {attempt}/5"),
                &json!({ "httpConnectionFailed": { "httpStatusCode": 502 } }),
            );
            self.event("error", json!({ "error": error, "willRetry": true }));
            self.pause(scaled(Duration::from_millis(50)))?;
        }
        say(self, "Recovered.")?;
        Ok(Finish::Done)
    }

    fn warnings(&mut self) -> Step<Finish> {
        self.event(
            "warning",
            json!({ "message": "Heads up\nabout the sandbox" }),
        );
        self.event(
            "configWarning",
            json!({ "summary": "Bad configuration", "details": "line 3 is wrong" }),
        );
        self.event(
            "model/rerouted",
            json!({ "fromModel": self.settings.model, "toModel": "fake-small", "reason": "highRiskCyberActivity" }),
        );
        self.event(
            "mcpServer/startupStatus/updated",
            json!({ "name": "docs", "status": "failed", "error": "spawn failed" }),
        );
        self.event(
            "mcpServer/startupStatus/updated",
            json!({ "name": "fine", "status": "ready", "error": null }),
        );
        say(self, "Warned.")?;
        Ok(Finish::Done)
    }

    /// Another thread does things in the same process, such as a subagent.
    fn foreign(&mut self) -> Step<Finish> {
        let other = new_id();
        let started = |turn: &str| json!({ "id": turn, "status": "inProgress", "items": [] });
        let item = json!({ "type": "agentMessage", "id": "m", "text": "FOREIGN", "phase": null });
        send(&notification(
            "turn/started",
            json!({ "threadId": other, "turn": started("foreign-turn") }),
        ));
        send(&notification(
            "item/started",
            json!({ "threadId": other, "turnId": "foreign-turn", "item": item }),
        ));
        send(&notification(
            "item/completed",
            json!({ "threadId": other, "turnId": "foreign-turn", "item": item }),
        ));
        send(&notification(
            "thread/tokenUsage/updated",
            json!({ "threadId": other, "turnId": "foreign-turn", "tokenUsage": {
                "total": { "totalTokens": 9_999_999 }, "last": { "totalTokens": 9_999_999 },
                "modelContextWindow": 1,
            }}),
        ));
        send(&notification(
            "turn/completed",
            json!({ "threadId": other, "turn": { "id": "foreign-turn", "status": "failed",
                "items": [], "error": data::error("FOREIGN", &Value::Null) } }),
        ));
        self.pause(scaled(Duration::from_millis(100)))?;
        say(self, "Still here.")?;
        Ok(Finish::Done)
    }

    /// A subagent needs a decision.
    fn child_ask(&mut self) -> Step<Finish> {
        let child = new_id();
        let params = json!({
            "threadId": child, "turnId": "child-turn", "itemId": "child-item",
            "command": "ls -la", "cwd": self.cwd, "reason": "A subagent wants to look around",
            "availableDecisions": ["accept", "decline", "cancel"],
        });
        let answer = self.ask_client("item/commandExecution/requestApproval", params)?;
        say(
            self,
            &format!("Subagent decision: {}", answer["result"]["decision"]),
        )?;
        Ok(Finish::Done)
    }

    /// A message of a turn that is over arrives while another one runs.
    fn stale(&mut self) -> Step<Finish> {
        let item = json!({ "type": "agentMessage", "id": "late", "text": "STALE", "phase": null });
        for method in ["item/started", "item/completed"] {
            let params = json!({
                "threadId": self.thread_id(), "turnId": "turn-gone", "item": item,
            });
            send(&notification(method, params));
        }
        send(&notification(
            "turn/completed",
            json!({ "threadId": self.thread_id(), "turn": {
                "id": "turn-gone", "status": "failed", "items": [], "error": null } }),
        ));
        self.pause(scaled(Duration::from_millis(100)))?;
        say(self, "Fresh.")?;
        Ok(Finish::Done)
    }

    /// Codex asks in an MCP server's words before one of its tools runs.
    fn mcp_tool(&mut self) -> Step<Finish> {
        let params = json!({
            "threadId": self.thread_id(), "turnId": self.turn, "serverName": "docs",
            "mode": "form", "message": "Allow the docs MCP server to run the tool \"search\"?",
            "_meta": {
                "codex_approval_kind": "mcp_tool_call", "persist": ["session", "always"],
                "tool_name": "search", "tool_title": "Search the docs",
                "tool_params": { "query": "rust" },
            },
            "requestedSchema": { "type": "object", "properties": {} },
        });
        let answer = self.ask_client("mcpServer/elicitation/request", params)?;
        let result = &answer["result"];
        if result["action"] == "cancel" {
            return Err(Stop::Interrupted);
        }
        say(
            self,
            &format!("mcp: {} {}", result["action"], result["_meta"]),
        )?;
        Ok(Finish::Done)
    }

    /// What the client answers by itself, then what it asks the user.
    fn probe(&mut self) -> Step<Finish> {
        let unknown = self.ask_client(
            "item/tool/call",
            json!({ "tool": "lookup", "arguments": {} }),
        )?;
        let elicited = self.ask_client(
            "mcpServer/elicitation/request",
            json!({ "serverName": "docs", "mode": "form", "message": "Name?" }),
        )?;
        let granted = self.ask_client(
            "item/permissions/requestApproval",
            json!({
                "threadId": self.thread_id(), "turnId": self.turn, "itemId": "perm",
                "cwd": self.cwd, "reason": "Needs the network",
                "permissions": { "network": { "enabled": true } },
            }),
        )?;
        let text = format!(
            "unknown: {} / elicitation: {} / permissions: {} {}",
            unknown["error"]["code"],
            elicited["result"]["action"],
            granted["result"]["permissions"],
            granted["result"]["scope"],
        );
        say(self, &text)?;
        Ok(Finish::Done)
    }
}

fn failed(message: &str, info: &Value) -> Finish {
    Finish::Failed {
        error: data::error(message, info),
        carried: true,
    }
}

fn say(stage: &mut dyn Stage, text: &str) -> Step {
    stage.open(Channel::Answer)?;
    stage.write(text)?;
    stage.close()
}

/// What the client sends.
impl Codex {
    /// Handles messages for `time`, or until one changes what happens next.
    fn listen(&mut self, time: Duration) {
        let end = Instant::now() + time;
        let queued = (self.queue.len(), self.steers.len());
        loop {
            match self
                .input
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    self.receive(&line);
                    let changed = queued != (self.queue.len(), self.steers.len());
                    if self.interrupted || !self.answers.is_empty() || changed {
                        return;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => return,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.closed = true;
                    return;
                }
            }
        }
    }

    fn receive(&mut self, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            eprintln!("fake agent: skipped a line that is not JSON");
            return;
        };
        let id = message.get("id").filter(|id| !id.is_null()).cloned();
        match (message["method"].as_str(), id) {
            (Some(method), Some(id)) => self.request(&id, method, &message["params"]),
            (Some("initialized"), None) => self.ready = self.answered_initialize,
            (Some(_), None) => {}
            // An answer to something asked of the client.
            (None, Some(id)) => {
                self.answers.insert(id.to_string(), message);
            }
            (None, None) => {}
        }
    }

    fn request(&mut self, id: &Value, method: &str, params: &Value) {
        if method == "initialize" {
            return self.initialize(id, params);
        }
        if !self.ready {
            return fail(id, NOT_INITIALIZED, "Not initialized");
        }
        // Codex takes this one without parameters.
        if !params.is_object() && method != "account/rateLimits/read" {
            return fail(
                id,
                INVALID_PARAMS,
                "Invalid request: params must be an object",
            );
        }
        let result = match method {
            "account/read" => Ok(self.account()),
            "model/list" => Ok(data::model_page(
                params["cursor"].as_str(),
                params["includeHidden"] == true,
                self.page,
            )),
            "config/read" => {
                let model = std::env::var("RUSTYCREW_FAKE_MODEL").ok();
                Ok(json!({ "config": { "model": model }, "origins": {} }))
            }
            "account/rateLimits/read" => Ok(json!({
                "rateLimits": rate_limits(),
                "rateLimitResetCredits": reset_credits(),
            })),
            "account/rateLimitResetCredit/consume" => Ok(consume_reset(params)),
            "thread/start" | "thread/resume" | "thread/fork" => self.open_thread(method, params),
            "turn/start" => self.start_turn(params),
            "turn/steer" => self.steer(params),
            "turn/interrupt" => self.interrupt(params),
            "thread/compact/start" if !self.old => self.start_compacting(),
            "thread/goal/get" if !self.old => Ok(json!({ "goal": self.goal_now() })),
            "thread/goal/set" if !self.old => self.set_goal(params),
            "thread/goal/clear" if !self.old => {
                let cleared = self.goal.take().is_some();
                self.background = None;
                Ok(json!({ "cleared": cleared }))
            }
            other => Err((NOT_FOUND, format!("Method not found: {other}"))),
        };
        match result {
            Ok(result) => send(&json!({ "id": id, "result": result })),
            Err((code, message)) => fail(id, code, &message),
        }
        if let Some(turn) = self.announce.take() {
            self.begin_turn(&turn);
        }
    }

    fn initialize(&mut self, id: &Value, params: &Value) {
        if self.answered_initialize {
            return fail(id, INVALID_REQUEST, "Already initialized");
        }
        let named = params["clientInfo"]["name"]
            .as_str()
            .is_some_and(|name| !name.is_empty());
        if !named || params["capabilities"]["experimentalApi"] != true {
            return fail(
                id,
                INVALID_PARAMS,
                "Invalid request: clientInfo.name and capabilities.experimentalApi are required",
            );
        }
        self.answered_initialize = true;
        send(&json!({ "id": id, "result": {
            "userAgent": "fake/0.0.0", "codexHome": "/nonexistent", "platformFamily": "unix",
            "platformOs": "linux",
        }}));
    }

    fn account(&self) -> Value {
        if self.signed_out {
            json!({ "account": null, "requiresOpenaiAuth": true })
        } else {
            json!({ "account": { "type": "apiKey" }, "requiresOpenaiAuth": false })
        }
    }

    fn open_thread(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        if self.session.is_some() {
            return Err((
                INVALID_REQUEST,
                "This connection already has a thread".to_owned(),
            ));
        }
        let session = match (method, params["threadId"].as_str()) {
            ("thread/start", _) => Session::new(),
            (_, None) => return Err((INVALID_PARAMS, "missing field `threadId`".to_owned())),
            (_, Some(id)) => {
                let found = Session::load(id).ok_or_else(|| {
                    (
                        INVALID_REQUEST,
                        format!("no rollout found for thread id {id}"),
                    )
                })?;
                if method == "thread/fork" {
                    found.fork()
                } else {
                    found
                }
            }
        };
        if let Some(model) = params["model"].as_str() {
            if !data::knows(model) {
                return Err((
                    INVALID_REQUEST,
                    format!("The model `{model}` does not exist"),
                ));
            }
            self.settings.model = model.to_owned();
        }
        self.settings.effort = data::default_effort(&self.settings.model).unwrap_or_default();
        self.thread_policy(params)?;
        self.mcp = mcp_summary(&params["config"])?;
        session.save();
        self.session = Some(session);
        let settings = self.settings.clone();
        let thread = self.thread_id();
        // Codex says it after the answer, which is no use to a client that waits for it.
        Ok(json!({
            "thread": { "id": thread, "cwd": self.cwd },
            "model": settings.model, "modelProvider": "fake", "cwd": self.cwd,
            "approvalPolicy": settings.approval, "approvalsReviewer": settings.reviewer,
            "sandbox": { "type": settings.sandbox }, "reasoningEffort": settings.effort,
            "collaborationMode": { "mode": "default" },
        }))
    }

    fn thread_policy(&mut self, params: &Value) -> Result<(), (i64, String)> {
        let pick = |key: &str, allowed: &[&str]| -> Result<Option<String>, (i64, String)> {
            match params[key].as_str() {
                None => Ok(None),
                Some(value) if allowed.contains(&value) => Ok(Some(value.to_owned())),
                Some(value) => Err((
                    INVALID_PARAMS,
                    format!("Invalid request: unknown variant `{value}` for `{key}`"),
                )),
            }
        };
        let approval = pick("approvalPolicy", &["untrusted", "on-request", "never"])?;
        let reviewer = pick("approvalsReviewer", &["user", "auto_review"])?;
        let sandbox = pick(
            "sandbox",
            &["read-only", "workspace-write", "danger-full-access"],
        )?;
        if self.managed {
            return Ok(());
        }
        let settings = &mut self.settings;
        settings.approval = approval.unwrap_or_else(|| settings.approval.clone());
        settings.reviewer = reviewer.unwrap_or_else(|| settings.reviewer.clone());
        if let Some(sandbox) = sandbox {
            settings.sandbox = camel(&sandbox);
        }
        Ok(())
    }

    fn start_turn(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let thread = self.thread_id();
        if params["threadId"].as_str() != Some(thread.as_str()) || thread.is_empty() {
            return Err((
                INVALID_REQUEST,
                format!("thread not found: {}", params["threadId"]),
            ));
        }
        if self.turn.is_some() {
            return Err((INVALID_REQUEST, "A turn is already running".to_owned()));
        }
        let prompt = self.read_input(&params["input"])?;
        self.overrides(params)?;
        self.turns += 1;
        let turn = format!("turn-{}", self.turns);
        if self.started_first {
            self.begin_turn(&turn);
        } else {
            self.announce = Some(turn.clone());
        }
        self.turn = Some(turn.clone());
        self.queue.push_back(prompt);
        Ok(json!({ "turn": { "id": turn, "status": "inProgress", "items": [], "error": null } }))
    }

    /// Settings that last from this turn on, checked as a whole before any is taken.
    fn overrides(&mut self, params: &Value) -> Result<(), (i64, String)> {
        let text = |key: &str| params[key].as_str().map(str::to_owned);
        let unknown = |key: &str, value: &str| {
            (
                INVALID_PARAMS,
                format!("Invalid request: unknown variant `{value}` for `{key}`"),
            )
        };
        let mut next = self.settings.clone();
        if let Some(approval) = text("approvalPolicy") {
            if !["untrusted", "on-request", "never"].contains(&approval.as_str()) {
                return Err(unknown("approvalPolicy", &approval));
            }
            next.approval = approval;
        }
        if let Some(reviewer) = text("approvalsReviewer") {
            if !["user", "auto_review"].contains(&reviewer.as_str()) {
                return Err(unknown("approvalsReviewer", &reviewer));
            }
            next.reviewer = reviewer;
        }
        if let Some(kind) = params["sandboxPolicy"]["type"].as_str() {
            if !["readOnly", "workspaceWrite", "dangerFullAccess"].contains(&kind) {
                return Err(unknown("sandboxPolicy", kind));
            }
            next.sandbox = kind.to_owned();
        }
        if let Some(model) = text("model") {
            if !data::knows(&model) {
                return Err((
                    INVALID_REQUEST,
                    format!("The model `{model}` does not exist"),
                ));
            }
            next.model = model;
        }
        if let Some(effort) = text("effort") {
            next.effort = effort;
        }
        let collaboration = &params["collaborationMode"];
        if !collaboration.is_null() {
            next.plans = match collaboration["mode"].as_str() {
                Some("plan") => true,
                Some("default") => false,
                other => return Err(unknown("collaborationMode", other.unwrap_or_default())),
            };
            // They win over the fields of the turn.
            let settings = &collaboration["settings"];
            let Some(model) = settings["model"].as_str() else {
                return Err((INVALID_PARAMS, "missing field `model`".to_owned()));
            };
            model.clone_into(&mut next.model);
            if let Some(effort) = settings["reasoning_effort"].as_str() {
                effort.clone_into(&mut next.effort);
            }
        }
        if !data::takes_effort(&next.model, &next.effort) {
            return Err((
                INVALID_REQUEST,
                format!(
                    "`{}` does not take the effort `{}`",
                    next.model, next.effort
                ),
            ));
        }
        if !self.managed {
            self.settings = next;
        }
        Ok(())
    }

    /// The text of what the user sent. Images are kept for `status`.
    fn read_input(&mut self, input: &Value) -> Result<String, (i64, String)> {
        let list = input.as_array().filter(|list| !list.is_empty()).ok_or((
            INVALID_PARAMS,
            "Invalid request: input must be a list with something in it".to_owned(),
        ))?;
        let mut texts = Vec::new();
        let mut images = Vec::new();
        for item in list {
            match (
                item["type"].as_str(),
                item["text"].as_str(),
                item["url"].as_str(),
            ) {
                (Some("text"), Some(text), _) => texts.push(text),
                (Some("image"), _, Some(url))
                    if url.starts_with("data:") && url.contains(";base64,") =>
                {
                    images.push(url.to_owned());
                }
                _ => {
                    return Err((
                        INVALID_PARAMS,
                        format!("Invalid request: unusable input item {item}"),
                    ));
                }
            }
        }
        self.images = images;
        Ok(texts.join("\n"))
    }

    fn steer(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        if params["threadId"].as_str() != Some(self.thread_id().as_str()) {
            return Err((
                INVALID_REQUEST,
                format!("thread not found: {}", params["threadId"]),
            ));
        }
        let Some(turn) = self.turn.clone() else {
            return Err((INVALID_REQUEST, "no active turn to steer".to_owned()));
        };
        if self.no_steer {
            return Err((INVALID_REQUEST, "this turn cannot take messages".to_owned()));
        }
        if params["expectedTurnId"].as_str() != Some(turn.as_str()) {
            return Err((
                INVALID_REQUEST,
                format!(
                    "expected active turn id {} but found {turn}",
                    params["expectedTurnId"]
                ),
            ));
        }
        let text = self.read_input(&params["input"])?;
        if let Some(session) = &mut self.session {
            session.prompts.push(text.clone());
        }
        self.steers.push_back(text);
        Ok(json!({ "turnId": turn }))
    }

    fn interrupt(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        if self.turn.is_some() && params["turnId"].as_str() == self.turn.as_deref() {
            self.interrupted = true;
        }
        Ok(json!({}))
    }

    /// Sends a request to the client and waits for its answer.
    fn ask_client(&mut self, method: &str, params: Value) -> Step<Value> {
        self.requests += 1;
        // Numbers and strings alike, and the same as the client's own: ids belong to
        // whoever sends.
        let id = if self.requests % 2 == 1 {
            json!(self.requests)
        } else {
            json!(self.requests.to_string())
        };
        send(&json!({ "id": id, "method": method, "params": params }));
        loop {
            self.listen(Duration::from_secs(3600));
            if let Some(answer) = self.answers.remove(&id.to_string()) {
                self.answers.clear();
                send(&notification(
                    "serverRequest/resolved",
                    json!({ "threadId": params["threadId"], "requestId": id }),
                ));
                return Ok(answer);
            }
            self.answers.clear();
            self.stopped()?;
        }
    }

    fn stopped(&self) -> Step {
        if self.closed {
            Err(Stop::Closed)
        } else if self.interrupted {
            Err(Stop::Interrupted)
        } else {
            Ok(())
        }
    }
}

/// What the client receives.
impl Codex {
    /// A notification about the thread that works now.
    fn event(&self, method: &str, mut params: Value) {
        let (thread, turn) = match &self.child {
            Some(child) => (child.clone(), Some("child-turn".to_owned())),
            None => (self.thread_id(), self.turn.clone()),
        };
        params["threadId"] = thread.into();
        params["turnId"] = turn.into();
        send(&notification(method, params));
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.ids += 1;
        format!("{prefix}-{}", self.ids)
    }

    fn close_message(&mut self) {
        let Some(message) = self.message.take() else {
            return;
        };
        let item = match message.channel {
            Channel::Answer => {
                json!({ "type": "agentMessage", "id": message.id, "text": message.text, "phase": null })
            }
            Channel::Thought => {
                json!({ "type": "reasoning", "id": message.id, "summary": [message.text], "content": [] })
            }
        };
        self.event("item/completed", json!({ "item": item }));
    }

    fn changes(&self, path: &str, old: Option<&str>, new: &str) -> Value {
        let full = self.cwd.join(path);
        match old {
            None => json!([{ "path": full, "kind": { "type": "add" }, "diff": new }]),
            Some(old) => json!([{
                "path": full, "kind": { "type": "update", "movePath": null },
                "diff": data::unified(old, new),
            }]),
        }
    }

    fn announce_tool(&mut self, item: Value) -> String {
        let id = item["id"].as_str().unwrap_or_default().to_owned();
        self.event("item/started", json!({ "item": item.clone() }));
        self.tools.insert(id.clone(), item);
        id
    }

    fn command_item(&mut self, command: &str) -> Value {
        let id = self.next_id("call");
        json!({
            "type": "commandExecution", "id": id, "command": command, "cwd": self.cwd,
            "status": "inProgress", "aggregatedOutput": null, "exitCode": null,
            "durationMs": null, "commandActions": [],
        })
    }

    fn approval(&self, tool: &Tool, id: &str) -> (&'static str, Value) {
        let mut params = json!({
            "threadId": self.thread_id(), "turnId": self.turn, "itemId": id,
            "availableDecisions": ["accept", "acceptForSession", "decline", "cancel"],
        });
        match tool {
            Tool::Write { .. } => {
                params["reason"] = "The fake agent wants to change a file".into();
                ("item/fileChange/requestApproval", params)
            }
            Tool::Run { command } | Tool::Find { pattern: command } => {
                params["command"] = shell(command).into();
                params["cwd"] = json!(self.cwd);
                params["reason"] = "The fake agent wants to run a command".into();
                ("item/commandExecution/requestApproval", params)
            }
        }
    }
}

impl Stage for Codex {
    fn cwd(&self) -> &Path {
        &self.cwd
    }

    fn policy(&self) -> Policy {
        let settings = &self.settings;
        let never = settings.approval == "never";
        let on_request = settings.approval == "on-request";
        Policy {
            // Patches inside the sandbox go through unless Codex is told to ask for all.
            edits: (never || on_request) && settings.sandbox != "readOnly",
            commands: never || (on_request && settings.reviewer == "auto_review"),
            planning: settings.plans,
        }
    }

    fn status(&self) -> String {
        let settings = &self.settings;
        let turns = self
            .session
            .as_ref()
            .map_or(0, |session| session.prompts.len());
        format!(
            "model={} effort={} approval={} reviewer={} sandbox={} turn={turns} mcp={} images=[{}]",
            settings.model,
            settings.effort,
            settings.approval,
            settings.reviewer,
            settings.sandbox,
            self.mcp,
            self.images.join(","),
        )
    }

    fn history(&self) -> Vec<String> {
        self.session
            .as_ref()
            .map_or_else(Vec::new, |session| session.prompts.clone())
    }

    fn pause(&mut self, time: Duration) -> Step {
        let end = Instant::now() + time;
        loop {
            self.listen(end.saturating_duration_since(Instant::now()));
            self.answers.clear();
            if let Err(stop) = self.stopped() {
                self.interrupted = false;
                return Err(stop);
            }
            if Instant::now() >= end {
                return Ok(());
            }
        }
    }

    fn steered(&mut self) -> Option<String> {
        self.steers.pop_front()
    }

    fn open(&mut self, channel: Channel) -> Step {
        let id = self.next_id("msg");
        let item = match channel {
            Channel::Answer => {
                json!({ "type": "agentMessage", "id": id, "text": "", "phase": null })
            }
            Channel::Thought => {
                json!({ "type": "reasoning", "id": id, "summary": [], "content": [] })
            }
        };
        self.event("item/started", json!({ "item": item }));
        if channel == Channel::Thought {
            self.event(
                "item/reasoning/summaryPartAdded",
                json!({ "itemId": id, "summaryIndex": 0 }),
            );
        }
        self.message = Some(Message {
            id,
            channel,
            text: String::new(),
        });
        Ok(())
    }

    fn write(&mut self, piece: &str) -> Step {
        self.turn_tokens += 1;
        let Some(message) = &mut self.message else {
            return Ok(());
        };
        message.text.push_str(piece);
        let (id, channel) = (message.id.clone(), message.channel);
        let (method, params) = match channel {
            Channel::Answer => (
                "item/agentMessage/delta",
                json!({ "itemId": id, "delta": piece }),
            ),
            Channel::Thought => (
                "item/reasoning/summaryTextDelta",
                json!({ "itemId": id, "summaryIndex": 0, "delta": piece }),
            ),
        };
        self.event(method, params);
        Ok(())
    }

    fn close(&mut self) -> Step {
        self.close_message();
        Ok(())
    }

    fn begin(&mut self, tool: &Tool) -> Step<String> {
        let item = match tool {
            Tool::Write { path, old, new } => {
                let id = self.next_id("call");
                let changes = self.changes(path, old.as_deref(), new);
                json!({ "type": "fileChange", "id": id, "changes": changes, "status": "inProgress" })
            }
            Tool::Run { command } => self.command_item(&shell(command)),
            Tool::Find { .. } => self.command_item("ls"),
        };
        self.turn_tokens += 20;
        Ok(self.announce_tool(item))
    }

    fn permit(&mut self, id: &str, tool: &Tool) -> Step<Verdict> {
        let kind = match tool {
            Tool::Write { .. } => "edit",
            Tool::Run { .. } => "command",
            Tool::Find { .. } => return Ok(Verdict::Yes),
        };
        if self.allowed.contains(kind) {
            return Ok(Verdict::Yes);
        }
        let (method, params) = self.approval(tool, id);
        let answer = self.ask_client(method, params)?;
        match answer["result"]["decision"].as_str() {
            Some("accept") => Ok(Verdict::Yes),
            Some("acceptForSession") => {
                self.allowed.insert(kind);
                Ok(Verdict::Yes)
            }
            // The user's words come as a message of their own.
            Some("decline") | None => Ok(Verdict::No(String::new())),
            Some(_) => Err(Stop::Interrupted),
        }
    }

    fn output(&mut self, id: &str, piece: &str) -> Step {
        self.event(
            "item/commandExecution/outputDelta",
            json!({ "itemId": id, "delta": piece }),
        );
        Ok(())
    }

    fn finish(&mut self, id: &str, tool: &Tool, outcome: &Outcome) -> Step {
        let Some(mut item) = self.tools.remove(id) else {
            return Ok(());
        };
        let (status, output, code) = match outcome {
            Outcome::Denied => ("declined", None, None),
            Outcome::Done { output, exit_code } if *exit_code == 0 => {
                ("completed", Some(output), Some(*exit_code))
            }
            Outcome::Done { output, exit_code } => ("failed", Some(output), Some(*exit_code)),
        };
        item["status"] = status.into();
        if let Tool::Write { .. } = tool {
            if status != "declined" {
                let changes = item["changes"].clone();
                self.event(
                    "item/fileChange/patchUpdated",
                    json!({ "itemId": id, "changes": changes }),
                );
            }
        } else {
            item["aggregatedOutput"] = output.map_or(Value::Null, |output| output.as_str().into());
            item["exitCode"] = code.map_or(Value::Null, Value::from);
            item["durationMs"] = 5.into();
        }
        self.event("item/completed", json!({ "item": item }));
        Ok(())
    }

    fn ask(&mut self, questions: &[Question]) -> Step<Option<Vec<String>>> {
        let list: Vec<Value> = questions
            .iter()
            .enumerate()
            .map(|(index, question)| {
                let options = question.options.iter().map(
                    |(label, description)| json!({ "label": label, "description": description }),
                );
                json!({
                    "id": format!("q{index}"), "header": question.header, "question": question.text,
                    "isOther": false, "isSecret": false, "options": options.collect::<Vec<_>>(),
                })
            })
            .collect();
        let id = self.next_id("ask");
        let params = json!({
            "threadId": self.thread_id(), "turnId": self.turn, "itemId": id,
            "questions": list, "isBlocking": true,
        });
        let answer = self.ask_client("item/tool/requestUserInput", params)?;
        let given = &answer["result"]["answers"];
        let chosen: Vec<String> = (0..questions.len())
            .map(|index| {
                let labels = given[format!("q{index}")]["answers"].as_array();
                let labels: Vec<&str> = labels
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                labels.join(", ")
            })
            .collect();
        if chosen.iter().all(String::is_empty) {
            return Ok(None);
        }
        Ok(Some(chosen))
    }

    fn propose(&mut self, plan: &str) -> Step<Verdict> {
        // Codex has no approval for plans: it writes them and goes on.
        let id = self.next_id("plan");
        let item = |text: &str| json!({ "type": "plan", "id": id, "text": text });
        self.event("item/started", json!({ "item": item("") }));
        self.event("item/plan/delta", json!({ "itemId": id, "delta": plan }));
        self.event("item/completed", json!({ "item": item(plan) }));
        Ok(Verdict::Yes)
    }

    fn waits_for_decision(&self) -> bool {
        !self.settings.plans
    }

    fn todo(&mut self, steps: &[(&str, Progress)]) -> Step {
        let plan: Vec<Value> = steps
            .iter()
            .map(|(step, progress)| {
                let status = match progress {
                    Progress::Pending => "pending",
                    Progress::Active => "inProgress",
                    Progress::Done => "completed",
                };
                json!({ "step": step, "status": status })
            })
            .collect();
        self.event(
            "turn/plan/updated",
            json!({ "explanation": null, "plan": plan }),
        );
        Ok(())
    }

    fn enter(&mut self, _title: &str, prompt: &str) -> Step<String> {
        let id = self.next_id("agent");
        let child = new_id();
        let item = json!({
            "type": "collabAgentToolCall", "id": id, "tool": "spawnAgent", "status": "inProgress",
            "senderThreadId": self.thread_id(), "receiverThreadIds": [child], "prompt": prompt,
            "agentsStates": {},
        });
        let id = self.announce_tool(item);
        self.child = Some(child);
        send(&notification(
            "turn/started",
            json!({ "threadId": self.child, "turn": { "id": "child-turn", "status": "inProgress", "items": [] } }),
        ));
        Ok(id)
    }

    fn leave(&mut self, id: &str, _report: &str) -> Step {
        send(&notification(
            "turn/completed",
            json!({ "threadId": self.child, "turn": {
                "id": "child-turn", "status": "completed", "items": [], "error": null } }),
        ));
        self.child = None;
        if let Some(mut item) = self.tools.remove(id) {
            item["status"] = "completed".into();
            self.event("item/completed", json!({ "item": item }));
        }
        Ok(())
    }

    fn background(&mut self) -> Step {
        self.background = Some(Instant::now() + scaled(Duration::from_millis(300)));
        Ok(())
    }

    fn compact(&mut self) -> Step {
        let id = self.next_id("compact");
        let item = json!({ "type": "contextCompaction", "id": id });
        self.event("item/started", json!({ "item": item.clone() }));
        self.event("item/completed", json!({ "item": item }));
        Ok(())
    }
}

/// How Codex shows a command: the user's shell around it, unless the quoting is hard.
fn shell(command: &str) -> String {
    if command.contains('\'') {
        command.to_owned()
    } else {
        format!("/bin/bash -lc '{command}'")
    }
}

fn camel(kebab: &str) -> String {
    let mut text = String::new();
    for (index, part) in kebab.split('-').enumerate() {
        let mut chars = part.chars();
        match (index, chars.next()) {
            (_, None) => {}
            (0, Some(first)) => text.extend(first.to_lowercase().chain(chars)),
            (_, Some(first)) => text.extend(first.to_uppercase().chain(chars)),
        }
    }
    text
}

/// Checks the MCP server a client configures, and keeps the part worth showing. The
/// token must stay out of the request and reach the process through its environment.
fn mcp_summary(config: &Value) -> Result<String, (i64, String)> {
    let Some(config) = config.as_object() else {
        return Ok("none".to_owned());
    };
    let wrong = |message: &str| Err((INVALID_PARAMS, format!("Invalid request: {message}")));
    if config
        .keys()
        .any(|key| key.contains("bearer_token") && !key.ends_with("bearer_token_env_var"))
    {
        return wrong("a token must not travel in the configuration");
    }
    let url = config
        .get("mcp_servers.rustycrew.url")
        .and_then(Value::as_str);
    let variable = config
        .get("mcp_servers.rustycrew.bearer_token_env_var")
        .and_then(Value::as_str);
    // What the settings add or turn off, as it came.
    let others: String = config
        .iter()
        .filter(|(key, _)| !key.starts_with("mcp_servers.rustycrew."))
        .map(|(key, value)| format!(" {key}={value}"))
        .collect();
    let Some(url) = url else {
        return match others.is_empty() {
            true => wrong("mcp_servers.rustycrew.url is missing"),
            false => Ok(format!("none{others}")),
        };
    };
    let present = variable
        .and_then(std::env::var_os)
        .is_some_and(|value| !value.is_empty());
    let named = variable == Some("RUSTYCREW_MCP_TOKEN");
    Ok(format!(
        "{url} token={}{others}",
        if named && present { "yes" } else { "no" }
    ))
}

fn rate_limits() -> Value {
    json!({
        "limitId": "codex", "limitName": null,
        "primary": { "usedPercent": 25, "windowDurationMins": 300, "resetsAt": 1_798_042_200 },
        "secondary": { "usedPercent": 50, "windowDurationMins": 10_080, "resetsAt": 1_798_552_800 },
    })
}

fn notification(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

/// `$RUSTYCREW_FAKE_RESETS` is the summary of the reset credits, as JSON.
fn reset_credits() -> Value {
    let summary = std::env::var("RUSTYCREW_FAKE_RESETS").ok();
    summary.map_or(Value::Null, |text| {
        serde_json::from_str(&text).unwrap_or(Value::Null)
    })
}

/// Notes what was asked in `resets.log` of the fake home, then answers
/// `$RUSTYCREW_FAKE_RESET_OUTCOME`, or ends without an answer when that is `die`.
fn consume_reset(params: &Value) -> Value {
    if let Some(home) = std::env::var_os("RUSTYCREW_FAKE_HOME") {
        let home = std::path::PathBuf::from(home);
        let log = home.join("resets.log");
        let written = std::fs::create_dir_all(&home).and_then(|()| {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)?;
            std::io::Write::write_all(&mut file, format!("{params}\n").as_bytes())
        });
        if let Err(error) = written {
            eprintln!("fake agent: {error}");
        }
    }
    let outcome = std::env::var("RUSTYCREW_FAKE_RESET_OUTCOME").unwrap_or("reset".into());
    if outcome == "die" {
        std::process::exit(3);
    }
    json!({ "outcome": outcome })
}

fn fail(id: &Value, code: i64, message: &str) {
    send(&json!({ "id": id, "error": { "code": code, "message": message } }));
}

fn send(message: &Value) {
    let mut stdout = std::io::stdout().lock();
    // Nobody reads any more when this fails, which closes stdin as well.
    let _ = writeln!(stdout, "{message}").and_then(|()| stdout.flush());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_names() {
        assert_eq!(camel("workspace-write"), "workspaceWrite");
        assert_eq!(camel("danger-full-access"), "dangerFullAccess");
        assert_eq!(camel("read-only"), "readOnly");
        assert_eq!(camel(""), "");
    }

    #[test]
    fn commands_are_shown_in_a_shell() {
        assert_eq!(shell("echo hi"), "/bin/bash -lc 'echo hi'");
        assert_eq!(shell("echo 'hi'"), "echo 'hi'");
    }

    #[test]
    fn a_token_never_travels_in_the_request() {
        assert_eq!(mcp_summary(&Value::Null), Ok("none".to_owned()));
        let leaked = json!({ "mcp_servers.rustycrew.url": "http://x", "mcp_servers.rustycrew.bearer_token": "s" });
        assert!(mcp_summary(&leaked).is_err());
        assert!(mcp_summary(&json!({})).is_err());
        let named = json!({ "mcp_servers.rustycrew.url": "http://x" });
        assert_eq!(mcp_summary(&named), Ok("http://x token=no".to_owned()));
        let others = json!({ "mcp_servers.docs.command": "npx" });
        let told = r#"none mcp_servers.docs.command="npx""#;
        assert_eq!(mcp_summary(&others), Ok(told.to_owned()));
    }
}

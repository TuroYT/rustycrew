//! The Claude Code side of the fake agent: `stream-json` with control requests.
//!
//! Frames have the shape recorded from Claude Code 2.1. `RUSTYCREW_FAKE_OLD=1` acts
//! like a version that takes the effort only at start and reports only running totals.
//! `RUSTYCREW_FAKE_MODEL` is the model that the user set in the program.
//! `RUSTYCREW_FAKE_ALLOWED` is a rule of the user that lets every command through.
//! `RUSTYCREW_FAKE_RESUME` keeps it from resuming a conversation that exists: with `crash` it
//! ends without a word, with `refuse` it says that something else is wrong, and with `lost` it
//! says that there is no such conversation once a file called `enough` is in its home.

use crate::{
    scenario::{
        Channel, End, Outcome, Policy, Progress, Question, Stage, Step, Stop, Tool, Verdict, play,
        scaled,
    },
    session::{self, Session, new_id},
};
use serde_json::{Map, Value, json};
use std::{
    collections::VecDeque,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const PRICE_PER_TOKEN: f64 = 0.00001;

pub fn run(args: &[String]) -> ExitCode {
    let options = Options::parse(args);
    let title = match title_of(args, &options) {
        Some(Ok(title)) => Some(title),
        Some(Err(error)) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
        None => None,
    };
    if let Some(id) = &options.resume
        && let Ok(how) = std::env::var("RUSTYCREW_FAKE_RESUME")
    {
        return match how.as_str() {
            "crash" => ExitCode::FAILURE,
            "lost" => {
                while !session::home().join("enough").exists() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                refuse_resume(id)
            }
            _ => refuse_start(id, "config_file_invalid", "The settings are not valid JSON"),
        };
    }
    let session = match &options.resume {
        None => Session::new(),
        Some(id) => match Session::load(id).or_else(|| Session::from_transcript(id)) {
            Some(session) if options.fork => session.fork(),
            Some(session) => session,
            None => return refuse_resume(id),
        },
    };
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            eprintln!("the working folder is not readable: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut claude = Claude::new(options, session, cwd);
    claude.title = title;
    let code = claude.serve();
    ExitCode::from(code)
}

#[derive(Debug, Default)]
struct Options {
    model: Option<String>,
    effort: Option<String>,
    mode: String,
    bypass_allowed: bool,
    resume: Option<String>,
    fork: bool,
    ultracode: bool,
    /// The MCP servers of the client besides its own, and what it turned off.
    tools: String,
    /// Where those servers came from.
    servers_file: Option<String>,
}

impl Options {
    fn parse(args: &[String]) -> Self {
        let value = |name: &str| {
            let at = args.iter().position(|arg| arg == name)?;
            args.get(at + 1).cloned()
        };
        let has = |name: &str| args.iter().any(|arg| arg == name);
        let json = |name: &str| {
            let text = value(name);
            text.and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .unwrap_or_default()
        };
        let settings = json("--settings");
        let servers_file = value("--mcp-config").filter(|config| !config.starts_with('{'));
        let servers = match &servers_file {
            Some(path) => std::fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_else(|| json!({ "mcpServers": { "unreadable": {} } })),
            None => json("--mcp-config"),
        };
        Self {
            tools: tools(&servers["mcpServers"], &settings),
            servers_file,
            model: value("--model"),
            effort: value("--effort"),
            mode: value("--permission-mode").unwrap_or_else(|| "default".to_owned()),
            bypass_allowed: has("--allow-dangerously-skip-permissions"),
            resume: value("--resume"),
            fork: has("--fork-session"),
            ultracode: settings["ultracode"] == true,
        }
    }
}

/// Empty when there is nothing to tell, so that it shows only in the tests about it. Claude Code
/// puts the value of a variable where `${NAME}` stands. Values that other programs could see are
/// told as well.
fn tools(servers: &Value, settings: &Value) -> String {
    let mut told = String::new();
    let values = |block: &Value| -> Vec<String> {
        let all = block.as_object().into_iter().flatten();
        all.filter_map(|(_, value)| value.as_str().map(str::to_owned))
            .collect()
    };
    for (name, server) in servers.as_object().into_iter().flatten() {
        if name != "rustycrew" {
            let start = match server["type"].as_str() {
                Some("http") => &server["url"],
                _ => &server["command"],
            };
            let args = server["args"].as_array().into_iter().flatten();
            let words = std::iter::once(start).chain(args);
            let words: Vec<String> = words
                .map(|word| expand(word.as_str().unwrap_or("?")))
                .collect();
            told.push_str(&format!(" {name}=[{}]", words.join(" ")));
            for secret in [values(&server["env"]), values(&server["headers"])].concat() {
                let is_shown = std::env::vars().any(|(_, value)| value.contains(&secret))
                    || std::env::args().any(|arg| arg.contains(&secret));
                if is_shown {
                    told.push_str(" secret-in-the-open");
                }
            }
        }
    }
    for denied in settings["deniedMcpServers"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let name = denied["serverName"].as_str().unwrap_or_default();
        told.push_str(&format!(" without={name}"));
    }
    for (name, state) in settings["skillOverrides"].as_object().into_iter().flatten() {
        told.push_str(&format!(
            " skill-{}={name}",
            state.as_str().unwrap_or_default()
        ));
    }
    told
}

/// Whether a file is still there after a while. A client may send its first prompt before it
/// learns that this program has started.
fn stays(file: &Path) -> bool {
    let limit = Instant::now() + Duration::from_secs(10);
    while file.exists() {
        if Instant::now() > limit {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn expand(text: &str) -> String {
    let Some((before, rest)) = text.split_once("${") else {
        return text.to_owned();
    };
    let Some((name, after)) = rest.split_once('}') else {
        return text.to_owned();
    };
    let value = std::env::var(name).unwrap_or_else(|_| format!("?{name}?"));
    format!("{before}{value}{}", expand(after))
}

/// What a session that names a thread by default answers: `$RUSTYCREW_FAKE_TITLE`. Without
/// that it fails, so that threads keep their first line in every other test. `None` for any
/// other session.
fn title_of(args: &[String], options: &Options) -> Option<Result<String, &'static str>> {
    let has = |name: &str| args.iter().any(|arg| arg == name);
    let unsaved = has("--no-session-persistence") && has("--tools=");
    (unsaved && options.model.as_deref() == Some("haiku"))
        .then(|| std::env::var("RUSTYCREW_FAKE_TITLE").map_err(|_| "no title to give"))
}

fn refuse_resume(id: &str) -> ExitCode {
    let error = format!("No conversation found with session ID: {id}");
    refuse_start(id, "resume_target_not_found", &error)
}

fn refuse_start(id: &str, reason: &str, error: &str) -> ExitCode {
    let result = json!({
        "type": "result", "subtype": "error_during_execution", "is_error": true, "num_turns": 0,
        "session_id": id, "total_cost_usd": 0, "usage": {}, "modelUsage": {}, "errors": [error],
        "startup_failure_reason": reason, "uuid": new_id(),
    });
    println!("{result}");
    eprintln!("{error}");
    ExitCode::FAILURE
}

/// The assistant message being written.
struct Message {
    id: String,
    blocks: usize,
}

struct OpenBlock {
    channel: Channel,
    text: String,
}

struct Claude {
    options: Options,
    session: Session,
    cwd: PathBuf,
    /// Whom to tell about a call before it runs.
    hook: Option<String>,
    /// The hook wants the user to be asked about the last call.
    must_ask: bool,
    /// A rule of the user lets every command through, in plan mode too.
    allowed: bool,
    old: bool,
    input: mpsc::Receiver<String>,
    closed: bool,
    interrupted: bool,
    /// User messages not read by the model yet.
    queue: VecDeque<String>,
    /// The latest answer to a permission request.
    answer: Option<(String, Value)>,
    message: Option<Message>,
    block: Option<OpenBlock>,
    /// The subagent call that everything belongs to.
    parent: Option<String>,
    /// Tool calls without a result.
    open_tools: Vec<String>,
    /// Task ids and what they show.
    tasks: Vec<(String, Progress)>,
    /// When the background task ends, its id and the call that began it.
    background: Option<(Instant, &'static str, String)>,
    /// Commands left running until the process ends.
    servers: Vec<String>,
    turn_tokens: u64,
    results: u64,
    /// What it answers when it was started to name a thread.
    title: Option<String>,
}

impl Claude {
    fn new(options: Options, session: Session, cwd: PathBuf) -> Self {
        let (tx, input) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Self {
            options,
            session,
            cwd,
            hook: None,
            must_ask: false,
            allowed: std::env::var_os("RUSTYCREW_FAKE_ALLOWED").is_some(),
            old: std::env::var_os("RUSTYCREW_FAKE_OLD").is_some(),
            input,
            closed: false,
            interrupted: false,
            queue: VecDeque::new(),
            answer: None,
            message: None,
            block: None,
            parent: None,
            open_tools: Vec::new(),
            tasks: Vec::new(),
            background: None,
            servers: Vec::new(),
            turn_tokens: 0,
            results: 0,
            title: None,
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
            let due = self.background.as_ref().map(|(due, ..)| *due);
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
        self.session.prompts.push(prompt.to_owned());
        self.session.save();
        self.start_turn();
        let end = match prompt.trim() {
            _ if self.title.is_some() => {
                let title = self.title.clone().unwrap_or_default();
                self.local_answer(&title)
            }
            "/context" => self.local_answer("## Context Usage\n\n**Tokens:** 23k / 400k (6%)"),
            "/compact" => self.compact().map(|()| End::Done),
            _ => play(self, prompt),
        };
        match end {
            Ok(End::Done) => self.end_turn(None),
            Ok(End::Failed(error)) => {
                self.end_message("end_turn");
                self.synthetic(&error, Some("server_error"));
                self.end_turn(Some(&error));
            }
            Ok(End::Limited(error)) => {
                self.end_message("end_turn");
                self.synthetic(&error, Some("rate_limit"));
                let now = SystemTime::now().duration_since(UNIX_EPOCH);
                let now = now.unwrap_or_default().as_secs();
                self.rate_limits(1.0, now + 3 * 60 * 60);
                self.report(Some(&error));
            }
            Ok(End::Crash) => {
                eprintln!("fake agent: crashed as asked");
                print!("{{\"type\":\"assistant\",\"mess");
                let _ = std::io::stdout().flush();
                return Some(3);
            }
            Err(Stop::Interrupted) => self.abort_turn(),
            Err(Stop::Closed) => return Some(1),
        }
        None
    }

    fn start_turn(&mut self) {
        self.turn_tokens = 0;
        let terminal = ["doctor"];
        let commands: Vec<Value> = commands().iter().map(|c| c["name"].clone()).collect();
        self.emit(json!({
            "type": "system", "subtype": "init", "cwd": self.cwd, "model": self.model(),
            "tools": ["Task", "AskUserQuestion", "Bash", "Edit", "ExitPlanMode", "Glob", "TaskCreate", "TaskUpdate", "Write"],
            "mcp_servers": [], "permissionMode": self.options.mode, "slash_commands": commands,
            "terminal_slash_commands": terminal, "claude_code_version": env!("CARGO_PKG_VERSION"),
        }));
        self.emit(json!({ "type": "system", "subtype": "status", "status": "requesting" }));
    }

    fn end_turn(&mut self, error: Option<&str>) {
        self.end_message("end_turn");
        self.rate_limits(0.25, 1_798_042_200);
        self.report(error);
    }

    fn rate_limits(&mut self, used: f64, resets_at: u64) {
        let status = if used < 1.0 { "allowed" } else { "rejected" };
        self.emit(json!({
            "type": "rate_limit_event",
            "rate_limit_info": {
                "status": status, "rateLimitType": "five_hour", "resetsAt": resets_at,
                "unifiedWindows": {
                    "five_hour": { "utilization": used, "resetsAt": resets_at, "status": status },
                    "seven_day": { "utilization": 0.5, "resetsAt": 1_798_552_800, "status": "allowed" },
                },
            },
        }));
    }

    /// The last frame of a turn.
    fn report(&mut self, error: Option<&str>) {
        let mut result = json!({
            "subtype": "success", "is_error": error.is_some(), "terminal_reason": "completed",
            "stop_reason": "end_turn", "result": error.unwrap_or("Done."),
        });
        if error.is_some() {
            result["terminal_reason"] = "api_error".into();
        }
        self.result(result);
    }

    fn abort_turn(&mut self) {
        self.interrupted = false;
        self.block = None;
        self.message = None;
        let reason = if self.open_tools.is_empty() {
            "aborted_streaming"
        } else {
            "aborted_tools"
        };
        for id in std::mem::take(&mut self.open_tools) {
            let text = "The user doesn't want to proceed with this tool use.";
            self.tool_result(&id, text, true, json!(format!("Error: {text}")));
        }
        self.parent = None;
        self.emit(json!({
            "type": "user",
            "message": { "role": "user", "content": [{ "type": "text", "text": "[Request interrupted by user]" }] },
        }));
        self.result(json!({
            "subtype": "error_during_execution", "is_error": true, "terminal_reason": reason,
            "stop_reason": null, "errors": ["[ede_diagnostic] result_type=user"],
        }));
    }

    fn result(&mut self, mut result: Value) {
        let usage = |tokens: u64, cost: f64| {
            json!({ self.model(): {
                "inputTokens": 4, "outputTokens": tokens, "cacheReadInputTokens": 100,
                "cacheCreationInputTokens": 10, "costUSD": cost, "contextWindow": 1_000_000,
            }})
        };
        let cost = cost(self.turn_tokens);
        let total = self.session.output_tokens + self.turn_tokens;
        let more = json!({
            "type": "result", "num_turns": 1, "duration_ms": 10, "permission_denials": [],
            "total_cost_usd": self.session.cost + cost,
            "usage": {
                "input_tokens": 4, "output_tokens": self.turn_tokens,
                "cache_read_input_tokens": 100, "cache_creation_input_tokens": 10,
            },
            "modelUsage": usage(total, self.session.cost + cost),
            "result_index": self.results,
        });
        merge(&mut result, more);
        if !self.old {
            result["queued_turn_count"] = self.queue.len().into();
            result["model_usage_since_last_result"] = usage(self.turn_tokens, cost);
        }
        self.session.cost += cost;
        self.session.output_tokens = total;
        self.session.save();
        self.results += 1;
        self.emit(result);
    }

    fn background_turn(&mut self) {
        let Some((_, task, id)) = self.background.take() else {
            return;
        };
        self.emit(json!({
            "type": "system", "subtype": "task_notification", "task_id": task, "tool_use_id": id,
            "status": "completed", "output_file": "", "summary": "The task finished",
        }));
        self.list_tasks();
        self.start_turn();
        let told = self
            .open(Channel::Answer)
            .and_then(|()| self.write("The background task is done."))
            .and_then(|()| self.close());
        match told {
            Ok(()) => self.end_turn(None),
            Err(_) => self.abort_turn(),
        }
    }

    fn task_started(&mut self, task: &str, kind: &str, call: &str) {
        self.emit(json!({
            "type": "system", "subtype": "task_started", "task_id": task, "task_type": kind,
            "tool_use_id": call, "description": "Task", "is_backgrounded": true,
        }));
    }

    /// Every task that runs in the background now.
    fn list_tasks(&mut self) {
        let agent = self.background.as_ref().map(|(_, task, _)| *task);
        let tasks: Vec<Value> = agent
            .into_iter()
            .chain(self.servers.iter().map(String::as_str))
            .map(|task| json!({ "task_id": task }))
            .collect();
        self.emit(json!({
            "type": "system", "subtype": "background_tasks_changed", "tasks": tasks,
        }));
    }

    /// The answer of a command that does not involve the model.
    fn local_answer(&mut self, text: &str) -> Step<End> {
        self.synthetic(text, None);
        Ok(End::Done)
    }

    fn synthetic(&mut self, text: &str, error: Option<&str>) {
        let mut frame = json!({
            "type": "assistant",
            "message": {
                "id": new_id(), "type": "message", "role": "assistant", "model": "<synthetic>",
                "content": [{ "type": "text", "text": text }], "stop_reason": "end_turn",
            },
        });
        if let Some(error) = error {
            frame["error"] = error.into();
        }
        self.emit(frame);
    }

    fn model(&self) -> String {
        match self.options.model.as_deref() {
            None => std::env::var("RUSTYCREW_FAKE_MODEL")
                .unwrap_or_else(|_| "claude-fake-large".to_owned()),
            Some(model) if model.starts_with("claude-") => model.to_owned(),
            Some(model) => format!("claude-fake-{model}"),
        }
    }
}

/// What the client sends.
impl Claude {
    /// Handles messages for `time`, or until one changes what happens next.
    fn listen(&mut self, time: Duration) {
        let end = Instant::now() + time;
        let queued = self.queue.len();
        loop {
            match self
                .input
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    self.receive(&line);
                    if self.interrupted || self.answer.is_some() || self.queue.len() != queued {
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
        let Ok(frame) = serde_json::from_str::<Value>(line) else {
            eprintln!("fake agent: skipped a line that is not JSON");
            return;
        };
        match frame["type"].as_str() {
            Some("user") => self.queue.push_back(text_of(&frame["message"]["content"])),
            Some("control_request") => {
                let id = frame["request_id"].as_str().unwrap_or_default().to_owned();
                self.control(&id, &frame["request"]);
            }
            Some("control_response") => {
                let response = &frame["response"];
                let id = response["request_id"].as_str().unwrap_or_default();
                self.answer = Some((id.to_owned(), response["response"].clone()));
            }
            _ => {}
        }
    }

    fn control(&mut self, id: &str, request: &Value) {
        let text = |key: &str| request[key].as_str().map(str::to_owned);
        let subtype = request["subtype"].as_str().unwrap_or_default();
        let answer = match subtype {
            "initialize" => {
                let hook = &request["hooks"]["PreToolUse"][0];
                self.hook = hook["hookCallbackIds"][0].as_str().map(str::to_owned);
                Ok(json!({
                "commands": commands(), "models": models(), "agents": [], "output_style": "default",
                "claude_code_version": env!("CARGO_PKG_VERSION"), "session_state": "idle",
                "current_permission_mode": self.options.mode,
                }))
            }
            "set_model" => match text("model") {
                Some(model)
                    if !models().iter().any(|known| {
                        known["value"] == model.as_str() || known["resolvedModel"] == model.as_str()
                    }) =>
                {
                    Err(format!("Model '{model}' not found"))
                }
                model => {
                    self.options.model = model;
                    Ok(json!({ "model": self.model() }))
                }
            },
            "set_permission_mode" => match text("mode").unwrap_or_default() {
                mode if mode == "bypassPermissions" && !self.options.bypass_allowed => {
                    Err("Cannot set permission mode to bypassPermissions because the session was not launched with --dangerously-skip-permissions".to_owned())
                }
                mode => {
                    self.options.mode.clone_from(&mode);
                    Ok(json!({ "mode": mode }))
                }
            },
            "apply_flag_settings" if !self.old => {
                let effort = &request["settings"]["effortLevel"];
                self.options.effort = effort.as_str().map(str::to_owned);
                if let Some(on) = request["settings"]["ultracode"].as_bool() {
                    self.options.ultracode = on;
                }
                Ok(Value::Null)
            }
            "get_settings" => {
                let mut applied = json!({ "model": self.model() });
                // Older versions do not have it, and only some models can follow it.
                if !self.old {
                    let off = std::env::var_os("RUSTYCREW_FAKE_NO_ULTRACODE").is_some();
                    let available = !off && self.model().ends_with("deep");
                    applied["ultracodeAvailable"] = available.into();
                    applied["ultracodeRequested"] = self.options.ultracode.into();
                    applied["ultracode"] = (available && self.options.ultracode).into();
                }
                Ok(json!({ "effective": {}, "applied": applied }))
            }
            "get_context_usage" => {
                let used = 20_000 + self.session.output_tokens;
                Ok(json!({ "totalTokens": used, "maxTokens": 400_000, "percentage": 5 }))
            }
            "set_max_thinking_tokens" => Ok(Value::Null),
            "interrupt" => {
                self.interrupted = true;
                if request["cancel_queued"] == true {
                    self.queue.clear();
                }
                Ok(json!({ "still_queued": [] }))
            }
            other => Err(format!("Unsupported control request subtype: {other}")),
        };
        let response = match answer {
            Ok(answer) => {
                json!({ "subtype": "success", "request_id": id, "response": answer })
            }
            Err(error) => json!({ "subtype": "error", "request_id": id, "error": error }),
        };
        send(&json!({ "type": "control_response", "response": response }));
        if subtype == "set_permission_mode" {
            self.tell_mode();
        }
    }

    fn tell_mode(&mut self) {
        let mode = self.options.mode.clone();
        self.emit(json!({
            "type": "system", "subtype": "status", "status": null, "permissionMode": mode,
        }));
    }

    /// Sends a permission request and waits for its answer.
    fn request(&mut self, tool: &str, id: &str, input: &Value, hint: Value) -> Step<Value> {
        let mut request = json!({
            "subtype": "can_use_tool", "tool_name": tool, "display_name": tool,
            "input": input, "tool_use_id": id,
        });
        merge(&mut request, hint);
        let answer = self.ask_client(&request)?;
        self.apply_permissions(&answer["updatedPermissions"]);
        Ok(answer)
    }

    fn ask_client(&mut self, request: &Value) -> Step<Value> {
        let request_id = new_id();
        send(&json!({ "type": "control_request", "request_id": request_id, "request": request }));
        loop {
            self.listen(Duration::from_secs(3600));
            if let Some((_, answer)) = self.answer.take().filter(|(id, _)| *id == request_id) {
                return Ok(answer);
            }
            if let Err(stop) = self.stopped() {
                send(&json!({ "type": "control_cancel_request", "request_id": request_id }));
                return Err(stop);
            }
        }
    }

    fn apply_permissions(&mut self, updates: &Value) {
        for update in updates.as_array().into_iter().flatten() {
            if update["type"] == "setMode"
                && let Some(mode) = update["mode"].as_str()
            {
                self.options.mode = mode.to_owned();
                self.tell_mode();
            }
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
impl Claude {
    /// Adds what every frame carries.
    fn emit(&mut self, mut frame: Value) {
        let parent = self.parent.clone();
        let common = json!({ "session_id": self.session.id, "uuid": new_id() });
        merge(&mut frame, common);
        if matches!(
            frame["type"].as_str(),
            Some("assistant" | "user" | "stream_event")
        ) {
            frame["parent_tool_use_id"] = parent.into();
        }
        send(&frame);
    }

    fn stream(&mut self, event: Value) {
        // Subagents only send complete messages.
        if self.parent.is_none() {
            self.emit(json!({ "type": "stream_event", "event": event }));
        }
    }

    /// The current message, started if needed. Returns its id and the next block's index.
    fn message(&mut self) -> (String, usize) {
        if self.message.is_none() {
            let id = format!("msg_{}", new_id());
            self.stream(json!({
                "type": "message_start",
                "message": {
                    "model": self.model(), "id": id, "type": "message", "role": "assistant",
                    "content": [], "stop_reason": null, "usage": { "input_tokens": 2, "output_tokens": 1 },
                },
            }));
            self.message = Some(Message { id, blocks: 0 });
        }
        self.message
            .as_ref()
            .map(|message| (message.id.clone(), message.blocks))
            .unwrap_or_default()
    }

    /// The complete block, then the end of its stream.
    fn end_block(&mut self, block: Value) {
        let (id, index) = self.message();
        self.emit(json!({
            "type": "assistant",
            "message": {
                "model": self.model(), "id": id, "type": "message", "role": "assistant",
                "content": [block], "stop_reason": null,
            },
        }));
        self.stream(json!({ "type": "content_block_stop", "index": index }));
        if let Some(message) = &mut self.message {
            message.blocks += 1;
        }
    }

    fn end_message(&mut self, reason: &str) {
        if self.message.is_some() {
            self.stream(json!({
                "type": "message_delta", "delta": { "stop_reason": reason },
                "usage": { "output_tokens": self.turn_tokens },
            }));
            self.stream(json!({ "type": "message_stop" }));
            self.message = None;
        }
    }

    fn tool_use(&mut self, name: &str, input: &Value) -> String {
        let id = format!("toolu_{}", new_id().replace('-', ""));
        let (_, index) = self.message();
        let block = |input: Value| json!({ "type": "tool_use", "id": id, "name": name, "input": input, "caller": { "type": "direct" } });
        self.stream(json!({
            "type": "content_block_start", "index": index, "content_block": block(json!({})),
        }));
        let text = input.to_string();
        let middle = text
            .char_indices()
            .nth(text.chars().count() / 2)
            .map_or(0, |(at, _)| at);
        for piece in ["", &text[..middle], &text[middle..]] {
            self.stream(json!({
                "type": "content_block_delta", "index": index,
                "delta": { "type": "input_json_delta", "partial_json": piece },
            }));
        }
        self.end_block(block(input.clone()));
        self.end_message("tool_use");
        self.turn_tokens += 20;
        self.open_tools.push(id.clone());
        id
    }

    fn tool_result(&mut self, id: &str, content: impl Into<Value>, failed: bool, result: Value) {
        self.open_tools.retain(|open| open != id);
        self.emit(json!({
            "type": "user",
            "message": { "role": "user", "content": [{
                "tool_use_id": id, "type": "tool_result", "content": content.into(), "is_error": failed,
            }]},
            "tool_use_result": result,
        }));
    }

    fn refused(&mut self, id: &str, message: &str) {
        self.tool_result(id, message, true, json!(format!("Error: {message}")));
    }
}

impl Stage for Claude {
    fn cwd(&self) -> &Path {
        &self.cwd
    }

    fn policy(&self) -> Policy {
        let mode = self.options.mode.as_str();
        Policy {
            edits: matches!(mode, "acceptEdits" | "auto" | "bypassPermissions"),
            commands: !self.must_ask
                && (self.allowed || matches!(mode, "auto" | "bypassPermissions")),
            planning: mode == "plan",
        }
    }

    fn status(&self) -> String {
        format!(
            "model={} effort={} mode={} turn={}{}{}",
            self.options.model.as_deref().unwrap_or("default"),
            self.options.effort.as_deref().unwrap_or("default"),
            self.options.mode,
            self.session.prompts.len(),
            self.options.tools,
            match &self.options.servers_file {
                Some(file) if stays(Path::new(file)) => " servers-file-left",
                _ => "",
            },
        )
    }

    fn history(&self) -> Vec<String> {
        self.session.prompts.clone()
    }

    fn pause(&mut self, time: Duration) -> Step {
        let end = Instant::now() + time;
        loop {
            self.listen(end.saturating_duration_since(Instant::now()));
            self.answer = None;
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
        self.queue.pop_front()
    }

    fn open(&mut self, channel: Channel) -> Step {
        let (_, index) = self.message();
        let block = match channel {
            Channel::Answer => json!({ "type": "text", "text": "" }),
            Channel::Thought => json!({ "type": "thinking", "thinking": "", "signature": "" }),
        };
        self.stream(
            json!({ "type": "content_block_start", "index": index, "content_block": block }),
        );
        self.block = Some(OpenBlock {
            channel,
            text: String::new(),
        });
        Ok(())
    }

    fn write(&mut self, piece: &str) -> Step {
        let (_, index) = self.message();
        self.turn_tokens += 1;
        let Some(block) = &mut self.block else {
            return Ok(());
        };
        block.text.push_str(piece);
        let delta = match block.channel {
            Channel::Answer => json!({ "type": "text_delta", "text": piece }),
            Channel::Thought => json!({ "type": "thinking_delta", "thinking": piece }),
        };
        self.stream(json!({ "type": "content_block_delta", "index": index, "delta": delta }));
        Ok(())
    }

    fn close(&mut self) -> Step {
        if let Some(block) = self.block.take() {
            self.end_block(match block.channel {
                Channel::Answer => json!({ "type": "text", "text": block.text }),
                Channel::Thought => {
                    json!({ "type": "thinking", "thinking": block.text, "signature": "" })
                }
            });
        }
        Ok(())
    }

    fn begin(&mut self, tool: &Tool) -> Step<String> {
        let (name, input) = self.native(tool);
        let id = self.tool_use(name, &input);
        self.must_ask = false;
        if let Some(hook) = self.hook.clone() {
            let answer = self.ask_client(&json!({
                "subtype": "hook_callback", "callback_id": hook, "tool_use_id": id,
                "input": {
                    "hook_event_name": "PreToolUse", "cwd": self.cwd, "tool_name": name,
                    "tool_input": input, "tool_use_id": id, "permission_mode": self.options.mode,
                },
            }))?;
            self.must_ask = answer["hookSpecificOutput"]["permissionDecision"] == "ask";
        }
        Ok(id)
    }

    fn permit(&mut self, id: &str, tool: &Tool) -> Step<Verdict> {
        let (name, input) = self.native(tool);
        let hint = match tool {
            Tool::Run { command } => json!({ "permission_suggestions": [{
                "type": "addRules", "behavior": "allow", "destination": "localSettings",
                "rules": [{ "toolName": "Bash", "ruleContent": command }],
            }]}),
            Tool::Write { path, .. } => json!({ "description": path, "permission_suggestions": [
                { "type": "setMode", "mode": "acceptEdits", "destination": "session" },
            ]}),
            Tool::Find { .. } => json!({}),
        };
        let answer = self.request(name, id, &input, hint)?;
        Ok(verdict(&answer))
    }

    fn finish(&mut self, id: &str, tool: &Tool, outcome: &Outcome) -> Step {
        let (output, exit_code) = match outcome {
            Outcome::Denied => {
                self.refused(id, "The user declined this tool use.");
                return Ok(());
            }
            Outcome::Done { output, exit_code } => (output, *exit_code),
        };
        let failed = exit_code != 0;
        match tool {
            Tool::Run { .. } if failed => {
                let text = format!("Exit code {exit_code}\n{output}");
                self.tool_result(id, text.as_str(), true, json!(format!("Error: {text}")));
            }
            Tool::Run { .. } => {
                let text = output.trim_end();
                let result =
                    json!({ "stdout": text, "stderr": "", "interrupted": false, "isImage": false });
                let told = match text {
                    "" => "(Bash completed with no output)",
                    text => text,
                };
                self.tool_result(id, told, false, result);
            }
            Tool::Write { .. } if failed => {
                let text = format!("<tool_use_error>{output}</tool_use_error>");
                self.tool_result(id, text, true, json!(format!("Error: {output}")));
            }
            Tool::Write { path, old, new } => {
                let result = write_result(&self.cwd.join(path), old.as_deref(), new);
                self.tool_result(id, output.as_str(), false, result);
            }
            Tool::Find { .. } => {
                let blocks = json!([{ "type": "text", "text": output }]);
                self.tool_result(
                    id,
                    blocks,
                    false,
                    json!({ "numFiles": output.lines().count() }),
                );
            }
        }
        Ok(())
    }

    fn ask(&mut self, questions: &[Question]) -> Step<Option<Vec<String>>> {
        let list: Vec<Value> = questions
            .iter()
            .map(|question| {
                let options = question.options.iter().map(
                    |(label, description)| json!({ "label": label, "description": description }),
                );
                json!({
                    "question": question.text, "header": question.header,
                    "options": options.collect::<Vec<_>>(), "multiSelect": question.multiple,
                })
            })
            .collect();
        let input = json!({ "questions": list });
        let id = self.tool_use("AskUserQuestion", &input);
        let hint = json!({ "requires_user_interaction": true });
        let answer = self.request("AskUserQuestion", &id, &input, hint)?;
        if let Verdict::No(message) = verdict(&answer) {
            self.refused(&id, &message);
            return Ok(None);
        }
        let given = answer["updatedInput"]["answers"].clone();
        let chosen = questions
            .iter()
            .map(|question| {
                given[question.text]
                    .as_str()
                    .unwrap_or("nothing")
                    .to_owned()
            })
            .collect();
        let text = format!("The user answered: {given}");
        self.tool_result(
            &id,
            text,
            false,
            json!({ "questions": list, "answers": given }),
        );
        Ok(Some(chosen))
    }

    fn propose(&mut self, plan: &str) -> Step<Verdict> {
        // The tool takes no plan: Claude Code adds it to the permission request.
        let id = self.tool_use("ExitPlanMode", &json!({}));
        let hint = json!({ "requires_user_interaction": true });
        let answer = self.request("ExitPlanMode", &id, &json!({ "plan": plan }), hint)?;
        let verdict = verdict(&answer);
        match &verdict {
            Verdict::Yes => {
                if self.options.mode == "plan" {
                    self.options.mode = "default".to_owned();
                    self.tell_mode();
                }
                let text = "User has approved your plan. You can now start coding.";
                self.tool_result(&id, text, false, json!({ "plan": plan }));
            }
            Verdict::No(message) => self.refused(&id, message),
        }
        Ok(verdict)
    }

    fn todo(&mut self, steps: &[(&str, Progress)]) -> Step {
        if self.tasks.len() != steps.len() {
            self.tasks.clear();
            for (index, (text, _)) in steps.iter().enumerate() {
                let task = (index + 1).to_string();
                let input = json!({ "subject": text, "description": text });
                let id = self.tool_use("TaskCreate", &input);
                let output = format!("Task #{task} created successfully: {text}");
                let result = json!({ "task": { "id": task, "subject": text } });
                self.tool_result(&id, output, false, result);
                self.tasks.push((task, Progress::Pending));
            }
        }
        for (index, (_, progress)) in steps.iter().enumerate() {
            let (task, known) = self.tasks[index].clone();
            if known == *progress {
                continue;
            }
            let status = match progress {
                Progress::Pending => "pending",
                Progress::Active => "in_progress",
                Progress::Done => "completed",
            };
            let id = self.tool_use("TaskUpdate", &json!({ "taskId": task, "status": status }));
            let result = json!({ "success": true, "taskId": task, "updatedFields": ["status"] });
            self.tool_result(&id, format!("Updated task #{task} status"), false, result);
            self.tasks[index].1 = *progress;
        }
        Ok(())
    }

    fn enter(&mut self, title: &str, prompt: &str) -> Step<String> {
        let input = json!({ "description": title, "prompt": prompt, "subagent_type": "Explore" });
        let id = self.tool_use("Agent", &input);
        self.parent = Some(id.clone());
        Ok(id)
    }

    fn leave(&mut self, id: &str, report: &str) -> Step {
        self.message = None;
        self.parent = None;
        let report = json!({ "type": "text", "text": report });
        let trailer =
            json!({ "type": "text", "text": "agentId: a1 (use SendMessage to continue)" });
        let result = json!({ "status": "completed", "agentId": "a1", "content": [report] });
        self.tool_result(id, json!([report, trailer]), false, result);
        Ok(())
    }

    fn background(&mut self) -> Step {
        let input = json!({ "command": "sleep 1", "run_in_background": true });
        let id = self.tool_use("Bash", &input);
        let result =
            json!({ "stdout": "", "stderr": "", "interrupted": false, "backgroundTaskId": "b1" });
        self.task_started("b1", "local_bash", &id);
        self.tool_result(
            &id,
            "Command running in background with ID: b1. Output is being written to: \
             /nowhere/tasks/b1.output. You will be notified when it completes.",
            false,
            result,
        );
        let due = Instant::now() + scaled(Duration::from_millis(1000));
        self.background = Some((due, "b1", id));
        self.list_tasks();
        Ok(())
    }

    fn background_agent(&mut self, resumed: bool) -> Step {
        let (name, input, result) = if resumed {
            (
                "SendMessage",
                json!({ "to": "a7", "summary": "Look again", "message": "Look again" }),
                json!({ "success": true, "resumedAgentId": "a7" }),
            )
        } else {
            (
                "Agent",
                json!({ "description": "Look around", "prompt": "Look around",
                    "subagent_type": "Explore", "run_in_background": true }),
                json!({ "status": "async_launched", "agentId": "a7" }),
            )
        };
        let id = self.tool_use(name, &input);
        self.task_started("a7", "local_agent", &id);
        self.tool_result(&id, "The agent works in the background.", false, result);
        let due = Instant::now() + scaled(Duration::from_millis(1500));
        self.background = Some((due, "a7", id));
        self.list_tasks();
        Ok(())
    }

    fn server(&mut self) -> Step {
        let input = json!({ "command": "npm run dev", "run_in_background": true });
        let id = self.tool_use("Bash", &input);
        self.task_started("s1", "local_bash", &id);
        let result =
            json!({ "stdout": "", "stderr": "", "interrupted": false, "backgroundTaskId": "s1" });
        self.tool_result(
            &id,
            "Command running in background with ID: s1. Output is being written to: \
             /nowhere/tasks/s1.output. You will be notified when it completes.",
            false,
            result,
        );
        self.servers.push("s1".to_owned());
        self.list_tasks();
        Ok(())
    }

    fn compact(&mut self) -> Step {
        self.emit(json!({ "type": "system", "subtype": "status", "status": "compacting" }));
        self.pause(scaled(Duration::from_millis(300)))?;
        self.emit(json!({
            "type": "system", "subtype": "compact_boundary",
            "compact_metadata": { "trigger": "manual", "pre_tokens": 20_000 },
        }));
        Ok(())
    }
}

impl Claude {
    fn native(&self, tool: &Tool) -> (&'static str, Value) {
        match tool {
            Tool::Run { command } => (
                "Bash",
                json!({ "command": command, "description": "Run a command" }),
            ),
            Tool::Find { pattern } => ("Glob", json!({ "pattern": pattern })),
            Tool::Write { path, old, new } => {
                let file = self.cwd.join(path);
                let last = old.as_deref().and_then(|old| old.lines().last());
                match (old, last) {
                    (Some(old), Some(last)) if new.starts_with(old.as_str()) => {
                        let added = &new[old.len()..];
                        // Only the end of the file is replaced: `last` may occur before.
                        let context = if old.matches(last).count() == 1 {
                            last
                        } else {
                            old
                        };
                        let kept = if old.ends_with('\n') { "\n" } else { "" };
                        let context = context.trim_end_matches('\n');
                        (
                            "Edit",
                            json!({
                                "file_path": file, "replace_all": false,
                                "old_string": format!("{context}{kept}"),
                                "new_string": format!("{context}{kept}{added}"),
                            }),
                        )
                    }
                    _ => ("Write", json!({ "file_path": file, "content": new })),
                }
            }
        }
    }
}

fn verdict(answer: &Value) -> Verdict {
    if answer["behavior"] == "allow" {
        return Verdict::Yes;
    }
    let message = answer["message"].as_str().unwrap_or_default();
    Verdict::No(message.to_owned())
}

/// The structured result of a write that only added lines at the end, or a new file.
fn write_result(path: &Path, old: Option<&str>, new: &str) -> Value {
    let Some(old) = old else {
        return json!({
            "type": "create", "filePath": path, "content": new, "structuredPatch": [],
            "originalFile": null, "userModified": false,
        });
    };
    let before = old.lines().count();
    let context = before.min(3);
    let start = before - context + 1;
    let kept = old
        .lines()
        .skip(before - context)
        .map(|line| format!(" {line}"));
    let added = new.lines().skip(before).map(|line| format!("+{line}"));
    let lines: Vec<String> = kept.chain(added).collect();
    json!({
        "filePath": path, "originalFile": old, "userModified": false, "replaceAll": false,
        "structuredPatch": [{
            "oldStart": start, "oldLines": context, "newStart": start, "newLines": lines.len(),
            "lines": lines,
        }],
    })
}

fn models() -> Vec<Value> {
    let model = |value: &str, resolved: &str, name: &str, efforts: &[&str]| {
        json!({
            "value": value, "resolvedModel": resolved, "displayName": name,
            "description": "Costs nothing", "supportsEffort": !efforts.is_empty(),
            "supportedEffortLevels": efforts, "supportsAutoMode": true,
        })
    };
    let efforts = ["low", "medium", "high"];
    vec![
        model(
            "default",
            "claude-fake-large",
            "Default (recommended)",
            &efforts,
        ),
        model("large", "claude-fake-large", "Fake Large", &efforts),
        model(
            "deep",
            "claude-fake-deep",
            "Fake Deep",
            &["low", "high", "xhigh"],
        ),
        model("small", "claude-fake-small", "Fake Small", &[]),
    ]
}

fn commands() -> Vec<Value> {
    let command = |name: &str, description: &str, hint: &str| json!({ "name": name, "description": description, "argumentHint": hint, "builtin": true });
    vec![
        command("compact", "Free up context", "<optional instructions>"),
        command("context", "Show what fills the context", ""),
        command("doctor", "Check the installation", ""),
    ]
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        content => content
            .as_array()
            .into_iter()
            .flatten()
            .map(|block| match block["text"].as_str() {
                Some(text) => text.to_owned(),
                None => format!("[{}]", block["type"].as_str().unwrap_or("block")),
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn cost(tokens: u64) -> f64 {
    f64::from(u32::try_from(tokens).unwrap_or(u32::MAX)) * PRICE_PER_TOKEN
}

fn merge(into: &mut Value, from: Value) {
    if let (Value::Object(into), Value::Object(from)) = (into, from) {
        let from: Map<String, Value> = from;
        into.extend(from);
    }
}

fn send(frame: &Value) {
    let mut stdout = std::io::stdout().lock();
    // Nobody reads any more when this fails, which closes stdin as well.
    let _ = writeln!(stdout, "{frame}").and_then(|()| stdout.flush());
}

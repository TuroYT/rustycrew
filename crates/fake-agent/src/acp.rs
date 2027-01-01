//! The Agent Client Protocol side of the fake agent.
//!
//! `RUSTYCREW_FAKE_ACP` holds comma separated flags that make it behave like agents
//! that differ from the default one:
//!
//! - `legacy`: `models` and `modes` instead of config options, set with `session/set_model`
//!   and `session/set_mode`
//! - `no-resume`: sessions reopen with `session/load` only, which replays the history
//! - `no-load`: sessions cannot be reopened
//! - `refuse-load`: reopening a session fails without a useful reason
//! - `no-image`, `no-http`: no images in prompts, no MCP servers over HTTP
//! - `auth`, `auth-prompt`: `session/new`, respectively `session/prompt`, ask to sign in
//! - `bad-version`: answers `initialize` with protocol version 2
//! - `error-on-cancel`: answers a cancelled prompt with an error, as many agents do
//! - `usage`: reports token counts when a prompt ends
//! - `swap-labels`: permission options whose names say the opposite of their kinds
//! - `once-only`, `no-reject`: permission requests without an `allow_always`, a reject option
//! - `copilot`: calls itself Copilot and names its modes by URL
//! - `lost-session`: every prompt fails as Copilot does once it lost its session
//!
//! Two more words in a prompt act before its other keywords: `retry` shows an
//! OpenCode-style retry notice, and `stall` retries until the client cancels.
//!
//! `rustycrew-fake-agent acp --replay <file>` plays back a recorded session instead.

mod options;
mod replay;

use crate::{
    scenario::{
        Channel, End, Outcome, Policy, Progress, Question, Stage, Step, Stop, Tool, Verdict, play,
        scaled,
    },
    session::Session,
};
use options::Choices;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::mpsc,
    time::{Duration, Instant},
};

pub fn run(args: &[String]) -> ExitCode {
    if let Some(at) = args.iter().position(|arg| arg == "--replay") {
        return match args.get(at + 1) {
            Some(file) => replay::run(file),
            None => {
                eprintln!("--replay needs the recording to play");
                ExitCode::from(2)
            }
        };
    }
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            eprintln!("the working folder is not readable: {error}");
            return ExitCode::FAILURE;
        }
    };
    ExitCode::from(Fake::new(Flags::from_env(), cwd).serve())
}

#[derive(Debug, Default)]
struct Flags(Vec<String>);

impl Flags {
    fn from_env() -> Self {
        let text = std::env::var("RUSTYCREW_FAKE_ACP").unwrap_or_default();
        Self(
            text.split(',')
                .map(str::trim)
                .filter(|flag| !flag.is_empty())
                .map(str::to_owned)
                .collect(),
        )
    }

    fn has(&self, flag: &str) -> bool {
        self.0.iter().any(|known| known == flag)
    }
}

/// A permission option as the agent offers it.
struct Offer {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
}

struct Fake {
    flags: Flags,
    cwd: PathBuf,
    input: mpsc::Receiver<String>,
    /// The client left, or asked to close the session.
    closed: bool,
    interrupted: bool,
    session: Option<Session>,
    choices: Choices,
    /// What the client said about MCP servers, in words.
    mcp: String,
    /// Prompts waiting for their turn, with the id of the request.
    prompts: VecDeque<(Value, Value)>,
    /// Answers to our requests, by id.
    answers: HashMap<String, Value>,
    requests: u64,
    messages: u64,
    tools: u64,
    open_tools: Vec<String>,
    started: HashSet<String>,
    outputs: HashMap<String, String>,
    channel: Option<Channel>,
    tokens: u64,
}

impl Fake {
    fn new(flags: Flags, cwd: PathBuf) -> Self {
        let (tx, input) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Self {
            flags,
            cwd,
            input,
            closed: false,
            interrupted: false,
            session: None,
            choices: Choices::default(),
            mcp: "none".to_owned(),
            prompts: VecDeque::new(),
            answers: HashMap::new(),
            requests: 0,
            messages: 0,
            tools: 0,
            open_tools: Vec::new(),
            started: HashSet::new(),
            outputs: HashMap::new(),
            channel: None,
            tokens: 0,
        }
    }

    fn serve(mut self) -> u8 {
        loop {
            if let Some((id, params)) = self.prompts.pop_front() {
                if let Some(code) = self.turn(&id, &params) {
                    return code;
                }
                continue;
            }
            if self.closed {
                return 0;
            }
            self.handle_next(Duration::from_secs(3600));
            // A cancel with nothing to cancel is harmless.
            self.interrupted = false;
        }
    }
}

/// Messages from the client.
impl Fake {
    /// Handles the next line, if one arrives within `wait`.
    fn handle_next(&mut self, wait: Duration) {
        match self.input.recv_timeout(wait) {
            Ok(line) => self.receive(&line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => self.closed = true,
        }
    }

    fn receive(&mut self, line: &str) {
        let Ok(frame) = serde_json::from_str::<Value>(line) else {
            eprintln!("fake agent: skipped a line that is not JSON");
            return;
        };
        let (id, method) = (frame.get("id").cloned(), frame["method"].as_str());
        match (method, id) {
            (Some("session/cancel"), _) => self.interrupted = true,
            (Some(method), Some(id)) => self.request(&id, method, &frame["params"]),
            (Some(_), None) => {}
            (None, Some(id)) => {
                self.answers.insert(id.to_string(), frame);
            }
            (None, None) => {}
        }
    }

    fn request(&mut self, id: &Value, method: &str, params: &Value) {
        let known = self.session.as_ref().map(|session| session.id.as_str());
        let session_matches = params["sessionId"].as_str() == known;
        match method {
            "initialize" => self.initialize(id),
            "session/new" => self.new_session(id, params),
            "session/load" if !self.flags.has("no-load") => self.reopen(id, params, true),
            "session/resume" if !self.can_resume() => {
                fail(id, -32601, "session/resume is not supported")
            }
            "session/resume" => self.reopen(id, params, false),
            "session/prompt" if session_matches => {
                self.prompts.push_back((id.clone(), params.clone()))
            }
            "session/prompt"
            | "session/set_config_option"
            | "session/set_model"
            | "session/set_mode"
            | "session/close"
                if !session_matches =>
            {
                fail(id, -32002, "Session not found");
            }
            "session/set_config_option" if !self.flags.has("legacy") => {
                let result = self.choices.set(
                    params["configId"].as_str().unwrap_or_default(),
                    &params["value"],
                );
                match result {
                    Ok(()) => respond(
                        id,
                        json!({ "configOptions": self.choices.config_options() }),
                    ),
                    Err(error) => fail(id, -32602, &error),
                }
            }
            "session/set_model" if self.flags.has("legacy") => {
                self.set_legacy(id, "model", &params["modelId"]);
            }
            "session/set_mode" if self.flags.has("legacy") => {
                self.set_legacy(id, "mode", &params["modeId"]);
            }
            "session/close" => {
                respond(id, json!({}));
                self.closed = true;
            }
            other => fail(id, -32601, &format!("{other} is not supported")),
        }
    }

    fn can_resume(&self) -> bool {
        !self.flags.has("no-resume") && !self.flags.has("no-load")
    }

    fn set_legacy(&mut self, id: &Value, option: &str, value: &Value) {
        match self.choices.set(option, value) {
            Ok(()) => respond(id, json!({})),
            Err(error) => fail(id, -32602, &error),
        }
    }

    fn initialize(&self, id: &Value) {
        let version = if self.flags.has("bad-version") { 2 } else { 1 };
        let mut sessions = json!({ "close": {} });
        if self.can_resume() {
            sessions["resume"] = json!({});
        }
        let name = if self.flags.has("copilot") {
            "Copilot"
        } else {
            "Fake agent"
        };
        respond(
            id,
            json!({
                "protocolVersion": version,
                "agentInfo": { "name": name, "version": env!("CARGO_PKG_VERSION") },
                "authMethods": [{
                    "id": "fake-login", "name": "Log in with the fake agent",
                    "description": "Run `rustycrew-fake-agent login` in the terminal",
                }],
                "agentCapabilities": {
                    "loadSession": !self.flags.has("no-load"),
                    "promptCapabilities": { "image": !self.flags.has("no-image"), "embeddedContext": true },
                    "mcpCapabilities": { "http": !self.flags.has("no-http"), "sse": false },
                    "sessionCapabilities": sessions,
                },
            }),
        );
    }

    fn new_session(&mut self, id: &Value, params: &Value) {
        if self.flags.has("auth") {
            return fail(id, -32000, "Sign in to use the fake agent.");
        }
        if let Err(error) = self.check_place(params) {
            return fail(id, -32602, &error);
        }
        let session = Session::new();
        session.save();
        let session_id = session.id.clone();
        self.session = Some(session);
        self.choices = Choices {
            url_modes: self.flags.has("copilot"),
            ..Choices::default()
        };
        let mut result = self.configuration();
        result["sessionId"] = session_id.into();
        respond(id, result);
        self.announce_commands();
    }

    fn reopen(&mut self, id: &Value, params: &Value, replay: bool) {
        if let Err(error) = self.check_place(params) {
            return fail(id, -32602, &error);
        }
        if self.flags.has("refuse-load") {
            return fail(id, -32603, "Internal error");
        }
        let wanted = params["sessionId"].as_str().unwrap_or_default();
        let Some(session) = Session::load(wanted) else {
            return fail(id, -32002, "Session not found");
        };
        if replay {
            self.replay(&session);
        }
        self.session = Some(session);
        respond(id, self.configuration());
        self.announce_commands();
    }

    /// The working folder and the MCP servers of a new, loaded or resumed session.
    fn check_place(&mut self, params: &Value) -> Result<(), String> {
        let cwd = params["cwd"].as_str().unwrap_or_default();
        if !Path::new(cwd).is_absolute() {
            return Err(format!("cwd must be an absolute path, got {cwd:?}"));
        }
        let servers = params["mcpServers"].as_array().into_iter().flatten();
        let mut seen: Vec<String> = servers.map(describe_server).collect();
        if seen.is_empty() {
            seen.push("none".to_owned());
        }
        self.mcp = seen.join("; ");
        Ok(())
    }

    fn configuration(&self) -> Value {
        if self.flags.has("legacy") {
            json!({ "models": self.choices.legacy_models(), "modes": self.choices.legacy_modes() })
        } else {
            json!({ "configOptions": self.choices.config_options() })
        }
    }

    /// Sent twice: some agents repeat their list.
    fn announce_commands(&self) {
        let commands = json!({
            "sessionUpdate": "available_commands_update",
            "availableCommands": [
                { "name": "compact", "description": "Free up context", "input": { "hint": "instructions" } },
                { "name": "review", "description": "Review the changes" },
            ],
        });
        self.update(commands.clone());
        self.update(commands);
    }

    /// What `session/load` says about earlier turns, every kind of update.
    fn replay(&self, session: &Session) {
        for prompt in &session.prompts {
            let text = |text: &str| json!({ "type": "text", "text": text });
            self.update(json!({ "sessionUpdate": "user_message_chunk", "content": text(prompt) }));
            self.update(json!({ "sessionUpdate": "agent_thought_chunk", "content": text("Earlier thought") }));
            self.update(json!({ "sessionUpdate": "agent_message_chunk", "content": text("Earlier answer") }));
            self.update(json!({
                "sessionUpdate": "tool_call", "toolCallId": "old", "title": "Earlier tool",
                "kind": "execute", "status": "pending",
            }));
            self.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "old", "status": "completed" }));
            self.update(json!({
                "sessionUpdate": "plan",
                "entries": [{ "content": "Earlier step", "priority": "high", "status": "completed" }],
            }));
        }
    }
}

/// A turn.
impl Fake {
    /// Plays one prompt. Returns an exit code when the process must end.
    fn turn(&mut self, id: &Value, params: &Value) -> Option<u8> {
        if self.flags.has("auth-prompt") {
            fail(id, -32000, "Sign in to use the fake agent.");
            return None;
        }
        if self.flags.has("lost-session") {
            fail(
                id,
                -32603,
                "Session event delivery failed: session not found: x",
            );
            return None;
        }
        let text = prompt_text(&params["prompt"]);
        if let Some(session) = &mut self.session {
            session.prompts.push(text.clone());
            session.save();
        }
        self.tokens = 0;
        let end = self.preface(&text).and_then(|()| play(self, &text));
        let code = match end {
            Ok(End::Done) => {
                self.finish_turn(id, "end_turn");
                None
            }
            Ok(End::Failed(error) | End::Limited(error)) => {
                fail(id, -32603, &error);
                None
            }
            Ok(End::Crash) => {
                eprintln!("fake agent: crashed as asked");
                print!("{{\"jsonrpc\":\"2.0\",\"meth");
                let _ = std::io::stdout().flush();
                Some(3)
            }
            Err(Stop::Interrupted) => {
                self.abort_tools();
                if self.flags.has("error-on-cancel") {
                    fail(id, -32603, "Aborted");
                } else {
                    self.finish_turn(id, "cancelled");
                }
                None
            }
            Err(Stop::Closed) => Some(1),
        };
        self.channel = None;
        code
    }

    fn finish_turn(&mut self, id: &Value, reason: &str) {
        self.update(json!({ "sessionUpdate": "usage_update", "used": 20_000 + self.tokens, "size": 200_000 }));
        let mut result = json!({ "stopReason": reason });
        if self.flags.has("usage") {
            result["usage"] = json!({
                "inputTokens": 100, "outputTokens": self.tokens, "totalTokens": 100 + self.tokens,
                "cachedReadTokens": 40,
            });
        }
        respond(id, result);
    }

    /// Calls still open when the turn stops are reported as failed, as agents do.
    fn abort_tools(&mut self) {
        for id in std::mem::take(&mut self.open_tools) {
            self.update(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "failed",
                "content": [text_content("Cancelled")],
            }));
        }
    }

    /// The words that only this protocol knows.
    fn preface(&mut self, prompt: &str) -> Step {
        let words: Vec<String> = prompt
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_lowercase)
            .collect();
        let has = |word: &str| words.iter().any(|known| known == word);
        if has("stall") {
            let mut attempt = 1;
            loop {
                self.retry(Some(attempt));
                self.pause(scaled(Duration::from_millis(60)))?;
                self.retry(None);
                self.pause(scaled(Duration::from_millis(60)))?;
                attempt += 1;
            }
        }
        if has("retry") {
            for attempt in 2..=3 {
                self.retry(Some(attempt));
                self.pause(scaled(Duration::from_millis(60)))?;
                self.retry(None);
            }
        }
        Ok(())
    }

    fn retry(&self, attempt: Option<u32>) {
        let retry = attempt.map_or(Value::Null, |attempt| {
            json!({
                "attempt": attempt, "nextRetryAt": "2026-12-23T15:13:17.937Z",
                "error": { "type": "provider.transport", "message": "ECONNREFUSED: Unable to connect." },
            })
        });
        self.update(
            json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/retry": retry } }),
        );
    }

    fn stopped(&mut self) -> Step {
        if self.closed {
            Err(Stop::Closed)
        } else if self.interrupted {
            self.interrupted = false;
            Err(Stop::Interrupted)
        } else {
            Ok(())
        }
    }

    /// Waits for the answer to a request of ours.
    fn wait_for(&mut self, id: &str) -> Step<Value> {
        loop {
            if let Some(answer) = self.answers.remove(id) {
                return Ok(answer);
            }
            self.handle_next(Duration::from_secs(3600));
            self.stopped()?;
        }
    }

    /// Asks for permission and returns the option the client chose.
    fn ask_permission(&mut self, call: &Value) -> Step<Verdict> {
        self.requests += 1;
        // Numbers and strings are both valid ids.
        let id = format!("perm-{}", self.requests);
        let offers = self.offers();
        let options: Vec<Value> = offers
            .iter()
            .map(|offer| json!({ "optionId": offer.id, "name": offer.name, "kind": offer.kind }))
            .collect();
        self.send_request(
            &id,
            "session/request_permission",
            json!({ "sessionId": self.session_id(), "toolCall": call, "options": options }),
        );
        let answer = self.wait_for(&json!(id).to_string())?;
        let outcome = &answer["result"]["outcome"];
        let chosen = offers
            .iter()
            .find(|offer| outcome["outcome"] == "selected" && outcome["optionId"] == offer.id);
        Ok(match chosen {
            Some(offer) if offer.kind.starts_with("allow") => Verdict::Yes,
            Some(_) => Verdict::No(String::new()),
            None => Verdict::No("cancelled".to_owned()),
        })
    }

    fn offers(&self) -> Vec<Offer> {
        let swapped = self.flags.has("swap-labels");
        let name = |plain, opposite| if swapped { opposite } else { plain };
        let (once, always, reject) = if swapped {
            ("o1", "o2", "o3")
        } else {
            ("allow", "allow-always", "reject")
        };
        let mut offers = vec![Offer {
            id: once,
            name: name("Allow", "Reject"),
            kind: "allow_once",
        }];
        if !self.flags.has("once-only") {
            offers.push(Offer {
                id: always,
                name: name("Always allow", "Never allow"),
                kind: "allow_always",
            });
        }
        if !self.flags.has("no-reject") {
            offers.push(Offer {
                id: reject,
                name: name("Reject", "Allow"),
                kind: "reject_once",
            });
        }
        offers
    }

    fn session_id(&self) -> String {
        self.session
            .as_ref()
            .map(|session| session.id.clone())
            .unwrap_or_default()
    }

    /// Sends `session/update` for the current session.
    fn update(&self, update: Value) {
        send(&json!({
            "jsonrpc": "2.0", "method": "session/update",
            "params": { "sessionId": self.session_id(), "update": update },
        }));
    }

    fn send_request(&self, id: &str, method: &str, params: Value) {
        send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }

    /// The tool call as announced, with what it will do.
    fn call_of(&self, id: &str, tool: &Tool) -> Value {
        let full = |path: &str| self.cwd.join(path);
        match tool {
            Tool::Write { path, old, new } => json!({
                "toolCallId": id, "title": format!("Edit {path}"), "kind": "edit",
                "status": "pending", "locations": [{ "path": full(path) }],
                "content": [{ "type": "diff", "path": full(path), "oldText": old, "newText": new }],
                "rawInput": { "filePath": full(path), "content": new },
            }),
            Tool::Run { command } => json!({
                "toolCallId": id, "title": command, "kind": "execute", "status": "pending",
                "rawInput": { "command": command },
            }),
            Tool::Find { pattern } => json!({
                "toolCallId": id, "title": format!("Find {pattern}"), "kind": "search",
                "status": "pending", "rawInput": { "pattern": pattern },
            }),
        }
    }

    /// Marks a call as running, once.
    fn start(&mut self, id: &str) {
        if self.started.insert(id.to_owned()) {
            self.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "in_progress" }));
        }
    }
}

impl Stage for Fake {
    fn cwd(&self) -> &Path {
        &self.cwd
    }

    fn policy(&self) -> Policy {
        Policy {
            edits: false,
            commands: false,
            planning: self.choices.mode == "plan",
        }
    }

    fn status(&self) -> String {
        format!(
            "model={} effort={} mode={} turn={} mcp={}",
            self.choices.model,
            self.choices.effort,
            self.choices.mode,
            self.session
                .as_ref()
                .map_or(0, |session| session.prompts.len()),
            self.mcp,
        )
    }

    fn history(&self) -> Vec<String> {
        self.session
            .as_ref()
            .map(|session| session.prompts.clone())
            .unwrap_or_default()
    }

    fn pause(&mut self, time: Duration) -> Step {
        let end = Instant::now() + time;
        loop {
            self.stopped()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            self.handle_next(left);
        }
    }

    /// A prompt sent during a turn waits for its own turn: this protocol cannot steer.
    fn steered(&mut self) -> Option<String> {
        None
    }

    fn open(&mut self, channel: Channel) -> Step {
        self.messages += 1;
        self.channel = Some(channel);
        Ok(())
    }

    fn write(&mut self, piece: &str) -> Step {
        self.tokens += 1;
        let kind = match self.channel {
            Some(Channel::Thought) => "agent_thought_chunk",
            _ => "agent_message_chunk",
        };
        self.update(json!({
            "sessionUpdate": kind, "messageId": format!("m{}", self.messages),
            "content": { "type": "text", "text": piece },
        }));
        Ok(())
    }

    fn close(&mut self) -> Step {
        self.channel = None;
        Ok(())
    }

    fn begin(&mut self, tool: &Tool) -> Step<String> {
        self.tools += 1;
        let id = format!("call_{}", self.tools);
        let mut call = self.call_of(&id, tool);
        call["sessionUpdate"] = "tool_call".into();
        self.update(call);
        self.open_tools.push(id.clone());
        Ok(id)
    }

    fn permit(&mut self, id: &str, tool: &Tool) -> Step<Verdict> {
        let call = self.call_of(id, tool);
        let verdict = self.ask_permission(&call)?;
        if verdict == Verdict::Yes {
            self.start(id);
        }
        Ok(verdict)
    }

    fn output(&mut self, id: &str, piece: &str) -> Step {
        self.start(id);
        let text = self.outputs.entry(id.to_owned()).or_default();
        text.push_str(piece);
        let content = [text_content(text)];
        self.update(
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": id, "content": content }),
        );
        Ok(())
    }

    fn finish(&mut self, id: &str, tool: &Tool, outcome: &Outcome) -> Step {
        self.open_tools.retain(|open| open != id);
        let (status, text, code) = match outcome {
            Outcome::Denied => ("failed", "Rejected by the user".to_owned(), None),
            Outcome::Done {
                output,
                exit_code: 0,
            } => {
                self.start(id);
                ("completed", output.clone(), Some(0))
            }
            Outcome::Done { output, exit_code } => {
                self.start(id);
                ("failed", output.clone(), Some(*exit_code))
            }
        };
        let mut content = vec![text_content(&text)];
        if let Tool::Write { .. } = tool
            && status == "completed"
            && let Some(diff) = self.call_of(id, tool)["content"].get(0)
        {
            content.insert(0, diff.clone());
        }
        let mut update = json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": status, "content": content,
        });
        if let (Tool::Run { .. }, Some(code)) = (tool, code) {
            update["rawOutput"] = json!({ "output": text, "exit": code });
        }
        self.update(update);
        Ok(())
    }

    /// This protocol has no questions: the user is as good as absent.
    fn ask(&mut self, _questions: &[Question]) -> Step<Option<Vec<String>>> {
        Ok(None)
    }

    fn propose(&mut self, plan: &str) -> Step<Verdict> {
        let entries: Vec<Value> = plan
            .lines()
            .filter(|line| line.starts_with(|c: char| c.is_ascii_digit()))
            .map(|line| json!({ "content": line, "priority": "medium", "status": "pending" }))
            .collect();
        self.update(json!({ "sessionUpdate": "plan", "entries": entries }));
        self.tools += 1;
        let call = json!({
            "toolCallId": format!("call_{}", self.tools), "title": "Ready to code?",
            "kind": "switch_mode", "status": "pending",
        });
        let verdict = self.ask_permission(&call)?;
        if verdict == Verdict::Yes {
            self.choices.mode = "build".to_owned();
            if self.flags.has("legacy") {
                self.update(
                    json!({ "sessionUpdate": "current_mode_update", "currentModeId": "build" }),
                );
            } else {
                let options = self.choices.config_options();
                self.update(
                    json!({ "sessionUpdate": "config_option_update", "configOptions": options }),
                );
            }
        }
        Ok(verdict)
    }

    fn todo(&mut self, steps: &[(&str, Progress)]) -> Step {
        let entries: Vec<Value> = steps
            .iter()
            .map(|(content, progress)| {
                let status = match progress {
                    Progress::Pending => "pending",
                    Progress::Active => "in_progress",
                    Progress::Done => "completed",
                };
                json!({ "content": content, "priority": "medium", "status": status })
            })
            .collect();
        self.update(json!({ "sessionUpdate": "plan", "entries": entries }));
        Ok(())
    }

    fn enter(&mut self, title: &str, _prompt: &str) -> Step<String> {
        self.tools += 1;
        let id = format!("call_{}", self.tools);
        self.update(json!({
            "sessionUpdate": "tool_call", "toolCallId": id, "title": title, "kind": "other",
            "status": "in_progress",
        }));
        self.open_tools.push(id.clone());
        Ok(id)
    }

    fn leave(&mut self, id: &str, report: &str) -> Step {
        self.open_tools.retain(|open| open != id);
        self.update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed",
            "content": [text_content(report)],
        }));
        Ok(())
    }
}

fn text_content(text: &str) -> Value {
    json!({ "type": "content", "content": { "type": "text", "text": text } })
}

/// The text of a prompt. Images are told by their type and the length of their data.
fn prompt_text(blocks: &Value) -> String {
    let parts = blocks
        .as_array()
        .into_iter()
        .flatten()
        .map(|block| match block["type"].as_str() {
            Some("text") => block["text"].as_str().unwrap_or_default().to_owned(),
            Some("image") => format!(
                "[image {} {} chars]",
                block["mimeType"].as_str().unwrap_or_default(),
                block["data"]
                    .as_str()
                    .map_or(0, |data| data.chars().count()),
            ),
            other => format!("[{}]", other.unwrap_or("block")),
        });
    parts.collect::<Vec<_>>().join("\n")
}

/// An MCP server of a session, in words. Headers are shown: this agent is a test double.
fn describe_server(server: &Value) -> String {
    let headers: Vec<String> = server["headers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|header| {
            format!(
                "{}: {}",
                header["name"].as_str().unwrap_or_default(),
                header["value"].as_str().unwrap_or_default()
            )
        })
        .collect();
    format!(
        "{} {} {} [{}]",
        server["name"].as_str().unwrap_or_default(),
        server["type"].as_str().unwrap_or("stdio"),
        server["url"].as_str().unwrap_or_default(),
        headers.join(", ")
    )
}

fn respond(id: &Value, result: Value) {
    send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
}

fn fail(id: &Value, code: i64, message: &str) {
    send(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }));
}

fn send(frame: &Value) {
    let mut stdout = std::io::stdout().lock();
    // Nobody reads any more when this fails, which closes stdin as well.
    let _ = writeln!(stdout, "{frame}").and_then(|()| stdout.flush());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_are_told_in_words() {
        let blocks = json!([
            { "type": "text", "text": "look" },
            { "type": "image", "mimeType": "image/png", "data": "AAAA" },
            { "type": "audio" },
        ]);
        assert_eq!(
            prompt_text(&blocks),
            "look\n[image image/png 4 chars]\n[audio]"
        );
        assert_eq!(prompt_text(&json!([])), "");
        assert_eq!(prompt_text(&Value::Null), "");
    }

    #[test]
    fn flags_are_comma_separated_words() {
        let flags = Flags(vec!["legacy".to_owned()]);
        assert!(flags.has("legacy") && !flags.has("leg"));
    }

    #[test]
    fn servers_show_their_headers() {
        let server = json!({
            "type": "http", "name": "crew", "url": "http://x/mcp",
            "headers": [{ "name": "Authorization", "value": "Bearer t" }],
        });
        assert_eq!(
            describe_server(&server),
            "crew http http://x/mcp [Authorization: Bearer t]"
        );
    }
}

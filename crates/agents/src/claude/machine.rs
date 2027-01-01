//! The state of one Claude Code conversation, without any I/O.
//!
//! Commands and frames go in, events and frames come out of [`Machine::take`]. The
//! process around it can be replaced: see [`Machine::wants_restart`].

mod control;
mod crew;
mod script;
mod stream;

use crate::{
    changes::Root,
    claude::{
        extras::Browser,
        tasks::{self, Tasks},
        tools,
        usage::{self, Spending},
        workflow::Workflows,
    },
    models::{claude_default, claude_models},
    probe::claude_commands,
    text::plain,
    *,
};
use base64::{Engine, prelude::BASE64_STANDARD};
use rustycrew_platform::path::with_slashes;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// Model name of messages Claude Code writes itself.
const SYNTHETIC: &str = "<synthetic>";
/// The tools that run a command in the folder where the last one left the shell.
const SHELLS: [&str; 3] = ["Bash", "PowerShell", "Monitor"];
/// How Claude Code begins to tell the user that a script of Code Mode failed.
const SCRIPT_FAILED: &str = "Code that Claude ran failed";
/// What to do about a model that is refused.
const UPDATE_HINT: &str =
    "Update Claude Code with `claude update` in a terminal, or choose another model.";

/// The settings a turn runs with.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Config {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub tuning: Tuning,
    pub mode: PermissionMode,
    pub plan: bool,
}

impl Config {
    pub fn new(
        model: Option<String>,
        effort: Option<String>,
        tuning: Tuning,
        mode: PermissionMode,
        plan: bool,
    ) -> Self {
        // `default` is how Claude Code lists "no choice". It is not a value to send.
        let chosen = |value: Option<String>| value.filter(|v| !v.is_empty() && v != "default");
        Self {
            model: chosen(model),
            effort: chosen(effort),
            tuning,
            mode,
            plan,
        }
    }

    /// What Claude Code calls the choices that have no flag of their own.
    pub fn settings(&self) -> Map<String, Value> {
        let tuning = &self.tuning;
        [
            ("fastMode", tuning.fast),
            ("alwaysThinkingEnabled", tuning.thinking),
            ("ultracode", tuning.ultracode),
        ]
        .into_iter()
        .filter_map(|(name, on)| Some((name.to_owned(), on?.into())))
        .collect()
    }

    /// The same for a process that runs already, and has to forget the choices before.
    fn live_settings(&self) -> Value {
        json!({
            "effortLevel": self.effort,
            "fastMode": self.tuning.fast.unwrap_or_default(),
            "ultracode": self.wants_ultracode(),
        })
    }

    fn wants_ultracode(&self) -> bool {
        self.tuning.ultracode == Some(true)
    }

    pub fn native_mode(&self) -> &'static str {
        if self.plan {
            "plan"
        } else {
            native_mode(self.mode)
        }
    }
}

fn native_mode(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Supervised | PermissionMode::Unknown => "default",
        PermissionMode::AcceptEdits => "acceptEdits",
        PermissionMode::Auto => "auto",
        PermissionMode::FullAccess => "bypassPermissions",
    }
}

/// A control request waiting for Claude Code's answer.
#[derive(Debug)]
enum Control {
    Initialize,
    Mode(&'static str),
    Model,
    Settings,
    /// Whether Ultracode is on, once asked for.
    Ultracode,
    Context,
    /// Of the work of this row.
    StopTask(String),
    /// The answer changes nothing.
    Other,
}

/// A question from Claude Code waiting for the user.
#[derive(Debug)]
struct Ask {
    tool: String,
    tool_use_id: String,
    /// The member of a workflow that asks.
    agent: Option<String>,
    input: Value,
    /// What allowing it for longer than once would add, all of it told to the user.
    suggestions: Vec<Value>,
    /// How the user was asked, to ask again when a turn ends around it.
    item_key: Option<String>,
    body: RequestBody,
}

#[derive(Debug, Default)]
struct Turn {
    /// A prompt was written, or the agent started by itself. False while prompts are held.
    live: bool,
    interrupting: bool,
    /// Messages sent into the turn that the model has yet to read.
    steers: usize,
    /// How many of them go out with the next request to the model.
    due: usize,
    usage: Option<TokenUsage>,
    model: Option<String>,
    api_error: Option<Failure>,
}

#[derive(Debug)]
struct ToolRow {
    call: ToolCall,
    parent: Option<String>,
}

/// A summary of the conversation being written.
#[derive(Debug)]
struct Compaction {
    key: String,
    /// Claude Code said that it went well. The counts may still follow.
    done: bool,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum BlockKind {
    Text,
    Thinking,
    Tool,
}

/// A content block of the message being streamed.
#[derive(Debug)]
struct Block {
    index: u64,
    kind: BlockKind,
    key: String,
    text: String,
    /// The row was sent with `streaming: false`.
    closed: bool,
    /// The complete block arrived.
    confirmed: bool,
}

#[derive(Debug, Default)]
struct Stream {
    message: String,
    blocks: Vec<Block>,
}

#[derive(Debug, Default)]
pub(super) struct Effects {
    pub events: Vec<AgentEvent>,
    pub frames: Vec<Value>,
}

#[derive(Debug)]
pub(super) struct Machine {
    root: Root,
    config: Config,
    native_id: Option<String>,
    controls: HashMap<String, Control>,
    last_control: u64,
    turn: Option<Turn>,
    turns: u64,
    held: Vec<Prompt>,
    restart: bool,
    asks_settings: bool,
    /// The one this conversation was promised, until Claude Code told whether it has it.
    browser: Option<Browser>,
    /// The user knows why Code Mode is off.
    told_code_mode: bool,
    /// Why the process is about to end, when it said so.
    fatal: Option<String>,
    streams: HashMap<Option<String>, Stream>,
    rows: HashMap<String, ToolRow>,
    /// Calls that have no row of their own, by id, until their result.
    quiet: HashMap<String, (String, Value)>,
    /// Where the shell stands for calls that have not run yet. It keeps its folder from one
    /// command to the next, and a request for permission does not name it.
    folders: HashMap<String, String>,
    asks: HashMap<String, Ask>,
    /// Calls the user refused.
    denied: Vec<String>,
    tasks: Tasks,
    workflows: Workflows,
    /// The task behind a row, for subagents.
    task_ids: HashMap<String, String>,
    /// Tasks Claude Code says run in the background, each with the call that began them.
    running: HashMap<String, String>,
    /// The call that first began a subagent: what a resumed one does is still filed under it.
    first_calls: HashMap<String, String>,
    /// The background tasks of the last list Claude Code sent.
    listed: HashSet<String>,
    /// The last plan file written: a request to leave plan mode may not repeat it.
    plan: Option<String>,
    spending: Spending,
    commands: Vec<SlashCommand>,
    notices: u64,
    compactions: u64,
    compaction: Option<Compaction>,
    effects: Effects,
}

impl Machine {
    pub fn new(cwd: &Path, config: Config, resumed: bool) -> Self {
        Self {
            root: Root::new(cwd),
            config,
            native_id: None,
            controls: HashMap::new(),
            last_control: 0,
            turn: None,
            turns: 0,
            held: Vec::new(),
            restart: false,
            asks_settings: false,
            browser: None,
            told_code_mode: false,
            fatal: None,
            streams: HashMap::new(),
            rows: HashMap::new(),
            quiet: HashMap::new(),
            folders: HashMap::new(),
            asks: HashMap::new(),
            denied: Vec::new(),
            tasks: Tasks::default(),
            workflows: Workflows::default(),
            task_ids: HashMap::new(),
            running: HashMap::new(),
            first_calls: HashMap::new(),
            listed: HashSet::new(),
            plan: None,
            spending: Spending::new(resumed),
            commands: Vec::new(),
            notices: 0,
            compactions: 0,
            compaction: None,
            effects: Effects::default(),
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn native_id(&self) -> Option<&str> {
        self.native_id.as_deref()
    }

    /// What to send and publish since the last call.
    pub fn take(&mut self) -> Effects {
        self.publish_crew();
        std::mem::take(&mut self.effects)
    }

    /// The configuration needs a new process and nothing runs in this one.
    pub fn wants_restart(&self) -> bool {
        self.restart && !self.is_working()
    }

    /// Initialized, or failed to be.
    pub fn is_initialized(&self) -> bool {
        !self
            .controls
            .values()
            .any(|control| matches!(control, Control::Initialize))
    }

    /// Claude Code gave up at start, which leaves nothing to wait for.
    pub fn is_refused(&self) -> bool {
        self.fatal.is_some()
    }

    pub fn is_working(&self) -> bool {
        self.turn.as_ref().is_some_and(|turn| turn.live)
    }

    /// Every new process is asked for its settings, as its command line has no place for them.
    pub fn ask_settings_at_start(&mut self) {
        self.asks_settings = true;
    }

    pub fn expect_browser(&mut self, browser: Option<Browser>) {
        self.browser = browser;
    }

    pub fn warn(&mut self, text: String) {
        self.notice(NoticeLevel::Warning, text);
    }

    /// Greets a new process.
    pub fn connect(&mut self) {
        self.restart = false;
        self.controls.clear();
        self.streams.clear();
        self.quiet.clear();
        self.folders.clear();
        self.forget_asks();
        self.stop_background();
        self.control(
            Control::Initialize,
            json!({
                "subtype": "initialize",
                "hooks": Self::hooks(),
                "forwardSubagentText": true,
            }),
        );
        if self.config.tuning.thinking != Some(false) {
            // Otherwise thinking blocks arrive empty.
            self.control(
                Control::Other,
                json!({ "subtype": "set_max_thinking_tokens", "thinking_display": "summarized" }),
            );
        }
        let settings = self.config.settings();
        if self.asks_settings && !settings.is_empty() {
            let request = json!({ "subtype": "apply_flag_settings", "settings": settings });
            self.control(Control::Settings, request);
        }
        self.check_ultracode();
        self.release_prompts();
    }

    pub fn command(&mut self, command: AgentCommand) {
        match command {
            AgentCommand::Prompt(prompt) => self.prompt(prompt),
            AgentCommand::Interrupt => self.interrupt(),
            AgentCommand::Respond { request_id, answer } => self.respond(&request_id, answer),
            AgentCommand::StopTask { key } => self.stop_task(&key),
            AgentCommand::Configure {
                model,
                effort,
                tuning,
                mode,
                plan,
            } => self.configure(Config::new(model, effort, tuning, mode, plan)),
            // Ending the process is the caller's work.
            AgentCommand::Shutdown => {
                if self.is_working() {
                    self.interrupt();
                }
            }
        }
    }

    /// Settles everything after the process ended. `error` is `None` when that was asked for.
    pub fn end(&mut self, error: Option<String>) {
        let error = error.map(|error| self.fatal.take().unwrap_or(error));
        self.forget_asks();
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
        self.stop_background();
        self.publish_crew();
        self.emit(AgentEvent::Exited { error });
    }

    /// Closes the rows of background tasks, which end with their process.
    fn stop_background(&mut self) {
        let open: Vec<String> = self.rows.keys().cloned().collect();
        for id in open {
            self.stop_row(&id);
        }
        self.workflows.stop_all(crate::now());
        self.task_ids.clear();
        self.running.clear();
        self.first_calls.clear();
        self.listed.clear();
    }

    fn emit(&mut self, event: AgentEvent) {
        self.effects.events.push(event);
    }

    fn item(&mut self, key: &str, parent: Option<String>, body: ItemBody) {
        self.emit(AgentEvent::Item {
            key: key.to_owned(),
            parent,
            body,
        });
    }

    fn notice(&mut self, level: NoticeLevel, text: impl Into<String>) {
        self.notices += 1;
        let key = format!("notice:{}", self.notices);
        let text = text.into();
        self.item(&key, None, ItemBody::Notice { level, text });
    }

    fn control(&mut self, control: Control, request: Value) {
        self.last_control += 1;
        let id = format!("crew-{}", self.last_control);
        self.effects.frames.push(json!({
            "type": "control_request",
            "request_id": id,
            "request": request,
        }));
        self.controls.insert(id, control);
    }

    fn answer(&mut self, request_id: &str, response: Value) {
        self.effects.frames.push(json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": request_id, "response": response },
        }));
    }
}

/// Commands.
impl Machine {
    fn prompt(&mut self, prompt: Prompt) {
        if self.turn.is_none() {
            self.start_turn(false);
        }
        self.held.push(prompt);
        self.release_prompts();
    }

    fn start_turn(&mut self, live: bool) {
        self.turns += 1;
        self.tasks.clear_finished();
        self.turn = Some(Turn {
            live,
            ..Turn::default()
        });
    }

    /// Prompts wait while the process may have to be replaced, unless it is already
    /// working: then they steer it.
    fn release_prompts(&mut self) {
        let undecided = self.restart
            || self
                .controls
                .values()
                .any(|control| matches!(control, Control::Settings));
        if self.held.is_empty() || (undecided && !self.is_working()) {
            return;
        }
        let held = std::mem::take(&mut self.held);
        for prompt in &held {
            self.effects.frames.push(user_frame(prompt));
        }
        if let Some(turn) = &mut self.turn {
            // The first message of a turn is what it is about.
            turn.steers += held.len() - usize::from(!turn.live);
            turn.live = true;
        }
    }

    fn interrupt(&mut self) {
        self.held.clear();
        let Some(turn) = &mut self.turn else {
            // Between two turns, only a subagent in the background can be waiting.
            if !self.asks.is_empty() {
                self.refuse_asks(|_, _| true);
                self.emit(AgentEvent::TurnEnded {
                    status: TurnStatus::Interrupted,
                    error: None,
                    usage: None,
                    model: None,
                });
            }
            return;
        };
        turn.interrupting = true;
        if !turn.live {
            return self.finish_turn(TurnStatus::Interrupted, None);
        }
        self.control(
            Control::Other,
            json!({ "subtype": "interrupt", "cancel_queued": true }),
        );
        self.refuse_asks(|_, _| true);
    }

    fn configure(&mut self, config: Config) {
        let old = std::mem::replace(&mut self.config, config);
        if let Some(model) = self.config.model.clone() {
            if old.model.as_ref() != Some(&model) {
                let request = json!({ "subtype": "set_model", "model": model });
                self.control(Control::Model, request);
            }
        } else if old.model.is_some() {
            // `set_model` without a model means the default of the account, not the one that
            // the user set for this program. Only a new process takes that one.
            self.restart = true;
        }
        if old.native_mode() != self.config.native_mode() {
            self.set_mode();
        }
        let settings = self.config.live_settings();
        if old.live_settings() != settings {
            let request = json!({ "subtype": "apply_flag_settings", "settings": settings });
            self.control(Control::Settings, request);
        }
        if !old.wants_ultracode() {
            self.check_ultracode();
        }
        // Read when the process starts, and never again.
        let is_off = |config: &Config| config.tuning.thinking == Some(false);
        self.restart |= is_off(&old) != is_off(&self.config);
    }

    /// Claude Code takes the setting without a word where it cannot follow it: with a model that
    /// does not have it, or when workflows are turned off for the folder.
    fn check_ultracode(&mut self) {
        if self.config.wants_ultracode() {
            self.control(Control::Ultracode, json!({ "subtype": "get_settings" }));
        }
    }

    fn set_mode(&mut self) {
        let mode = self.config.native_mode();
        let request = json!({ "subtype": "set_permission_mode", "mode": mode });
        self.control(Control::Mode(mode), request);
    }
}

/// Frames.
impl Machine {
    pub fn frame(&mut self, line: &str) {
        let Ok(frame) = serde_json::from_str::<Value>(line) else {
            tracing::debug!(bytes = line.len(), "skipped a line that is not JSON");
            return;
        };
        match frame["type"].as_str().unwrap_or_default() {
            "system" => self.system(&frame),
            "stream_event" => self.stream_event(&frame),
            "assistant" => self.assistant(&frame),
            "user" => self.user(&frame),
            "result" => self.result(&frame),
            "control_request" => self.control_request(&frame),
            "control_response" => self.control_response(&frame["response"]),
            "control_cancel_request" => self.control_cancelled(&frame),
            "rate_limit_event" => {
                let limits = usage::limits(&frame["rate_limit_info"], crate::now());
                if !limits.is_empty() {
                    self.emit(AgentEvent::Limits { limits });
                }
            }
            _ => {}
        }
    }

    fn system(&mut self, frame: &Value) {
        let text = |key: &str| frame[key].as_str().unwrap_or_default();
        match text("subtype") {
            "init" => self.init(frame),
            "commands_changed" => self.set_commands(&frame["commands"]),
            "compact_boundary" => self.compacted(frame),
            "status" => self.status(frame),
            "task_started" => self.task_started(frame),
            "task_progress" if self.workflow_progress(frame) => {}
            "task_progress" => self.progress(frame),
            "api_retry" => self.api_retry(frame),
            // The row of the script has the whole error.
            "informational" if text("content").starts_with(SCRIPT_FAILED) => {}
            // Why this process has no Code Mode.
            "notification" if frame["code_mode_refusal"].is_string() => {
                if !std::mem::replace(&mut self.told_code_mode, true) {
                    self.notice(NoticeLevel::Warning, plain(text("text")));
                }
            }
            "informational" if text("level") == "warning" => {
                self.notice(NoticeLevel::Warning, plain(text("content")));
            }
            "model_refusal_fallback" => {
                self.notice(NoticeLevel::Warning, plain(text("content")));
            }
            "local_command_output" => {
                let key = format!("local:{}", text("uuid"));
                let text = text("content").to_owned();
                let streaming = false;
                self.item(&key, None, ItemBody::Assistant { text, streaming });
            }
            "permission_denied" => self.denied.push(text("tool_use_id").to_owned()),
            "task_notification" => self.task_ended(frame),
            "background_tasks_changed" => self.background_listed(frame),
            _ => {}
        }
    }

    fn status(&mut self, frame: &Value) {
        let interrupting = self.turn.as_ref().is_some_and(|turn| turn.interrupting);
        match frame["compact_result"].as_str() {
            // The error then only says that it was stopped.
            Some("failed") if interrupting => self.stop_compaction(),
            Some("failed") => self.compaction_ended(CompactState::Failed, frame),
            Some("success") => self.compaction_ended(CompactState::Done, frame),
            _ if frame["status"] == "compacting" => self.compaction_started(),
            _ => {}
        }
    }

    fn init(&mut self, frame: &Value) {
        if let Some(id) = frame["session_id"].as_str()
            && self.native_id.as_deref() != Some(id)
        {
            self.native_id = Some(id.to_owned());
            self.emit(AgentEvent::SessionReady {
                native_id: id.to_owned(),
            });
        }
        if let Some(problem) = self.browser.take().and_then(|own| own.problem(frame)) {
            self.warn(problem);
        }
        // Some commands only make sense inside Claude Code's own terminal interface.
        let terminal = frame["terminal_slash_commands"].as_array();
        let before = self.commands.len();
        self.commands.retain(|command| {
            !terminal
                .into_iter()
                .flatten()
                .any(|name| *name == command.name.as_str())
        });
        if self.commands.len() != before {
            let commands = self.commands.clone();
            self.emit(AgentEvent::Commands { commands });
        }
    }

    fn set_commands(&mut self, list: &Value) {
        let commands = claude_commands(list);
        if commands != self.commands {
            self.commands.clone_from(&commands);
            self.emit(AgentEvent::Commands { commands });
        }
    }

    fn api_retry(&mut self, frame: &Value) {
        let number = |key: &str| frame[key].as_u64().unwrap_or_default();
        let text = format!(
            "The Claude API did not answer ({}). Trying again, {} of {}.",
            frame["error"]
                .as_str()
                .unwrap_or("unknown")
                .replace('_', " "),
            number("attempt"),
            number("max_retries"),
        );
        let level = NoticeLevel::Warning;
        let key = format!("retry:{}", self.turns);
        self.item(&key, None, ItemBody::Notice { level, text });
    }

    /// The agent works on something nobody asked for just now, such as the result of
    /// a background task.
    fn note_activity(&mut self, parent: Option<&str>) {
        if parent.is_none() && self.turn.is_none() {
            self.start_turn(true);
            self.emit(AgentEvent::TurnStarted);
        }
    }

    /// The model answers a request that held the messages due with it.
    fn prompts_read(&mut self) {
        let Some(turn) = &mut self.turn else { return };
        let count = std::mem::take(&mut turn.due);
        turn.steers -= count;
        if count > 0 {
            self.emit(AgentEvent::PromptsRead { count });
        }
    }

    /// What a subagent does now.
    fn progress(&mut self, frame: &Value) {
        let Some(id) = frame["tool_use_id"].as_str() else {
            return;
        };
        let Some(row) = self.rows.get_mut(id) else {
            return;
        };
        let Some(agent) = &mut row.call.agent else {
            return;
        };
        let before = agent.clone();
        if let Some(text) = frame["description"]
            .as_str()
            .filter(|text| !text.is_empty())
        {
            agent.progress = Some(text.to_owned());
        }
        let used = &frame["usage"];
        agent.tokens = used["total_tokens"].as_u64().or(agent.tokens);
        agent.tool_calls = tools::count(&used["tool_uses"]).or(agent.tool_calls);
        if *agent != before {
            let (parent, call) = (row.parent.clone(), row.call.clone());
            self.item(id, parent, ItemBody::Tool(call));
        }
    }

    /// The model a subagent answers with.
    fn note_subagent_model(&mut self, id: &str, model: &str) {
        let Some(row) = self.rows.get_mut(id) else {
            return;
        };
        let Some(agent) = &mut row.call.agent else {
            return;
        };
        if agent.model.as_deref() != Some(model) {
            agent.model = Some(model.to_owned());
            let (parent, call) = (row.parent.clone(), row.call.clone());
            self.item(id, parent, ItemBody::Tool(call));
        }
    }

    fn show_compaction(&mut self, key: &str, state: CompactState, frame: &Value) {
        let counts = &frame["compact_metadata"];
        let reason = frame["compact_error"].as_str().map(plain);
        let body = ItemBody::Compacted {
            state,
            before: counts["pre_tokens"].as_u64(),
            after: counts["post_tokens"].as_u64(),
            reason: reason.filter(|reason| !reason.trim().is_empty()),
        };
        self.item(key, None, body);
    }

    fn compaction_started(&mut self) {
        if self.compaction.is_some() {
            return;
        }
        let key = self.next_compaction();
        self.show_compaction(&key, CompactState::Running, &Value::Null);
        self.compaction = Some(Compaction { key, done: false });
    }

    fn next_compaction(&mut self) -> String {
        self.compactions += 1;
        format!("compact:{}", self.compactions)
    }

    /// Claude Code reports the result and the counts in two frames, in any order.
    fn compaction_ended(&mut self, state: CompactState, frame: &Value) {
        match (self.compaction.take(), state) {
            (Some(open), CompactState::Done) => {
                self.show_compaction(&open.key, state, frame);
                self.compaction = Some(Compaction { done: true, ..open });
            }
            (Some(open), _) => self.show_compaction(&open.key, state, frame),
            // The counts already told that it went well.
            (None, CompactState::Done) => {}
            (None, _) => {
                let key = self.next_compaction();
                self.show_compaction(&key, state, frame);
            }
        }
    }

    fn compacted(&mut self, frame: &Value) {
        let key = match self.compaction.take() {
            Some(open) => open.key,
            None => self.next_compaction(),
        };
        self.show_compaction(&key, CompactState::Done, frame);
        self.ask_context();
    }

    fn stop_compaction(&mut self) {
        if let Some(open) = self.compaction.take().filter(|open| !open.done) {
            self.show_compaction(&open.key, CompactState::Stopped, &Value::Null);
        }
    }

    fn stop_row(&mut self, id: &str) {
        if let Some(row) = self.rows.get_mut(id) {
            row.call.background = false;
            row.call.status = ToolStatus::Cancelled;
        }
        self.workflows.stop(id, crate::now());
        self.settle_row(id);
    }

    fn background_done(&mut self, frame: &Value) {
        let Some(id) = self.task_row(frame) else {
            return;
        };
        self.workflows.ended(&id, frame, crate::now());
        let stopped = self.workflows.is_stopped(&id);
        let Some(row) = self.rows.get_mut(&id).filter(|row| row.call.background) else {
            return;
        };
        row.call.background = false;
        row.call.status = match frame["status"].as_str() {
            _ if stopped => ToolStatus::Cancelled,
            Some("failed") => ToolStatus::Failed,
            Some("stopped" | "killed") => ToolStatus::Cancelled,
            _ => ToolStatus::Completed,
        };
        if let Some(summary) = frame["summary"].as_str().filter(|text| !text.is_empty()) {
            row.call.output = summary.to_owned();
        }
        self.settle_row(&id);
    }

    fn take_denied(&mut self, id: &str) -> bool {
        let position = self.denied.iter().position(|denied| denied == id);
        position.map(|at| self.denied.swap_remove(at)).is_some()
    }

    fn result(&mut self, frame: &Value) {
        let errors = result_errors(frame);
        if is_lost(frame) {
            self.emit(AgentEvent::ConversationLost);
        }
        if frame["startup_failure_reason"].is_string() {
            // The process ends by itself right after this.
            self.fatal = Some(errors.unwrap_or_else(|| "Claude Code could not start".into()));
            return;
        }
        let spent = self.spending.turn(frame);
        let Some(turn) = &mut self.turn else { return };
        turn.usage
            .get_or_insert_with(TokenUsage::default)
            .add(&spent);
        let failed = frame["is_error"].as_bool().unwrap_or(false);
        let aborted = frame["terminal_reason"]
            .as_str()
            .is_some_and(|reason| reason.starts_with("aborted"));
        let error = turn.api_error.take().or(errors.map(Failure::from));
        let error = error.filter(|_| failed);
        if turn.interrupting || aborted {
            return self.finish_turn(TurnStatus::Interrupted, None);
        }
        let queued = frame["queued_turn_count"].as_u64().unwrap_or_default();
        if queued > 0 {
            // A message sent meanwhile was not read yet: the work goes on with it.
            let later = usize::try_from(queued - 1).unwrap_or(usize::MAX);
            turn.due = turn.steers.saturating_sub(later);
            if let Some(error) = error {
                self.notice(NoticeLevel::Error, error.message);
            }
            return;
        }
        match failed {
            true => {
                let error = error.unwrap_or_else(|| "Claude Code reported an error".into());
                self.finish_turn(TurnStatus::Failed, Some(error));
            }
            false => self.finish_turn(TurnStatus::Completed, None),
        }
    }

    fn finish_turn(&mut self, status: TurnStatus, error: Option<Failure>) {
        let Some(turn) = self.turn.take() else {
            return;
        };
        self.refuse_asks(|machine, ask| {
            let member = ask.agent.as_deref();
            !member.is_some_and(|agent| machine.workflows.has_member(agent))
                && !machine.is_background(Some(&ask.tool_use_id))
        });
        let parents: Vec<Option<String>> = self.streams.keys().cloned().collect();
        for parent in parents {
            if !self.is_background(parent.as_deref()) {
                self.close_stream(parent.as_deref());
            }
        }
        let open: Vec<String> = self
            .rows
            .keys()
            .filter(|id| !self.is_background(Some(id)))
            .cloned()
            .collect();
        for id in open {
            self.stop_row(&id);
        }
        self.stop_compaction();
        self.quiet.clear();
        self.folders.clear();
        self.denied.clear();
        self.emit(AgentEvent::TurnEnded {
            status,
            error,
            usage: turn.usage,
            model: turn.model,
        });
        // The end of a turn closes its questions. What a subagent in the background waits
        // for is asked again.
        let again = self.asks.iter().map(|(id, ask)| AgentEvent::Request {
            id: id.clone(),
            item_key: ask.item_key.clone(),
            body: ask.body.clone(),
        });
        self.effects.events.extend(again);
        if turn.live {
            self.ask_context();
        }
    }

    /// Whether a row, or the row it belongs to, outlives the turn.
    fn is_background(&self, id: Option<&str>) -> bool {
        let mut id = id;
        // The row of a resumed subagent's first call is closed, yet it works again.
        let resumed = |call: &str| {
            let mut first = self.first_calls.iter();
            first.any(|(task, first)| first == call && self.running.contains_key(task))
        };
        // A chain is as long as subagents are nested. The bound only guards against a loop.
        for _ in 0..16 {
            if id.is_some_and(resumed) {
                return true;
            }
            let Some(row) = id.and_then(|id| self.rows.get(id)) else {
                return false;
            };
            if row.call.background {
                return true;
            }
            id = row.parent.as_deref();
        }
        false
    }

    fn ask_context(&mut self) {
        self.control(Control::Context, json!({ "subtype": "get_context_usage" }));
    }
}

/// Tools whose calls appear as something else than a tool row.
pub(super) fn is_quiet(name: &str) -> bool {
    matches!(name, "ExitPlanMode" | "AskUserQuestion") || tasks::is_task_tool(name)
}

fn user_frame(prompt: &Prompt) -> Value {
    let mut content: Vec<Value> = prompt
        .images
        .iter()
        .map(|image| {
            let data = BASE64_STANDARD.encode(&image.data);
            let source = json!({ "type": "base64", "media_type": image.mime, "data": data });
            json!({ "type": "image", "source": source })
        })
        .collect();
    if !prompt.text.is_empty() || content.is_empty() {
        content.push(json!({ "type": "text", "text": prompt.text }));
    }
    json!({
        "type": "user",
        "message": { "role": "user", "content": content },
        "parent_tool_use_id": null,
        "session_id": "",
        // Lets Claude Code cancel it from its queue when the user presses Stop.
        "uuid": uuid::Uuid::new_v4(),
    })
}

fn api_error(kind: &str, text: &str, model: Option<&str>) -> Failure {
    // The model itself was refused.
    if kind == "model_not_found" || text.contains("issue with the selected model") {
        let model = model.unwrap_or("This model");
        let message = format!(
            "{model} is not available: your account does not have it, or the installed Claude Code is too old for it. {UPDATE_HINT}"
        );
        return Failure::new(FailureClass::Other, message);
    }
    let class = match kind {
        "authentication_failed" | "oauth_org_not_allowed" => FailureClass::Auth,
        "rate_limit" | "billing_error" => FailureClass::UsageLimit,
        "server_error" | "overloaded" => FailureClass::Network,
        _ => FailureClass::Other,
    };
    let message = match kind {
        "authentication_failed" => {
            "Claude Code is signed out. Run `claude auth login` in a terminal, then try again."
                .to_owned()
        }
        _ if text.is_empty() => format!("The Claude API failed: {}", kind.replace('_', " ")),
        _ => plain(text),
    };
    Failure::new(class, message)
}

/// Whether there is no conversation with the id given to `--resume`. Older versions only say so
/// in words.
fn is_lost(frame: &Value) -> bool {
    let errors = frame["errors"].as_array().into_iter().flatten();
    let mut errors = errors.filter_map(Value::as_str);
    match frame["startup_failure_reason"].as_str() {
        Some(reason) => reason == "resume_target_not_found",
        None => errors.any(|error| error.starts_with("No conversation found with session ID")),
    }
}

fn result_errors(frame: &Value) -> Option<String> {
    let known = match frame["subtype"].as_str() {
        Some("error_max_turns") => Some("The agent reached its limit of steps for one turn"),
        Some("error_max_budget_usd") => Some("The agent reached its spending limit"),
        _ => None,
    };
    let errors: Vec<&str> = frame["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        // Diagnostics for Claude Code's own developers.
        .filter(|error| !error.starts_with("[ede_diagnostic]"))
        .collect();
    let text = known
        .map(str::to_owned)
        .or_else(|| (!errors.is_empty()).then(|| errors.join("\n")))
        .or_else(|| frame["result"].as_str().map(str::to_owned))?;
    let text = plain(&text).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_model_says_what_to_do() {
        let refused = api_error("model_not_found", "404", Some("claude-new"));
        assert!(refused.message.starts_with("claude-new is not available"));
        assert!(refused.message.contains("claude update"));
        let text = "There's an issue with the selected model (x). It may not exist";
        assert!(
            api_error("invalid_request", text, None)
                .message
                .starts_with("This model")
        );
        assert!(
            !api_error("overloaded", "busy", None)
                .message
                .contains("update")
        );
    }
}

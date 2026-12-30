//! The state of one Claude Code conversation, without any I/O.
//!
//! Commands and frames go in, events and frames come out of [`Machine::take`]. The
//! process around it can be replaced: see [`Machine::wants_restart`].

mod crew;
mod script;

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
const SHELLS: &str = "Bash|PowerShell|Monitor";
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

    fn respond(&mut self, request_id: &str, answer: RequestAnswer) {
        // The agent may have stopped waiting meanwhile.
        let Some(ask) = self.asks.remove(request_id) else {
            return;
        };
        self.workflows.answered(request_id);
        let allow = |input: Value, permissions: Vec<Value>| {
            let mut response = json!({ "behavior": "allow", "updatedInput": input });
            if !permissions.is_empty() {
                response["updatedPermissions"] = permissions.into();
            }
            response
        };
        let deny = |message: String| json!({ "behavior": "deny", "message": message });
        let response = match (answer, ask.tool.as_str()) {
            (RequestAnswer::Allow { scope }, _) => allow(ask.input, kept(scope, ask.suggestions)),
            (RequestAnswer::Answers { answers }, "AskUserQuestion") => {
                allow(with_answers(ask.input, &answers), Vec::new())
            }
            (RequestAnswer::ApprovePlan { mode }, "ExitPlanMode") => {
                self.config.mode = mode;
                self.config.plan = false;
                let mode = native_mode(mode);
                let update = json!({ "type": "setMode", "mode": mode, "destination": "session" });
                allow(ask.input, vec![update])
            }
            (RequestAnswer::RejectPlan { feedback }, _) => {
                deny(refusal("The user did not approve the plan", Some(feedback)))
            }
            (RequestAnswer::Deny { feedback }, tool) => {
                let what = match tool {
                    "AskUserQuestion" => "The user dismissed the questions",
                    _ => "The user declined this action",
                };
                deny(refusal(what, feedback))
            }
            (RequestAnswer::Answers { .. } | RequestAnswer::ApprovePlan { .. }, _) => {
                deny("The user's answer did not fit this request".to_owned())
            }
        };
        if response["behavior"] == "deny" {
            self.denied.push(ask.tool_use_id);
        }
        self.answer(request_id, response);
    }

    /// Nobody is going to answer these. Claude Code hears it too: a subagent in the
    /// background would wait for ever.
    fn refuse_asks(&mut self, which: impl Fn(&Self, &Ask) -> bool) {
        let ids: Vec<String> = self
            .asks
            .iter()
            .filter(|(_, ask)| which(self, ask))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.asks.remove(&id);
            self.workflows.answered(&id);
            let message = refusal("The user stopped the work before answering", None);
            self.answer(&id, json!({ "behavior": "deny", "message": message }));
            self.emit(AgentEvent::RequestCancelled { id });
        }
    }

    /// The process that asked is gone.
    fn forget_asks(&mut self) {
        for (id, _) in std::mem::take(&mut self.asks) {
            self.workflows.answered(&id);
            self.emit(AgentEvent::RequestCancelled { id });
        }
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

    fn stream_event(&mut self, frame: &Value) {
        let parent = frame["parent_tool_use_id"].as_str();
        let event = &frame["event"];
        let index = event["index"].as_u64().unwrap_or_default();
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.note_activity(parent);
                if parent.is_none() {
                    self.prompts_read();
                }
                self.close_stream(parent);
                let message = &event["message"];
                self.note_model(message, parent);
                let stream = Stream {
                    message: message["id"].as_str().unwrap_or_default().to_owned(),
                    blocks: Vec::new(),
                };
                self.streams.insert(parent.map(str::to_owned), stream);
            }
            "content_block_start" => self.block_started(parent, index, &event["content_block"]),
            "content_block_delta" => {
                let delta = &event["delta"];
                let text = delta["text"].as_str().or(delta["thinking"].as_str());
                self.append(parent, index, text.unwrap_or_default());
            }
            "content_block_stop" => {
                let stream = self.streams.get_mut(&parent.map(str::to_owned));
                let block = stream
                    .and_then(|stream| stream.blocks.iter_mut().find(|block| block.index == index));
                let event = block.and_then(|block| close_block(block, parent));
                self.effects.events.extend(event);
            }
            _ => {}
        }
    }

    fn block_started(&mut self, parent: Option<&str>, index: u64, content: &Value) {
        let kind = match content["type"].as_str() {
            Some("text") => BlockKind::Text,
            Some("thinking") => BlockKind::Thinking,
            Some("tool_use") => BlockKind::Tool,
            _ => return,
        };
        let stream = self.streams.entry(parent.map(str::to_owned)).or_default();
        let key = match content["id"].as_str() {
            Some(id) => id.to_owned(),
            None => format!("{}:{index}", stream.message),
        };
        stream.blocks.push(Block {
            index,
            kind,
            key: key.clone(),
            text: String::new(),
            closed: false,
            confirmed: false,
        });
        if kind == BlockKind::Tool {
            // The input is still being written, which takes a while for a large file.
            let name = content["name"].as_str().unwrap_or_default();
            if !is_quiet(name) {
                self.open_row(&key, name, Value::Null, parent);
            }
        } else {
            let text = content["text"].as_str().or(content["thinking"].as_str());
            self.append(parent, index, text.unwrap_or_default());
        }
    }

    fn append(&mut self, parent: Option<&str>, index: u64, text: &str) {
        let Some(stream) = self.streams.get_mut(&parent.map(str::to_owned)) else {
            return;
        };
        let block = stream.blocks.iter_mut().find(|block| block.index == index);
        let Some(block) = block.filter(|block| !text.is_empty() && !block.closed) else {
            return;
        };
        let first = block.text.is_empty();
        block.text.push_str(text);
        let event = if first {
            row(block, parent, true)
        } else {
            AgentEvent::Append {
                key: block.key.clone(),
                text: text.to_owned(),
            }
        };
        self.emit(event);
    }

    fn close_stream(&mut self, parent: Option<&str>) {
        if let Some(mut stream) = self.streams.remove(&parent.map(str::to_owned)) {
            let closed = stream.blocks.iter_mut();
            let events = closed.filter_map(|block| close_block(block, parent));
            self.effects.events.extend(events);
        }
    }

    fn note_model(&mut self, message: &Value, parent: Option<&str>) {
        let Some(model) = message["model"]
            .as_str()
            .filter(|model| *model != SYNTHETIC)
        else {
            return;
        };
        match (parent, &mut self.turn) {
            (Some(parent), _) => self.note_subagent_model(parent, model),
            (None, Some(turn)) => turn.model = Some(model.to_owned()),
            (None, None) => {}
        }
    }

    /// Complete blocks, usually one per frame, each after its stream events.
    fn assistant(&mut self, frame: &Value) {
        let parent = frame["parent_tool_use_id"].as_str();
        let message = &frame["message"];
        let blocks = message["content"].as_array().into_iter().flatten();
        if let Some(error) = frame["error"].as_str() {
            // The message is about the failure, and the result that follows repeats it.
            let text = tools::output(&message["content"]);
            if let Some(turn) = self.turn.as_mut().filter(|_| parent.is_none()) {
                let model = self.config.model.as_deref();
                turn.api_error = Some(api_error(error, &text, model));
            }
            return;
        }
        if message["model"] != SYNTHETIC {
            self.note_activity(parent);
            self.note_model(message, parent);
        }
        for (position, block) in blocks.enumerate() {
            match block["type"].as_str().unwrap_or_default() {
                "text" => self.complete_text(frame, position, BlockKind::Text, &block["text"]),
                "thinking" => {
                    self.complete_text(frame, position, BlockKind::Thinking, &block["thinking"]);
                }
                "tool_use" => self.tool_use(block, parent),
                _ => {}
            }
        }
    }

    fn complete_text(&mut self, frame: &Value, position: usize, kind: BlockKind, text: &Value) {
        let parent = frame["parent_tool_use_id"].as_str();
        let message = frame["message"]["id"].as_str().unwrap_or_default();
        let text = text.as_str().unwrap_or_default();
        let streamed = self
            .streams
            .get_mut(&parent.map(str::to_owned))
            .filter(|stream| stream.message == message)
            .and_then(|stream| {
                let mut blocks = stream.blocks.iter_mut();
                blocks.find(|block| block.kind == kind && !block.confirmed)
            });
        let mut unstreamed = Block {
            index: 0,
            kind,
            key: format!(
                "{message}:{}:{position}",
                frame["uuid"].as_str().unwrap_or_default()
            ),
            text: String::new(),
            closed: false,
            confirmed: false,
        };
        let block = streamed.unwrap_or(&mut unstreamed);
        block.confirmed = true;
        // The complete text wins over the pieces, unless it was withheld.
        if !text.is_empty() && block.text != text {
            text.clone_into(&mut block.text);
            block.closed = false;
        }
        let event = close_block(block, parent);
        self.effects.events.extend(event);
    }

    fn tool_use(&mut self, block: &Value, parent: Option<&str>) {
        let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else {
            return;
        };
        let input = block["input"].clone();
        if is_quiet(name) {
            match name {
                "TodoWrite" => self.todo(parent, tasks::todo_steps(&input)),
                "ExitPlanMode" => {
                    self.show_plan(id, &input);
                }
                _ => {}
            }
            self.quiet.insert(id.to_owned(), (name.to_owned(), input));
            return;
        }
        let path = input["file_path"].as_str().unwrap_or_default();
        if name == "Write" && with_slashes(path).contains("/plans/") {
            self.plan = input["content"].as_str().map(str::to_owned);
        }
        self.open_row(id, name, input, parent);
    }

    fn open_row(&mut self, id: &str, name: &str, input: Value, parent: Option<&str>) {
        let kind = tools::kind(name);
        let call = ToolCall {
            changes: tools::proposed(name, &input, &self.root),
            agent: (kind == ToolKind::Subagent).then(|| tools::subagent(name, &input)),
            ..ToolCall::new(name, kind, tools::title(name, &input, &self.root))
        };
        let call = ToolCall { input, ..call };
        let parent = parent.map(str::to_owned);
        self.item(id, parent.clone(), ItemBody::Tool(call.clone()));
        self.rows.insert(id.to_owned(), ToolRow { call, parent });
    }

    fn todo(&mut self, parent: Option<&str>, steps: Vec<PlanStep>) {
        let owner = parent.map(|parent| format!(":{parent}"));
        let key = format!("todo:{}{}", self.turns, owner.unwrap_or_default());
        self.item(&key, parent.map(str::to_owned), ItemBody::Todo { steps });
    }

    fn show_plan(&mut self, id: &str, input: &Value) -> Option<String> {
        let plan = input["plan"].as_str().filter(|plan| !plan.is_empty())?;
        let markdown = plan.to_owned();
        self.item(id, None, ItemBody::Plan { markdown });
        Some(plan.to_owned())
    }

    /// Tool results, and messages Claude Code writes in the user's name.
    fn user(&mut self, frame: &Value) {
        let Some(blocks) = frame["message"]["content"].as_array() else {
            return;
        };
        // Claude Code adds the messages that wait to the results it sends to the model.
        if frame["parent_tool_use_id"].is_null()
            && let Some(turn) = &mut self.turn
        {
            turn.due = turn.steers;
        }
        for block in blocks {
            if block["type"] == "tool_result"
                && let Some(id) = block["tool_use_id"].as_str()
            {
                self.tool_result(id, block, &frame["tool_use_result"]);
            }
        }
    }

    fn tool_result(&mut self, id: &str, block: &Value, result: &Value) {
        let failed = block["is_error"].as_bool().unwrap_or(false);
        let denied = self.take_denied(id);
        self.folders.remove(id);
        if let Some((name, input)) = self.quiet.remove(id) {
            if !failed && self.tasks.apply(&name, &input, result) {
                let steps = self.tasks.steps();
                self.todo(None, steps);
            }
            return;
        }
        let interrupting = self.turn.as_ref().is_some_and(|turn| turn.interrupting);
        let Some(row) = self.rows.get_mut(id) else {
            return;
        };
        let stopped = denied || interrupting;
        tools::settle(&mut row.call, block, result, &self.root, stopped);
        // Not every launch says so in its result: resuming a subagent and watching a
        // command do not.
        if !failed && self.running.values().any(|call| call == id) {
            row.call.background = true;
            row.call.status = ToolStatus::Running;
            row.call.exit_code = None;
        }
        self.launched(id, result);
        self.settle_row(id);
    }

    /// Publishes a row that returned. It is forgotten unless its work goes on.
    fn settle_row(&mut self, id: &str) {
        let Some(row) = self.rows.get_mut(id) else {
            return;
        };
        if let Some(agent) = &mut row.call.agent {
            agent.progress = None;
        }
        if !row.call.background {
            row.call.ended_at = Some(crate::now());
        }
        let (parent, call) = (row.parent.clone(), row.call.clone());
        if !call.background {
            self.rows.remove(id);
            self.task_ids.remove(id);
            self.streams.remove(&Some(id.to_owned()));
        }
        self.item(id, parent, ItemBody::Tool(call));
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

    fn control_request(&mut self, frame: &Value) {
        let Some(id) = frame["request_id"].as_str() else {
            return;
        };
        let request = &frame["request"];
        match request["subtype"].as_str().unwrap_or_default() {
            "can_use_tool" => self.ask(id, request),
            "hook_callback" => {
                self.hook(&request["input"]);
                // Says nothing about the call: the permissions decide as without it.
                self.answer(id, json!({}));
            }
            "elicitation" => self.answer(id, json!({ "action": "cancel" })),
            other => self.effects.frames.push(json!({
                "type": "control_response",
                "response": {
                    "subtype": "error",
                    "request_id": id,
                    "error": format!("{other} is not supported by {PRODUCT}"),
                },
            })),
        }
    }

    fn note_folder(&mut self, id: &str, call: &Value) {
        if let Some(folder) = call["cwd"].as_str() {
            self.folders.insert(id.to_owned(), folder.to_owned());
        }
    }

    fn ask(&mut self, id: &str, request: &Value) {
        let text = |key: &str| request[key].as_str().unwrap_or_default().to_owned();
        let (tool, tool_use_id) = (text("tool_name"), text("tool_use_id"));
        let input = request["input"].clone();
        let folder = self.folders.remove(&tool_use_id);
        let suggestions = match request["suppress_always_allow_rule"] == true {
            true => Vec::new(),
            false => lasting(&request["permission_suggestions"]),
        };
        let mut item_key = self
            .rows
            .contains_key(&tool_use_id)
            .then(|| tool_use_id.clone());
        let agent = request["agent_id"].as_str();
        let agent = agent.filter(|agent| self.workflows.has_member(agent));
        if let Some(agent) = agent {
            let run = self.workflows.row_with(agent).map(str::to_owned);
            item_key = item_key.or(run);
            self.workflows.asked(agent, id);
        }
        let body = match tool.as_str() {
            "AskUserQuestion" => RequestBody::Questions {
                questions: tools::questions(&input),
            },
            "ExitPlanMode" => {
                let shown = self.show_plan(&tool_use_id, &input).or_else(|| {
                    let plan = json!({ "plan": self.plan });
                    self.show_plan(&tool_use_id, &plan)
                });
                item_key = shown.is_some().then(|| tool_use_id.clone());
                RequestBody::Plan {
                    markdown: shown.unwrap_or_default(),
                }
            }
            _ => {
                let title = tools::title(&tool, &input, &self.root);
                let lasting = !suggestions.is_empty();
                let covers: Vec<&str> = suggestions.iter().map(|(what, _)| &**what).collect();
                let covers =
                    lasting.then(|| format!("“Always allow” would cover: {}", covers.join(", ")));
                let given = reason(request).filter(|reason| *reason != title);
                let reason: Vec<String> = given.into_iter().chain(covers).collect();
                RequestBody::Approval {
                    kind: tools::kind(&tool),
                    reason: (!reason.is_empty()).then(|| reason.join("\n")),
                    changes: tools::proposed(&tool, &input, &self.root),
                    can_allow_session: lasting,
                    can_allow_project: lasting,
                    title,
                    tool: tool.clone(),
                    input: in_folder(input.clone(), folder),
                }
            }
        };
        let ask = Ask {
            tool,
            tool_use_id,
            agent: agent.map(str::to_owned),
            input,
            suggestions: suggestions.into_iter().map(|(_, rule)| rule).collect(),
            item_key: item_key.clone(),
            body: body.clone(),
        };
        self.asks.insert(id.to_owned(), ask);
        self.emit(AgentEvent::Request {
            id: id.to_owned(),
            item_key,
            body,
        });
    }

    fn control_cancelled(&mut self, frame: &Value) {
        let id = frame["request_id"].as_str().unwrap_or_default();
        if self.asks.remove(id).is_some() {
            self.workflows.answered(id);
            self.emit(AgentEvent::RequestCancelled { id: id.to_owned() });
        }
    }

    fn control_response(&mut self, response: &Value) {
        let id = response["request_id"].as_str().unwrap_or_default();
        let Some(control) = self.controls.remove(id) else {
            return;
        };
        let error = (response["subtype"] == "error").then(|| {
            let error = response["error"].as_str().unwrap_or("unknown error");
            plain(error)
        });
        let answer = &response["response"];
        match (control, error) {
            (Control::Initialize, None) => {
                let models = claude_models(&answer["models"]);
                let own = self.config.model.clone();
                let current = own.or_else(|| claude_default(&answer["models"]));
                self.emit(AgentEvent::Models { models, current });
                self.set_commands(&answer["commands"]);
            }
            (Control::Initialize, Some(error)) => {
                self.fatal = Some(format!("Claude Code refused to start: {error}"));
            }
            (Control::StopTask(row), error) => self.stop_answered(&row, error),
            (Control::Mode(wanted), error) => self.mode_answered(wanted, answer, error),
            (Control::Model, Some(error)) => {
                let model = self.config.model.as_deref().unwrap_or("the usual one");
                let text = format!("The model was not changed to {model}: {error}. {UPDATE_HINT}");
                self.notice(NoticeLevel::Warning, text);
            }
            (Control::Settings, error) => {
                // Older versions only take these when they start.
                self.restart |= error.is_some();
                self.release_prompts();
            }
            (Control::Ultracode, None) => self.ultracode_answered(&answer["applied"]),
            (Control::Context, None) => {
                if let Some(used) = answer["totalTokens"].as_u64() {
                    let compacts = answer["isAutoCompactEnabled"] == true;
                    self.emit(AgentEvent::Context(ContextUsage {
                        used,
                        window: answer["maxTokens"].as_u64(),
                        auto_compact_at: answer["autoCompactThreshold"]
                            .as_u64()
                            .filter(|_| compacts),
                    }));
                }
            }
            (Control::Model, None)
            | (Control::Ultracode | Control::Context, Some(_))
            | (Control::Other, _) => {}
        }
    }

    fn ultracode_answered(&mut self, applied: &Value) {
        let asked_again = self
            .controls
            .values()
            .any(|control| matches!(control, Control::Settings | Control::Ultracode));
        // Without a word about it, nobody knows.
        if applied["ultracode"] == false
            && self.config.wants_ultracode()
            && !asked_again
            && !self.restart
        {
            let why = if applied["ultracodeAvailable"] == false {
                "this model does not have it, or workflows are turned off in the settings of \
                 Claude Code"
            } else {
                "Claude Code did not take it"
            };
            let text = format!("Ultracode is not on: {why}.");
            self.notice(NoticeLevel::Warning, text);
        }
    }

    fn mode_answered(&mut self, wanted: &str, answer: &Value, error: Option<String>) {
        let superseded = self
            .controls
            .values()
            .any(|control| matches!(control, Control::Mode(_)));
        let actual = answer["mode"].as_str().unwrap_or(wanted);
        let reason = match error {
            Some(error) => error,
            None if actual != wanted => format!("{wanted} mode is not available here"),
            None => return,
        };
        if !superseded {
            let text = format!("The permission mode was not changed: {reason}");
            self.notice(NoticeLevel::Warning, text);
        }
    }
}

/// The input to show, with the folder under the name that other agents use too. Claude Code gets
/// its own input back.
fn in_folder(mut input: Value, folder: Option<String>) -> Value {
    if let (Some(fields), Some(folder)) = (input.as_object_mut(), folder) {
        fields.insert("cwd".to_owned(), folder.into());
    }
    input
}

/// Tools whose calls appear as something else than a tool row.
pub(super) fn is_quiet(name: &str) -> bool {
    matches!(name, "ExitPlanMode" | "AskUserQuestion") || tasks::is_task_tool(name)
}

fn row(block: &Block, parent: Option<&str>, streaming: bool) -> AgentEvent {
    let text = block.text.clone();
    AgentEvent::Item {
        key: block.key.clone(),
        parent: parent.map(str::to_owned),
        body: match block.kind {
            BlockKind::Thinking => ItemBody::Reasoning { text, streaming },
            BlockKind::Text | BlockKind::Tool => ItemBody::Assistant { text, streaming },
        },
    }
}

/// The final row of a text block, once. Blocks without text have none.
fn close_block(block: &mut Block, parent: Option<&str>) -> Option<AgentEvent> {
    if block.closed || block.kind == BlockKind::Tool || block.text.is_empty() {
        return None;
    }
    block.closed = true;
    Some(row(block, parent, false))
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

/// The agent's proposals name where they are kept. The user's choice wins over it, and what
/// is kept for the project stays on this machine: it is not in the shared settings file.
fn kept(scope: AllowScope, mut suggestions: Vec<Value>) -> Vec<Value> {
    let destination = match scope {
        AllowScope::Once => return Vec::new(),
        AllowScope::Session => "session",
        AllowScope::Project => "localSettings",
    };
    for suggestion in &mut suggestions {
        suggestion["destination"] = destination.into();
    }
    suggestions
}

/// The proposals that can be told to the user in words, each with its words. The others are
/// left out: a change of the permission mode, above all, is made in the thread's settings.
fn lasting(suggestions: &Value) -> Vec<(String, Value)> {
    let suggestions = suggestions.as_array().into_iter().flatten();
    suggestions
        .filter_map(|suggestion| Some((covers(suggestion)?, suggestion.clone())))
        .collect()
}

fn covers(suggestion: &Value) -> Option<String> {
    let list = |key: &str| suggestion[key].as_array().filter(|list| !list.is_empty());
    let words: Vec<String> = match suggestion["type"].as_str()? {
        "addRules" if suggestion["behavior"] == "allow" => list("rules")?
            .iter()
            .map(|rule| {
                let tool = rule["toolName"].as_str()?;
                Some(match rule["ruleContent"].as_str() {
                    Some(content) => format!("{tool}({content})"),
                    None => format!("{tool}, whatever it does"),
                })
            })
            .collect::<Option<_>>()?,
        "addDirectories" => list("directories")?
            .iter()
            .map(|folder| Some(format!("the folder {}", folder.as_str()?)))
            .collect::<Option<_>>()?,
        _ => return None,
    };
    Some(plain(&words.join(", ")))
}

fn with_answers(
    mut input: Value,
    answers: &std::collections::BTreeMap<String, Vec<String>>,
) -> Value {
    let mut by_text = serde_json::Map::new();
    for question in tools::questions(&input) {
        if let Some(chosen) = answers
            .get(&question.id)
            .filter(|chosen| !chosen.is_empty())
        {
            by_text.insert(question.text, chosen.join(", ").into());
        }
    }
    if input.is_object() {
        input["answers"] = by_text.into();
    }
    input
}

fn refusal(what: &str, feedback: Option<String>) -> String {
    match feedback.filter(|text| !text.trim().is_empty()) {
        Some(feedback) => format!("{what} and said: {feedback}"),
        None => format!("{what}. Stop and wait for their next message."),
    }
}

fn reason(request: &Value) -> Option<String> {
    let given = request["decision_reason"]
        .as_str()
        .or(request["input"]["description"].as_str())?;
    let reason = plain(given).trim().to_owned();
    (!reason.is_empty()).then_some(reason)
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

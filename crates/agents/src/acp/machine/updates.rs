//! What the agent reports while it works: messages, tool calls, plans, commands.

use super::*;
use crate::acp::{
    text::{cut, plain},
    tools,
};

const COMMAND_CHARS: usize = 300;
const STEP_CHARS: usize = 500;
const RETRY_CHARS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Channel {
    Answer,
    Thought,
}

/// A message being written. Its row stays open until something else happens.
pub(super) struct TextRow {
    key: String,
    channel: Channel,
    message: Option<String>,
    text: String,
}

/// A tool call, as far as the agent has told.
pub(super) struct ToolRow {
    pub key: String,
    pub turn: u64,
    /// The kind as the agent wrote it.
    pub acp_kind: String,
    pub call: ToolCall,
    /// Files it touches, from every update.
    pub paths: Vec<String>,
    /// The user refused it: what fails after that was stopped, not broken.
    pub denied: bool,
    /// The agent named the tool itself.
    named: bool,
    /// Text content arrived, which is better than a raw result.
    has_text: bool,
    diffs: Vec<FileChange>,
    located: Vec<FileChange>,
}

impl ToolRow {
    fn new(key: String, turn: u64) -> Self {
        Self {
            key,
            turn,
            acp_kind: String::new(),
            call: ToolCall {
                name: "tool".to_owned(),
                kind: ToolKind::Other,
                title: String::new(),
                status: ToolStatus::Running,
                input: Value::Null,
                output: String::new(),
                output_truncated: false,
                exit_code: None,
                changes: Vec::new(),
                ended_at: None,
            },
            paths: Vec::new(),
            denied: false,
            named: false,
            has_text: false,
            diffs: Vec::new(),
            located: Vec::new(),
        }
    }
}

/// The failed request an agent is trying again.
pub(super) struct Retry {
    key: String,
    attempt: u64,
    message: String,
    /// Between attempts, as opposed to in the middle of one.
    waiting: bool,
}

impl Machine {
    pub(super) fn session_update(&mut self, params: &Value) {
        let update = &params["update"];
        let theirs = match (params["sessionId"].as_str(), &self.session) {
            (Some(sent), Some(known)) => sent != known,
            _ => false,
        };
        if theirs {
            tracing::debug!("skipped an update of another session");
            return;
        }
        // Replays of earlier turns and stray updates after a turn are not news.
        let live = self.turn.is_some() && !self.loading;
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" if live => self.chunk(Channel::Answer, update),
            "agent_thought_chunk" if live => self.chunk(Channel::Thought, update),
            "tool_call" => {
                self.upsert_tool(update, true);
            }
            "tool_call_update" => {
                self.upsert_tool(update, false);
            }
            "plan" if live => self.plan(&update["entries"]),
            "available_commands_update" => self.set_commands(&update["availableCommands"]),
            "config_option_update" => {
                if self.settings.replace_options(&update["configOptions"]) {
                    self.emit_models();
                }
            }
            "current_mode_update" => {
                if let Some(mode) = update["currentModeId"].as_str() {
                    self.settings.set_current(Kind::Mode, mode);
                }
            }
            "session_info_update" if live => {
                if let Some(retry) = update["_meta"].get("opencode/retry") {
                    self.retry_meta(retry);
                }
            }
            "usage_update" => self.context(update),
            _ => {}
        }
    }

    /// Stops writing the open message.
    pub(super) fn close_text(&mut self) {
        let Some(row) = self.text.take() else {
            return;
        };
        let body = match row.channel {
            Channel::Answer => ItemBody::Assistant {
                text: row.text,
                streaming: false,
            },
            Channel::Thought => ItemBody::Reasoning {
                text: row.text,
                streaming: false,
            },
        };
        self.emit(AgentEvent::Item {
            key: row.key,
            parent: None,
            body,
        });
    }

    fn chunk(&mut self, channel: Channel, update: &Value) {
        let Some(text) = content_text(&update["content"]).filter(|text| !text.is_empty()) else {
            return;
        };
        let message = update["messageId"].as_str().map(str::to_owned);
        let same = |row: &TextRow| {
            row.channel == channel
                && (row.message.is_none() || message.is_none() || row.message == message)
        };
        if let Some(row) = self.text.as_mut().filter(|row| same(row)) {
            row.text.push_str(&text);
            row.message = row.message.take().or(message);
            let key = row.key.clone();
            self.emit(AgentEvent::Append { key, text });
            return;
        }
        self.close_text();
        self.rows += 1;
        let key = format!(
            "{}:{}",
            match channel {
                Channel::Answer => "message",
                Channel::Thought => "thought",
            },
            self.rows
        );
        let body = match channel {
            Channel::Answer => ItemBody::Assistant {
                text: text.clone(),
                streaming: true,
            },
            Channel::Thought => ItemBody::Reasoning {
                text: text.clone(),
                streaming: true,
            },
        };
        self.emit(AgentEvent::Item {
            key: key.clone(),
            parent: None,
            body,
        });
        self.text = Some(TextRow {
            key,
            channel,
            message,
            text,
        });
    }

    /// Creates or changes a tool row from a `tool_call` (`fresh`), a `tool_call_update`
    /// or the call inside a permission request. Only the fields present change. Returns
    /// the call's id when there is a row.
    pub(super) fn upsert_tool(&mut self, update: &Value, fresh: bool) -> Option<String> {
        let id = update["toolCallId"].as_str().filter(|id| !id.is_empty())?;
        let live = self.turn.is_some() && !self.loading;
        let create = match self.tools.get(id) {
            None => true,
            // Some agents announce a call again to change it.
            Some(row) => fresh && row.turn != self.turns,
        };
        if create && !live {
            return None;
        }
        if create {
            self.close_text();
            self.rows += 1;
            let row = ToolRow::new(format!("tool:{}", self.rows), self.turns);
            self.tools.insert(id.to_owned(), row);
        }
        let cancelling = self.turn.as_ref().is_some_and(|turn| turn.cancelled);
        let row = self.tools.get_mut(id)?;
        let before = (!create).then(|| row.call.clone());
        let stopped = cancelling || row.denied;
        merge(row, update, &self.root, stopped);
        let (key, call) = (row.key.clone(), row.call.clone());
        self.publish_tool(key, before, call);
        Some(id.to_owned())
    }

    fn publish_tool(&mut self, key: String, before: Option<ToolCall>, call: ToolCall) {
        let Some(before) = before else {
            self.emit(AgentEvent::Item {
                key,
                parent: None,
                body: ItemBody::Tool(call),
            });
            return;
        };
        if before == call {
            return;
        }
        // A command that keeps printing: say what was added, not everything again.
        let grown = call.output.strip_prefix(before.output.as_str());
        let only_output = ToolCall {
            output: before.output.clone(),
            ..call.clone()
        } == before;
        match grown.filter(|added| only_output && !added.is_empty()) {
            Some(added) => {
                let text = added.to_owned();
                self.emit(AgentEvent::Append { key, text });
            }
            None => self.emit(AgentEvent::Item {
                key,
                parent: None,
                body: ItemBody::Tool(call),
            }),
        }
    }

    /// Calls that have not ended when their turn does never will.
    pub(super) fn stop_tools(&mut self) {
        let turn = self.turns;
        let mut stopped = Vec::new();
        for row in self.tools.values_mut() {
            if row.turn == turn && row.call.status == ToolStatus::Running {
                row.call.status = ToolStatus::Cancelled;
                row.call.ended_at = Some(now());
                stopped.push((row.key.clone(), row.call.clone()));
            }
        }
        // The same order every time, whatever the map says.
        stopped.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, call) in stopped {
            self.emit(AgentEvent::Item {
                key,
                parent: None,
                body: ItemBody::Tool(call),
            });
        }
    }

    fn plan(&mut self, entries: &Value) {
        let steps: Vec<PlanStep> = entries
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let text = cut(&plain(entry["content"].as_str()?), STEP_CHARS)
                    .trim()
                    .to_owned();
                let status = match entry["status"].as_str() {
                    Some("in_progress") => StepStatus::Active,
                    Some("completed") => StepStatus::Done,
                    _ => StepStatus::Pending,
                };
                (!text.is_empty()).then_some(PlanStep { text, status })
            })
            .collect();
        // Nothing to show, and nothing shown before.
        if steps.is_empty() && self.todo != Some(self.turns) {
            return;
        }
        self.todo = Some(self.turns);
        self.steps.clone_from(&steps);
        let key = format!("todo:{}", self.turns);
        self.emit(AgentEvent::Item {
            key,
            parent: None,
            body: ItemBody::Todo { steps },
        });
    }

    fn set_commands(&mut self, list: &Value) {
        let commands: Vec<SlashCommand> = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|command| {
                let name = command["name"].as_str()?.trim().trim_start_matches('/');
                let text = |value: &Value, max| {
                    cut(&plain(value.as_str().unwrap_or_default()), max)
                        .trim()
                        .to_owned()
                };
                (!name.is_empty() && !name.contains(char::is_whitespace)).then(|| SlashCommand {
                    name: name.to_owned(),
                    description: text(&command["description"], COMMAND_CHARS),
                    argument_hint: text(&command["input"]["hint"], COMMAND_CHARS),
                })
            })
            .collect();
        // Some agents send the same list again and again.
        if self.commands_sent.as_ref() != Some(&commands) {
            self.commands_sent = Some(commands.clone());
            self.emit(AgentEvent::Commands { commands });
        }
    }

    fn context(&mut self, update: &Value) {
        let Some(used) = update["used"].as_u64() else {
            return;
        };
        let usage = ContextUsage {
            used,
            window: update["size"].as_u64().filter(|size| *size > 0),
        };
        if self.context_sent != Some(usage) {
            self.context_sent = Some(usage);
            self.emit(AgentEvent::Context(usage));
        }
    }

    /// The agent is trying a failed model request again. One row says so, in place.
    fn retry_meta(&mut self, retry: &Value) {
        let Some(info) = retry.as_object() else {
            // Between attempts the agent clears it.
            if let Some(known) = &mut self.retry {
                known.waiting = false;
            }
            self.publish_retry();
            return;
        };
        let error = &info["error"];
        let message = [&error["message"], &error["type"]]
            .into_iter()
            .filter_map(Value::as_str)
            .map(|text| cut(&plain(text), RETRY_CHARS).trim().to_owned())
            .find(|text| !text.is_empty())
            .unwrap_or_else(|| "an unknown error".to_owned());
        let key = format!("retry:{}", self.turns);
        self.retry = Some(Retry {
            key,
            attempt: info.get("attempt").and_then(Value::as_u64).unwrap_or(1),
            message,
            waiting: true,
        });
        self.publish_retry();
    }

    fn publish_retry(&mut self) {
        let Some(retry) = &self.retry else {
            return;
        };
        let (level, text) = if retry.waiting {
            (
                NoticeLevel::Warning,
                format!(
                    "The model request failed: {}. Retrying (attempt {}).",
                    retry.message, retry.attempt
                ),
            )
        } else {
            (
                NoticeLevel::Info,
                format!(
                    "Sending the model request again (attempt {}) after: {}",
                    retry.attempt, retry.message
                ),
            )
        };
        let key = retry.key.clone();
        self.emit(AgentEvent::Item {
            key,
            parent: None,
            body: ItemBody::Notice { level, text },
        });
    }

    /// The turn ended: a row that says "retrying" would be stale if the retry worked.
    pub(super) fn settle_retry(&mut self, status: TurnStatus) {
        let Some(retry) = self.retry.take() else {
            return;
        };
        let (level, text) = if status == TurnStatus::Completed {
            (
                NoticeLevel::Info,
                format!(
                    "The model request went through on attempt {}.",
                    retry.attempt
                ),
            )
        } else {
            (
                NoticeLevel::Warning,
                format!(
                    "The model request failed: {}. The turn stopped during attempt {}.",
                    retry.message, retry.attempt
                ),
            )
        };
        self.emit(AgentEvent::Item {
            key: retry.key,
            parent: None,
            body: ItemBody::Notice { level, text },
        });
    }
}

/// Changes the fields of a row the update carries.
fn merge(row: &mut ToolRow, update: &Value, root: &Root, cancelling: bool) {
    if let Some(title) = update["title"].as_str() {
        row.call.title = tools::title(title);
    }
    if let Some(kind) = update["kind"].as_str() {
        row.acp_kind = kind.to_owned();
        row.call.kind = tools::kind(kind);
    }
    if let Some(name) = update["name"].as_str().filter(|name| !name.is_empty()) {
        row.call.name = cut(&plain(name), 100).to_owned();
        row.named = true;
    }
    if !row.named && !row.acp_kind.is_empty() {
        row.call.name.clone_from(&row.acp_kind);
    }
    for path in tools::paths(update) {
        if !row.paths.contains(&path) {
            row.paths.push(path);
        }
    }
    let located = tools::located_changes(&row.acp_kind, update, root);
    if !located.is_empty() {
        row.located = located;
    }
    if update["content"].is_array() {
        let shown = tools::shown(&update["content"], root);
        row.has_text = !shown.output.is_empty();
        row.call.output = shown.output;
        row.diffs = shown.changes;
    }
    row.call.changes = if row.diffs.is_empty() {
        row.located.clone()
    } else {
        row.diffs.clone()
    };
    if !update["rawInput"].is_null() {
        row.call.input = update["rawInput"].clone();
    }
    let raw = &update["rawOutput"];
    if !raw.is_null() {
        if !row.has_text
            && let Some(text) = tools::raw_output(raw)
        {
            row.call.output = text;
        }
        if let Some(code) = tools::exit_code(raw) {
            row.call.exit_code = Some(code);
        }
    }
    if let Some(status) = update["status"].as_str().and_then(tools::status) {
        // What fails because the user stopped it was not a failure.
        row.call.status = match status {
            ToolStatus::Failed if cancelling => ToolStatus::Cancelled,
            status => status,
        };
    }
    if tools::is_done(row.call.status) && row.call.ended_at.is_none() {
        row.call.ended_at = Some(now());
    }
    if row.call.status == ToolStatus::Completed
        && row.call.kind == ToolKind::Command
        && row.call.exit_code.is_none()
    {
        row.call.exit_code = Some(0);
    }
}

/// The text of a block of content. Things that are not text are told in words.
fn content_text(content: &Value) -> Option<String> {
    match content["type"].as_str()? {
        "text" => content["text"].as_str().map(str::to_owned),
        "image" => Some("[image]".to_owned()),
        "audio" => Some("[audio]".to_owned()),
        "resource_link" => {
            let name = content["name"].as_str().filter(|name| !name.is_empty());
            let uri = content["uri"].as_str().unwrap_or_default();
            Some(match name {
                Some(name) => format!("[{name}]({uri})"),
                None => uri.to_owned(),
            })
        }
        "resource" => {
            let resource = &content["resource"];
            let text = resource["text"]
                .as_str()
                .or_else(|| resource["uri"].as_str());
            text.map(str::to_owned)
        }
        _ => None,
    }
}

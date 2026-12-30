//! The messages of the model, whole or as they are written, and the rows of its tool calls.

use super::*;

impl Machine {
    pub(super) fn stream_event(&mut self, frame: &Value) {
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

    pub(super) fn block_started(&mut self, parent: Option<&str>, index: u64, content: &Value) {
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

    pub(super) fn append(&mut self, parent: Option<&str>, index: u64, text: &str) {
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

    pub(super) fn close_stream(&mut self, parent: Option<&str>) {
        if let Some(mut stream) = self.streams.remove(&parent.map(str::to_owned)) {
            let closed = stream.blocks.iter_mut();
            let events = closed.filter_map(|block| close_block(block, parent));
            self.effects.events.extend(events);
        }
    }

    pub(super) fn note_model(&mut self, message: &Value, parent: Option<&str>) {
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
    pub(super) fn assistant(&mut self, frame: &Value) {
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

    pub(super) fn complete_text(
        &mut self,
        frame: &Value,
        position: usize,
        kind: BlockKind,
        text: &Value,
    ) {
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

    pub(super) fn tool_use(&mut self, block: &Value, parent: Option<&str>) {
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

    pub(super) fn open_row(&mut self, id: &str, name: &str, input: Value, parent: Option<&str>) {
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

    pub(super) fn todo(&mut self, parent: Option<&str>, steps: Vec<PlanStep>) {
        let owner = parent.map(|parent| format!(":{parent}"));
        let key = format!("todo:{}{}", self.turns, owner.unwrap_or_default());
        self.item(&key, parent.map(str::to_owned), ItemBody::Todo { steps });
    }

    pub(super) fn show_plan(&mut self, id: &str, input: &Value) -> Option<String> {
        let plan = input["plan"].as_str().filter(|plan| !plan.is_empty())?;
        let markdown = plan.to_owned();
        self.item(id, None, ItemBody::Plan { markdown });
        Some(plan.to_owned())
    }

    /// Tool results, and messages Claude Code writes in the user's name.
    pub(super) fn user(&mut self, frame: &Value) {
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

    pub(super) fn tool_result(&mut self, id: &str, block: &Value, result: &Value) {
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
    pub(super) fn settle_row(&mut self, id: &str) {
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
}

pub(super) fn row(block: &Block, parent: Option<&str>, streaming: bool) -> AgentEvent {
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
pub(super) fn close_block(block: &mut Block, parent: Option<&str>) -> Option<AgentEvent> {
    if block.closed || block.kind == BlockKind::Tool || block.text.is_empty() {
        return None;
    }
    block.closed = true;
    Some(row(block, parent, false))
}

//! Agents that Codex started. Each works in a conversation of its own, whose lines arrive
//! among those of the main one.

use super::*;

/// One agent, and its row in the main conversation. It goes on when the turn ends.
#[derive(Debug)]
pub(super) struct Child {
    key: String,
    call: ToolCall,
    /// Its calls that have not returned, by row.
    open: BTreeMap<String, ToolCall>,
    /// Its last words, which are its answer once it is done.
    said: String,
}

impl Machine {
    /// Takes in what a call or a note of the main conversation tells about agents. Returns
    /// whether the item has its rows now.
    pub(super) fn note_agents(&mut self, params: &Value, done: bool) -> bool {
        let item = &params["item"];
        let Some(key) = Self::row_key(params) else {
            return false;
        };
        match item["type"].as_str() {
            Some("subAgentActivity") => {
                self.agent_activity(&key, item);
                true
            }
            Some("collabAgentToolCall") => {
                let begins = item["tool"] == "spawnAgent" && self.spawned(&key, item, done);
                self.agent_states(&item["agentsStates"]);
                begins
            }
            _ => false,
        }
    }

    fn spawned(&mut self, key: &str, item: &Value, done: bool) -> bool {
        let agents = item["receiverThreadIds"].as_array();
        let agents: Vec<&str> = agents
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if agents.is_empty() || (done && item["status"] == "failed") {
            return false;
        }
        for (at, agent) in agents.into_iter().enumerate() {
            if self.children.contains_key(agent) {
                continue;
            }
            let Shape::Tool(call) = items::shape(item, &self.root, false, now()) else {
                return false;
            };
            // The row of the call becomes the one of the first agent.
            let key = match at {
                0 => key.to_owned(),
                _ => format!("{key}:{agent}"),
            };
            self.rows.remove(&key);
            self.adopt(agent, key, *call);
        }
        true
    }

    fn agent_activity(&mut self, key: &str, item: &Value) {
        let Some(agent) = item["agentThreadId"].as_str() else {
            return;
        };
        if self.thread.as_deref() == Some(agent) {
            return;
        }
        match item["kind"].as_str() {
            Some("started") if !self.children.contains_key(agent) => {
                let name = item["agentPath"].as_str().unwrap_or("agent");
                let name = one_line(name, NOTICE_CHARS);
                self.adopt(agent, key.to_owned(), items::agent(&name, "", None));
            }
            Some("interrupted") => self.child_ended(agent, ToolStatus::Cancelled, None),
            Some("completed") => self.child_ended(agent, ToolStatus::Completed, None),
            _ => {}
        }
    }

    fn adopt(&mut self, agent: &str, key: String, mut call: ToolCall) {
        call.background = true;
        call.status = ToolStatus::Running;
        self.item(&key, ItemBody::Tool(call.clone()));
        let child = Child {
            key,
            call,
            open: BTreeMap::new(),
            said: String::new(),
        };
        self.children.insert(agent.to_owned(), child);
    }

    fn agent_states(&mut self, states: &Value) {
        for (agent, state) in states.as_object().into_iter().flatten() {
            let status = match state["status"].as_str() {
                Some("completed") => ToolStatus::Completed,
                Some("interrupted" | "shutdown") => ToolStatus::Cancelled,
                Some("errored" | "notFound") => ToolStatus::Failed,
                _ => continue,
            };
            self.child_ended(agent, status, state["message"].as_str());
        }
    }

    fn child_ended(&mut self, agent: &str, status: ToolStatus, said: Option<&str>) {
        let Some(child) = self.children.get_mut(agent) else {
            return;
        };
        if !child.call.is_running() {
            return;
        }
        let now = now();
        child.call.status = status;
        child.call.background = false;
        child.call.ended_at = Some(now);
        let said = said.unwrap_or(&child.said);
        if !said.trim().is_empty() {
            child.call.output = fit(said, MAX_OUTPUT).to_owned();
        }
        let left = std::mem::take(&mut child.open);
        let (key, call) = (child.key.clone(), child.call.clone());
        for (row, call) in left {
            self.child_item(&key, row, ItemBody::Tool(items::abandoned(call, now)));
        }
        self.item(&key, ItemBody::Tool(call));
    }

    fn child_item(&mut self, parent: &str, key: String, body: ItemBody) {
        self.emit(AgentEvent::Item {
            key,
            parent: Some(parent.to_owned()),
            body,
        });
    }

    /// Lines of the conversation of another agent. False when it is not known.
    pub(super) fn child_notification(&mut self, method: &str, params: &Value) -> bool {
        let agent = params["threadId"].as_str().unwrap_or_default();
        if !self.children.contains_key(agent) {
            return false;
        }
        match method {
            "item/started" | "item/completed" => {
                self.child_did(agent, params, method == "item/completed");
            }
            "item/fileChange/patchUpdated" => self.child_patch_updated(agent, params),
            "turn/started" => self.child_goes_on(agent),
            "turn/completed" => {
                let turn = &params["turn"];
                let (status, said) = match turn["status"].as_str() {
                    Some("interrupted") => (ToolStatus::Cancelled, None),
                    Some("failed") => {
                        let failure = usage::failure(&turn["error"]);
                        (ToolStatus::Failed, Some(failure.message))
                    }
                    Some("inProgress") => return true,
                    _ => (ToolStatus::Completed, None),
                };
                self.child_ended(agent, status, said.as_deref());
            }
            "thread/tokenUsage/updated" => {
                let total = params["tokenUsage"]["total"]["totalTokens"].as_u64();
                self.change_child(agent, |info| info.tokens = total.or(info.tokens));
            }
            _ => {}
        }
        true
    }

    /// It was given more to do.
    fn child_goes_on(&mut self, agent: &str) {
        let Some(child) = self.children.get_mut(agent) else {
            return;
        };
        if !child.call.is_running() {
            child.call.status = ToolStatus::Running;
            child.call.background = true;
            child.call.ended_at = None;
            let (key, call) = (child.key.clone(), child.call.clone());
            self.item(&key, ItemBody::Tool(call));
        }
    }

    fn change_child(&mut self, agent: &str, change: impl FnOnce(&mut SubagentInfo)) {
        let Some(child) = self.children.get_mut(agent) else {
            return;
        };
        let Some(info) = &mut child.call.agent else {
            return;
        };
        let before = info.clone();
        change(info);
        if *info != before {
            let (key, call) = (child.key.clone(), child.call.clone());
            self.item(&key, ItemBody::Tool(call));
        }
    }

    fn child_did(&mut self, agent: &str, params: &Value, done: bool) {
        // It can have agents of its own, which are shown next to it.
        if self.note_agents(params, done) {
            return;
        }
        let Some(row) = Self::row_key(params) else {
            return;
        };
        let item = &params["item"];
        if done {
            self.patches.remove(&row);
        } else {
            self.note_patch(&row, item);
        }
        let shape = items::shape(item, &self.root, done, now());
        let Some(child) = self.children.get_mut(agent) else {
            return;
        };
        let parent = child.key.clone();
        if item["type"] == "userMessage" {
            let parts = item["content"].as_array().into_iter().flatten();
            let text: Vec<&str> = parts.filter_map(|part| part["text"].as_str()).collect();
            if child.call.input["prompt"] == "" && !text.is_empty() {
                child.call.input["prompt"] = text.concat().into();
                let call = child.call.clone();
                self.item(&parent, ItemBody::Tool(call));
            }
            return;
        }
        let body = match shape {
            // Its text comes whole: nobody reads along word by word.
            Shape::Text { thought, text } if done && !text.trim().is_empty() => {
                if !thought {
                    child.said.clone_from(&text);
                }
                let row = TextRow {
                    thought,
                    text,
                    shown: true,
                };
                text_body(&row, false)
            }
            Shape::Tool(call) => {
                if done {
                    child.open.remove(&row);
                } else {
                    child.open.insert(row.clone(), (*call).clone());
                }
                ItemBody::Tool(*call)
            }
            _ => return,
        };
        self.child_item(&parent, row, body);
    }

    fn child_patch_updated(&mut self, agent: &str, params: &Value) {
        let Some(row) = Self::row_key(params) else {
            return;
        };
        self.note_patch(&row, params);
        let changes = patch::changes(&params["changes"], &self.root);
        let Some(child) = self.children.get_mut(agent) else {
            return;
        };
        let Some(call) = child.open.get_mut(&row) else {
            return;
        };
        call.title = patch::title(&changes);
        call.changes = changes;
        let (parent, body) = (child.key.clone(), ItemBody::Tool(call.clone()));
        self.child_item(&parent, row, body);
    }

    /// A call that another agent makes, by its row.
    pub(super) fn child_call(&self, key: &str) -> Option<&ToolCall> {
        self.children.values().find_map(|child| child.open.get(key))
    }
}

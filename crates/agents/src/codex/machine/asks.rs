//! What Codex asks of the user, and how the answers read to it.

use super::*;

impl Machine {
    pub(super) fn respond(&mut self, request_id: &str, answer: RequestAnswer) {
        if self.decide_plan(request_id, &answer) {
            return;
        }
        // Codex may have stopped waiting meanwhile.
        let Some(ask) = self.asks.remove(request_id) else {
            return;
        };
        let answer = self.remember(ask.grants, answer);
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
    pub(super) fn cancel_asks(&mut self) {
        for (id, ask) in std::mem::take(&mut self.asks) {
            self.reply(ask.id, Ok(cancelled(&ask.kind)));
            self.emit(AgentEvent::RequestCancelled { id });
        }
    }

    pub(super) fn server_request(&mut self, id: Value, method: &str, params: &Value) {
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
    pub(super) fn ask(
        &mut self,
        id: Value,
        kind: AskKind,
        grants: Vec<String>,
        item_key: Option<String>,
        body: RequestBody,
    ) {
        if self.turn.is_none() {
            self.start_turn(true);
            self.emit(AgentEvent::TurnStarted);
        }
        let key = id.to_string();
        self.asks.insert(key.clone(), Ask { id, kind, grants });
        self.emit(AgentEvent::Request {
            id: key,
            item_key,
            body,
        });
    }

    /// The row the request is about, when it was shown.
    pub(super) fn row_of(&self, params: &Value) -> Option<String> {
        Self::row_key(params)
            .filter(|key| self.rows.contains_key(key) || self.child_call(key).is_some())
    }

    pub(super) fn command_approval(&mut self, id: Value, params: &Value) {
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
        // Codex keeps a command that is allowed for the conversation to the sandbox it was
        // allowed in, so this one is its own to remember.
        let session = can_allow_session(params) && !self.is_planning();
        let body = RequestBody::Approval {
            tool: tool.to_owned(),
            kind,
            title,
            reason: reason(params),
            input: asked_command(params),
            changes: Vec::new(),
            can_allow_session: session,
            can_allow_project: false,
        };
        let item_key = self.row_of(params);
        self.ask(
            id,
            AskKind::Decision { session },
            Vec::new(),
            item_key,
            body,
        );
    }

    pub(super) fn file_approval(&mut self, id: Value, params: &Value) {
        let grants = self.patch_grants(params);
        if self.accepts_patch(params) || self.is_granted(&grants) {
            return self.reply(id, Ok(json!({ "decision": "accept" })));
        }
        let session = can_allow_session(params) && !grants.is_empty() && !self.is_planning();
        let item_key = self.row_of(params);
        let changes = item_key.as_ref().and_then(|key| match self.rows.get(key) {
            Some(Row::Tool(call)) => Some(call.changes.clone()),
            _ => Some(self.child_call(key)?.changes.clone()),
        });
        let changes = changes.unwrap_or_default();
        // The wider right is always named, first: the words of Codex must not hide it.
        let grant = params["grantRoot"].as_str().map(|root| {
            format!(
                "Codex asks to write anywhere in {}.",
                self.root.shorten(root)
            )
        });
        let reason = with_grant(grant, reason(params));
        let body = RequestBody::Approval {
            tool: "apply_patch".to_owned(),
            kind: ToolKind::Edit,
            title: patch::title(&changes),
            reason,
            input: Value::Null,
            changes,
            can_allow_session: session,
            can_allow_project: false,
        };
        self.ask(id, AskKind::Decision { session }, grants, item_key, body);
    }

    /// Codex asks before an MCP tool runs, in the words of an MCP server asking for
    /// input. Only that plain question is answered; forms nobody can fill here are
    /// declined.
    pub(super) fn elicitation(&mut self, id: Value, params: &Value) {
        let meta = &params["_meta"];
        let plain = params["requestedSchema"]["properties"]
            .as_object()
            .is_none_or(Map::is_empty);
        if params["mode"] != "form" || meta["codex_approval_kind"] != "mcp_tool_call" || !plain {
            return self.reply(id, Ok(json!({ "action": "decline", "content": null })));
        }
        let named = |name: &'_ Value| {
            let name = name.as_str().filter(|name| !name.trim().is_empty());
            name.map(str::to_owned)
        };
        let (server, tool) = (named(&params["serverName"]), named(&meta["tool_name"]));
        // Without both names, nothing tells this tool from another one.
        let grants: Vec<String> = match (&server, &tool) {
            (Some(server), Some(tool)) => vec![format!("tool:{}", json!([server, tool]))],
            _ => Vec::new(),
        };
        let server = server.as_deref().unwrap_or("mcp");
        let tool = tool.as_deref().unwrap_or("tool");
        let name = meta["tool_title"]
            .as_str()
            .filter(|title| !title.trim().is_empty());
        let persist = match &meta["persist"] {
            Value::String(mode) => mode == "session",
            Value::Array(modes) => modes.iter().any(|mode| mode == "session"),
            _ => false,
        };
        if self.is_granted(&grants) {
            return self.reply(id, Ok(json!({ "action": "accept", "content": null })));
        }
        let persist = persist && !grants.is_empty() && !self.is_planning();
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
        let grants = if persist { grants } else { Vec::new() };
        self.ask(id, AskKind::ToolCall { persist }, grants, None, body);
    }

    pub(super) fn permissions_approval(&mut self, id: Value, params: &Value) {
        let wanted = &params["permissions"];
        // Relative places in it are taken from the folder.
        let is_told = params["cwd"].as_str().is_some_and(|cwd| !cwd.is_empty())
            && wanted.as_object().is_some_and(|wanted| !wanted.is_empty());
        let grants = match is_told {
            true => vec![format!("rights:{}", json!([params["cwd"], wanted]))],
            false => Vec::new(),
        };
        if self.is_granted(&grants) {
            return self.reply(id, Ok(json!({ "permissions": wanted, "scope": "turn" })));
        }
        let body = RequestBody::Approval {
            tool: "permissions".to_owned(),
            kind: ToolKind::Other,
            title: "Extra permissions".to_owned(),
            reason: reason(params),
            input: params["permissions"].clone(),
            changes: Vec::new(),
            can_allow_session: !grants.is_empty() && !self.is_planning(),
            can_allow_project: false,
        };
        let kind = AskKind::Permissions(params["permissions"].clone());
        let item_key = self.row_of(params);
        self.ask(id, kind, grants, item_key, body);
    }

    pub(super) fn questions(&mut self, id: Value, params: &Value) {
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
            Vec::new(),
            item_key,
            RequestBody::Questions { questions },
        );
    }

    /// Somebody else answered, or Codex gave up.
    pub(super) fn resolved(&mut self, params: &Value) {
        let Some(id) = params.get("requestId").filter(|id| !id.is_null()) else {
            return;
        };
        if self.asks.remove(&id.to_string()).is_some() {
            self.emit(AgentEvent::RequestCancelled { id: id.to_string() });
        }
    }
}

/// How the user's answer reads to Codex, and the message to send after it.
pub(super) fn decide(kind: &AskKind, answer: RequestAnswer) -> (Value, Option<String>) {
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
        // Never comes here: the server keeps it.
        RequestAnswer::Secret { .. } => return (cancelled(kind), None),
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
        // What holds for longer is remembered here, never by Codex.
        AskKind::Permissions(permissions) if allowed => {
            json!({ "permissions": permissions, "scope": "turn" })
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

pub(super) fn cancelled(kind: &AskKind) -> Value {
    match kind {
        AskKind::Decision { .. } => json!({ "decision": "cancel" }),
        AskKind::Permissions(_) => json!({ "permissions": {}, "scope": "turn" }),
        AskKind::Questions(ids) => answered(ids, &BTreeMap::new()),
        AskKind::ToolCall { .. } => json!({ "action": "cancel", "content": null }),
    }
}

/// Every question gets an entry, answered or not.
pub(super) fn answered(ids: &[String], answers: &BTreeMap<String, Vec<String>>) -> Value {
    let all = ids.iter().map(|id| {
        (
            id.clone(),
            json!({ "answers": answers.get(id).cloned().unwrap_or_default() }),
        )
    });
    json!({ "answers": all.collect::<Map<String, Value>>() })
}

/// What the user agrees to: the whole command, wrapper included, its folder, and everything that
/// this version does not know, such as rights outside the sandbox.
pub(super) fn asked_command(params: &Value) -> Value {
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

pub(super) fn reason(params: &Value) -> Option<String> {
    let text = params["reason"].as_str()?.trim();
    (!text.is_empty()).then(|| cut(text, NOTICE_CHARS).to_owned())
}

fn with_grant(grant: Option<String>, reason: Option<String>) -> Option<String> {
    match (grant, reason) {
        (Some(grant), Some(reason)) => Some(format!("{grant} {reason}")),
        (grant, reason) => grant.or(reason),
    }
}

/// Codex lists what it accepts. A list without the choice means there is none.
pub(super) fn can_allow_session(params: &Value) -> bool {
    match params["availableDecisions"].as_array() {
        Some(list) => list.iter().any(|decision| decision == "acceptForSession"),
        None => true,
    }
}

pub(super) fn question(question: &Value) -> Option<Question> {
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
mod grant_tests {
    use super::with_grant;

    #[test]
    fn a_reason_does_not_hide_the_wider_right() {
        let grant = || Some("G.".to_owned());
        let reason = || Some("R.".to_owned());
        assert_eq!(with_grant(grant(), reason()).as_deref(), Some("G. R."));
        assert_eq!(with_grant(grant(), None).as_deref(), Some("G."));
        assert_eq!(with_grant(None, reason()).as_deref(), Some("R."));
        assert_eq!(with_grant(None, None), None);
    }
}

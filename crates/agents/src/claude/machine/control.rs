//! The control protocol, in both directions: what Claude Code asks the user, and its answers to our requests.

use super::*;

impl Machine {
    pub(super) fn respond(&mut self, request_id: &str, answer: RequestAnswer) {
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
            // A secret never comes here: the server keeps it.
            (
                RequestAnswer::Answers { .. }
                | RequestAnswer::ApprovePlan { .. }
                | RequestAnswer::Secret { .. },
                _,
            ) => deny("The user's answer did not fit this request".to_owned()),
        };
        if response["behavior"] == "deny" {
            self.denied.push(ask.tool_use_id);
        }
        self.answer(request_id, response);
    }

    /// Nobody is going to answer these. Claude Code hears it too: a subagent in the
    /// background would wait for ever.
    pub(super) fn refuse_asks(&mut self, which: impl Fn(&Self, &Ask) -> bool) {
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
    pub(super) fn forget_asks(&mut self) {
        for (id, _) in std::mem::take(&mut self.asks) {
            self.workflows.answered(&id);
            self.emit(AgentEvent::RequestCancelled { id });
        }
    }

    pub(super) fn control_request(&mut self, frame: &Value) {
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

    pub(super) fn note_folder(&mut self, id: &str, call: &Value) {
        if let Some(folder) = call["cwd"].as_str() {
            self.folders.insert(id.to_owned(), folder.to_owned());
        }
    }

    pub(super) fn ask(&mut self, id: &str, request: &Value) {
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

    pub(super) fn control_cancelled(&mut self, frame: &Value) {
        let id = frame["request_id"].as_str().unwrap_or_default();
        if self.asks.remove(id).is_some() {
            self.workflows.answered(id);
            self.emit(AgentEvent::RequestCancelled { id: id.to_owned() });
        }
    }

    pub(super) fn control_response(&mut self, response: &Value) {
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

    pub(super) fn ultracode_answered(&mut self, applied: &Value) {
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

    pub(super) fn mode_answered(&mut self, wanted: &str, answer: &Value, error: Option<String>) {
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

/// The agent's proposals name where they are kept. The user's choice wins over it, and what
/// is kept for the project stays on this machine: it is not in the shared settings file.
pub(super) fn kept(scope: AllowScope, mut suggestions: Vec<Value>) -> Vec<Value> {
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
pub(super) fn lasting(suggestions: &Value) -> Vec<(String, Value)> {
    let suggestions = suggestions.as_array().into_iter().flatten();
    suggestions
        .filter_map(|suggestion| Some((covers(suggestion)?, suggestion.clone())))
        .collect()
}

pub(super) fn covers(suggestion: &Value) -> Option<String> {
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

pub(super) fn with_answers(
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

pub(super) fn refusal(what: &str, feedback: Option<String>) -> String {
    match feedback.filter(|text| !text.trim().is_empty()) {
        Some(feedback) => format!("{what} and said: {feedback}"),
        None => format!("{what}. Stop and wait for their next message."),
    }
}

pub(super) fn reason(request: &Value) -> Option<String> {
    let given = request["decision_reason"]
        .as_str()
        .or(request["input"]["description"].as_str())?;
    let reason = plain(given).trim().to_owned();
    (!reason.is_empty()).then_some(reason)
}

/// The input to show, with the folder under the name that other agents use too. Claude Code gets
/// its own input back.
fn in_folder(mut input: Value, folder: Option<String>) -> Value {
    if let (Some(fields), Some(folder)) = (input.as_object_mut(), folder) {
        fields.insert("cwd".to_owned(), folder.into());
    }
    input
}

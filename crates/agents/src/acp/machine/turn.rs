//! One turn: sending the prompt, answering permission requests, stopping, and how it ends.

use super::*;
use crate::acp::{
    permission::{self, Offer},
    tools,
};
use crate::{rpc::INTERNAL_ERROR, text::plain};
use base64::{Engine, engine::general_purpose::STANDARD};

/// The agent's code for "this request was cancelled".
const REQUEST_CANCELLED: i64 = -32800;

/// The prompt being worked on.
pub(super) struct Turn {
    pub id: u64,
    /// The user asked to stop.
    pub cancelled: bool,
    /// The agent must have confirmed the stop by then.
    pub cancel_by: Option<Instant>,
}

/// A permission request the user has not answered yet.
pub(super) struct Ask {
    /// What clients know it by.
    pub id: String,
    /// What the agent knows it by.
    pub rpc_id: Value,
    pub offers: Vec<Offer>,
    /// The tool call it is about.
    pub call: Option<String>,
}

impl Machine {
    /// Starts the next prompt if the agent can take it.
    pub(super) fn release_prompts(&mut self) {
        if self.over || self.failure.is_some() || self.turn.is_some() || !self.is_ready() {
            return;
        }
        if self.wanted.plan && !self.settings.is_planning() {
            return self.refuse_to_plan();
        }
        let Some(prompt) = self.held.pop_front() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let blocks = self.blocks(prompt);
        self.turns += 1;
        self.turn = Some(Turn {
            id: self.turns,
            cancelled: false,
            cancel_by: None,
        });
        let turn = self.turns;
        self.call(
            Call::Prompt { turn },
            "session/prompt",
            json!({ "sessionId": session, "prompt": blocks }),
        );
    }

    /// The agent is not in the planning mode that the user counts on: it is not sent anything,
    /// as it would act at once.
    fn refuse_to_plan(&mut self) {
        let name = self.name();
        let why = if self.settings.can_plan() {
            "did not enter its planning mode"
        } else {
            "has no planning mode"
        };
        for _ in std::mem::take(&mut self.held) {
            let told = format!(
                "{name} {why}, so your message was not sent to it. Turn plan mode off, or choose another agent."
            );
            let failure = Failure::new(FailureClass::NoPlanMode, told);
            self.ended(TurnStatus::Failed, Some(failure), None);
        }
    }

    /// The content of a prompt. Images only go to agents that take them.
    fn blocks(&mut self, prompt: Prompt) -> Vec<Value> {
        let takes_images = self.agent.as_ref().is_some_and(|agent| agent.image);
        let mut blocks = Vec::new();
        if !prompt.text.is_empty() || prompt.images.is_empty() {
            blocks.push(json!({ "type": "text", "text": prompt.text }));
        }
        if takes_images {
            for image in &prompt.images {
                blocks.push(json!({
                    "type": "image",
                    "mimeType": image.mime,
                    "data": STANDARD.encode(&image.data),
                }));
            }
        } else if !prompt.images.is_empty() {
            let (name, count) = (self.name(), prompt.images.len());
            let noun = if count == 1 {
                "image was"
            } else {
                "images were"
            };
            self.notice(
                NoticeLevel::Warning,
                format!("{name} does not take images, so {count} {noun} left out."),
            );
        }
        blocks
    }

    /// Asks the agent to stop what it does. Prompts that never started are dropped.
    pub(super) fn interrupt(&mut self) {
        match &mut self.turn {
            Some(turn) if turn.cancelled => {}
            Some(turn) => {
                turn.cancelled = true;
                turn.cancel_by = Some(Instant::now() + CANCEL_GRACE);
                if let Some(session) = &self.session {
                    self.peer
                        .notify("session/cancel", json!({ "sessionId": session }));
                }
            }
            None => {
                for _ in std::mem::take(&mut self.held) {
                    self.ended(TurnStatus::Interrupted, None, None);
                }
            }
        }
        self.cancel_asks();
    }

    /// Nobody is going to answer these: the agent hears that the request is off.
    pub(super) fn cancel_asks(&mut self) {
        for ask in std::mem::take(&mut self.asks) {
            self.peer.respond(&ask.rpc_id, Ok(permission::cancelled()));
            self.emit(AgentEvent::RequestCancelled { id: ask.id });
        }
    }

    pub(super) fn respond(&mut self, request_id: &str, answer: &RequestAnswer) {
        let Some(at) = self.asks.iter().position(|ask| ask.id == request_id) else {
            tracing::debug!("an answer to a request nobody waits for");
            return;
        };
        let ask = self.asks.remove(at);
        if permission::is_impossible(&ask.offers, answer) {
            let name = self.name();
            self.notice(
                NoticeLevel::Warning,
                format!("{name} offers no way to allow this only once, so it was not allowed."),
            );
        }
        self.peer
            .respond(&ask.rpc_id, Ok(permission::answer(&ask.offers, answer)));
        match answer {
            RequestAnswer::ApprovePlan { mode } => {
                self.mode = *mode;
                self.planning = false;
                // The next wish to plan is a new one.
                self.wanted.plan = false;
                self.tried.clear();
            }
            RequestAnswer::Allow { .. } => {}
            _ => {
                if let Some(row) = ask.call.and_then(|call| self.tools.get_mut(&call)) {
                    row.denied = true;
                }
            }
        }
    }

    /// `session/request_permission`: answered by the mode when it allows, else by the user.
    pub(super) fn permission(&mut self, rpc_id: &Value, params: &Value) {
        let offers = permission::offers(&params["options"]);
        let tool = self.upsert_tool(&params["toolCall"], false);
        let stopping = self.turn.as_ref().is_some_and(|turn| turn.cancelled);
        if self.over || stopping {
            self.peer.respond(rpc_id, Ok(permission::cancelled()));
            return;
        }
        let row = tool.as_ref().and_then(|id| self.tools.get(id));
        let (kind, paths) = row.map_or_else(Default::default, |row| {
            (row.acp_kind.clone(), row.paths.clone())
        });
        if permission::is_pre_approved(self.mode, self.planning, &kind, &paths, &self.root)
            && let Some(answer) = permission::approve_once(&offers)
        {
            self.peer.respond(rpc_id, Ok(answer));
            return;
        }
        if self.turn.is_none() {
            // Nobody works with the agent now, and no end of a turn would close the question.
            self.peer.respond(rpc_id, Ok(permission::cancelled()));
            return;
        }
        let item_key = row.map(|row| row.key.clone());
        let call = row.map(|row| row.call.clone());
        let body = if kind == "switch_mode" {
            RequestBody::Plan {
                markdown: self.plan_markdown(call.as_ref()),
            }
        } else {
            let call = call.unwrap_or_else(|| unknown_call(&params["toolCall"]));
            RequestBody::Approval {
                tool: call.name,
                kind: call.kind,
                title: call.title,
                reason: permission::conditions(&offers),
                input: call.input,
                changes: call.changes,
                can_allow_session: permission::can_allow_session(&offers),
                can_allow_project: false,
            }
        };
        self.asked += 1;
        let id = format!("ask:{}", self.asked);
        self.asks.push(Ask {
            id: id.clone(),
            rpc_id: rpc_id.clone(),
            offers,
            call: tool,
        });
        self.emit(AgentEvent::Request { id, item_key, body });
    }

    /// What the agent plans to do, for the person who has to approve it.
    fn plan_markdown(&self, call: Option<&ToolCall>) -> String {
        if let Some(text) = call
            .map(|call| call.output.trim())
            .filter(|text| !text.is_empty())
        {
            return text.to_owned();
        }
        if !self.steps.is_empty() {
            let steps = self.steps.iter().enumerate();
            return steps
                .map(|(at, step)| format!("{}. {}", at + 1, step.text))
                .collect::<Vec<_>>()
                .join("\n");
        }
        call.map_or_else(
            || "Leave the planning mode?".to_owned(),
            |call| call.title.clone(),
        )
    }

    /// The answer to `session/prompt`: the only sign that a turn is over.
    pub(super) fn prompted(&mut self, turn: u64, result: Result<Value, RpcError>) {
        let Some(running) = self.turn.as_ref().filter(|running| running.id == turn) else {
            return;
        };
        let stopped = running.cancelled;
        let name = self.name();
        let (status, error, usage) = match result {
            Ok(reply) => self.stop_reason(&reply, &name),
            Err(_) if stopped => (TurnStatus::Interrupted, None, None),
            Err(error) if error.code == REQUEST_CANCELLED => (TurnStatus::Interrupted, None, None),
            Err(error) if error.code == AUTH_REQUIRED => {
                let hint = self
                    .agent
                    .as_ref()
                    .map(|agent| agent.sign_in_hint(&error.message));
                let hint =
                    hint.unwrap_or_else(|| cut(&plain(&error.message), MESSAGE_CHARS).to_owned());
                (
                    TurnStatus::Failed,
                    Some(Failure::new(FailureClass::Auth, hint)),
                    None,
                )
            }
            Err(error) => {
                let why = cut(&plain(&error.message), MESSAGE_CHARS).trim().to_owned();
                if self.is_copilot() && is_lost_session(&error) {
                    // It would fail every prompt from now on: the next one gets a new process.
                    self.fail(format!("{name} lost its session: {why}").into());
                }
                (
                    TurnStatus::Failed,
                    Some(format!("{name} stopped with an error: {why}").into()),
                    None,
                )
            }
        };
        self.finish_turn(status, error, usage);
    }

    fn stop_reason(
        &mut self,
        reply: &Value,
        name: &str,
    ) -> (TurnStatus, Option<Failure>, Option<TokenUsage>) {
        let usage = token_usage(&reply["usage"]);
        match reply["stopReason"].as_str().unwrap_or("end_turn") {
            "cancelled" => (TurnStatus::Interrupted, None, usage),
            "refusal" => {
                let error = format!("{name} refused to go on with this request.");
                (TurnStatus::Failed, Some(error.into()), usage)
            }
            "max_tokens" => {
                self.notice(
                    NoticeLevel::Warning,
                    format!("{name} stopped because it ran out of tokens for this answer."),
                );
                (TurnStatus::Completed, None, usage)
            }
            "max_turn_requests" => {
                self.notice(NoticeLevel::Warning, format!("{name} stopped because it reached its limit of model requests for one turn."));
                (TurnStatus::Completed, None, usage)
            }
            _ => (TurnStatus::Completed, None, usage),
        }
    }

    /// Closes everything the turn left open, then reports its end.
    pub(super) fn finish_turn(
        &mut self,
        status: TurnStatus,
        error: Option<Failure>,
        usage: Option<TokenUsage>,
    ) {
        self.close_text();
        self.stop_tools();
        self.settle_retry(status);
        self.cancel_asks();
        self.turn = None;
        // An agent may still finish a call of the turn before, never one of long ago.
        let oldest = self.turns.saturating_sub(2);
        self.tools.retain(|_, row| row.turn >= oldest);
        self.ended(status, error, usage);
        self.settle_settings();
    }

    /// Reports the end of a turn.
    pub(super) fn ended(
        &mut self,
        status: TurnStatus,
        error: Option<Failure>,
        usage: Option<TokenUsage>,
    ) {
        let model = self.current_model();
        self.emit(AgentEvent::TurnEnded {
            status,
            error,
            usage,
            model,
        });
    }
}

/// Errors after which Copilot keeps failing every prompt until its process is replaced.
fn is_lost_session(error: &RpcError) -> bool {
    const WORDS: [&str; 2] = [
        "session event delivery failed: session not found",
        "session lock unavailable during is_session_generation_current",
    ];
    let says = |text: &str| {
        let text = text.to_ascii_lowercase();
        WORDS.iter().any(|words| text.contains(words))
    };
    error.code == INTERNAL_ERROR && (says(&error.message) || details(error).is_some_and(says))
}

/// A call the agent asked about without ever announcing it.
fn unknown_call(call: &Value) -> ToolCall {
    let title = call["title"].as_str().map(tools::title).unwrap_or_default();
    let kind = call["kind"].as_str();
    ToolCall {
        input: call["rawInput"].clone(),
        ..ToolCall::new(
            kind.unwrap_or("tool"),
            tools::kind(kind.unwrap_or_default()),
            title,
        )
    }
}

/// The counters of a finished prompt, when the agent gives any.
///
/// Agents disagree on whether cached tokens are part of the input count. When the total
/// is given and adds them, they are separate; otherwise they are taken out of the input.
fn token_usage(usage: &Value) -> Option<TokenUsage> {
    let count = |name: &str| usage[name].as_u64();
    let (input, output) = (count("inputTokens")?, count("outputTokens")?);
    let (read, write) = (
        count("cachedReadTokens").unwrap_or(0),
        count("cachedWriteTokens").unwrap_or(0),
    );
    let separate = count("totalTokens").is_some_and(|total| total >= input + output + read + write);
    Some(TokenUsage {
        input: if separate {
            input
        } else {
            input.saturating_sub(read + write)
        },
        output,
        cache_read: read,
        cache_write: write,
        cost_usd: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_read_defensively() {
        let used = token_usage(&json!({ "inputTokens": 100, "outputTokens": 7, "totalTokens": 107, "cachedReadTokens": 40 })).unwrap();
        assert_eq!(
            (used.input, used.output, used.cache_read),
            (60, 7, 40),
            "cache is part of the input"
        );
        let used = token_usage(&json!({ "inputTokens": 100, "outputTokens": 7, "totalTokens": 147, "cachedReadTokens": 40 })).unwrap();
        assert_eq!(used.input, 100, "the total adds the cache: it is separate");
        let used =
            token_usage(&json!({ "inputTokens": 10, "outputTokens": 1, "cachedReadTokens": 40 }))
                .unwrap();
        assert_eq!(used.input, 0, "never below zero");
        assert!(token_usage(&json!({ "inputTokens": 1 })).is_none());
        assert!(token_usage(&Value::Null).is_none());
        assert!(token_usage(&json!({ "inputTokens": "1", "outputTokens": 2 })).is_none());
    }
}

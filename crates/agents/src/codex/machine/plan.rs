//! Plans. Codex writes one and ends its turn: it has no way to wait for a decision. The turn is
//! kept open here until the user decided, and what follows is a new turn for Codex only.

use super::*;

const APPROVED: &str = "The user approved your plan. Carry it out now.";

#[derive(Debug)]
pub(super) struct Proposal {
    key: String,
    markdown: String,
}

impl Machine {
    /// Nothing may be written without a question, whatever the permission mode says.
    pub(super) fn is_planning(&self) -> bool {
        self.config.plan || self.turn.as_ref().is_some_and(|turn| turn.planning)
    }

    /// Whether the item is a plan, which has a card of its own.
    pub(super) fn note_plan(&mut self, key: &str, item: &Value, done: bool) -> bool {
        let Some(turn) = self.turn.as_mut().filter(|turn| turn.planning) else {
            return false;
        };
        if item["type"] != "plan" {
            return false;
        }
        let markdown = item["text"].as_str().unwrap_or_default().trim();
        if done && !markdown.is_empty() {
            turn.proposal = Some(Proposal {
                key: key.to_owned(),
                markdown: markdown.to_owned(),
            });
            let markdown = markdown.to_owned();
            self.item(key, ItemBody::Plan { markdown });
        }
        true
    }

    /// Codex finished. Returns whether the user is asked about a plan now.
    pub(super) fn ask_about_plan(&mut self) -> bool {
        // Who wrote something meanwhile, or left plan mode, is not asked any more.
        let asks = self.config.plan && self.held.is_empty();
        let Some(turn) = self.turn.as_mut().filter(|turn| asks && !turn.interrupting) else {
            return false;
        };
        let Some(Proposal { key, markdown }) = turn.proposal.take() else {
            return false;
        };
        self.plans += 1;
        let id = format!("plan:{}", self.plans);
        turn.waits = Some(id.clone());
        self.cancel_asks();
        self.close_rows();
        self.emit(AgentEvent::Request {
            id,
            item_key: Some(key),
            body: RequestBody::Plan { markdown },
        });
        true
    }

    /// Nobody decides on the plan any more.
    pub(super) fn withdraw_plan(&mut self) {
        if let Some(id) = self.turn.as_mut().and_then(|turn| turn.waits.take()) {
            self.emit(AgentEvent::RequestCancelled { id });
        }
    }

    /// Returns whether the answer was about the plan.
    pub(super) fn decide_plan(&mut self, request: &str, answer: &RequestAnswer) -> bool {
        let Some(turn) = &mut self.turn else {
            return false;
        };
        if turn.waits.as_deref() != Some(request) {
            return false;
        }
        turn.waits = None;
        let text = match answer {
            RequestAnswer::ApprovePlan { mode } => {
                self.config.mode = *mode;
                self.config.plan = false;
                APPROVED
            }
            RequestAnswer::RejectPlan { feedback }
            | RequestAnswer::Deny {
                feedback: Some(feedback),
            } if !feedback.trim().is_empty() => feedback,
            _ => {
                self.finish_turn(TurnStatus::Completed, None);
                return true;
            }
        };
        self.go_on(&[Prompt {
            text: text.to_owned(),
            images: Vec::new(),
        }]);
        true
    }

    /// Codex works again, which is still the same turn for everybody else.
    pub(super) fn go_on(&mut self, prompts: &[Prompt]) {
        let (Some(turn), Some(thread)) = (&mut self.turn, self.thread.clone()) else {
            return;
        };
        turn.id = None;
        turn.error = None;
        self.begin(&thread, prompts);
    }
}

//! The scripts of Code Mode. The stream has the calls that a script makes and never the
//! script itself, which only the hooks around it tell.

use super::Machine;
use crate::claude::tools::{self, SCRIPT};
use serde_json::{Value, json};

impl Machine {
    pub(super) fn hooks() -> Value {
        json!({
            "PreToolUse": [
                { "matcher": super::SHELLS, "hookCallbackIds": ["folder"] },
                { "matcher": SCRIPT, "hookCallbackIds": ["script"] },
            ],
            "PostToolUse": [{ "matcher": SCRIPT, "hookCallbackIds": ["script"] }],
        })
    }

    pub(super) fn hook(&mut self, call: &Value) {
        let Some(id) = call["tool_use_id"].as_str() else {
            return;
        };
        if call["tool_name"] != SCRIPT {
            return self.note_folder(id, call);
        }
        let parent = match call["agent_id"].as_str() {
            None => None,
            // The scripts of an agent without a row have no place to be shown.
            Some(agent) => match self.row_of_agent(agent) {
                Some(row) => Some(row),
                None => return,
            },
        };
        match call["hook_event_name"].as_str() {
            Some("PreToolUse") => {
                self.note_activity(parent.as_deref());
                self.open_row(id, SCRIPT, call["tool_input"].clone(), parent.as_deref());
            }
            Some("PostToolUse") => {
                // One in the background may outlive the turn, which closed its row.
                if !self.rows.contains_key(id) {
                    self.open_row(id, SCRIPT, call["tool_input"].clone(), parent.as_deref());
                }
                let stopped = self.turn.as_ref().is_some_and(|turn| turn.interrupting);
                if let Some(row) = self.rows.get_mut(id) {
                    tools::settle_script(&mut row.call, &call["tool_response"], stopped);
                }
                self.settle_row(id);
            }
            _ => {}
        }
    }

    fn row_of_agent(&self, agent: &str) -> Option<String> {
        let mut rows = self.task_ids.iter();
        rows.find(|(_, task)| *task == agent)
            .map(|(row, _)| row.clone())
    }
}

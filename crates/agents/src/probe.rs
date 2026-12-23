//! Finds out whether an agent is installed, signed in, and which models it has,
//! without starting a conversation.

use crate::Launch;
use rustycrew_proto::*;

#[derive(Clone, Debug)]
pub struct Probe {
    pub status: AgentStatus,
    pub version: Option<String>,
    pub models: Vec<ModelInfo>,
    pub default_model: Option<String>,
    pub commands: Vec<SlashCommand>,
}

/// Gives up after 20 seconds. Never fails: problems become the status.
#[allow(unused_variables, clippy::todo)]
pub async fn probe(launch: &Launch) -> Probe {
    todo!()
}

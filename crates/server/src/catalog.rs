//! The agents this server can run: built-in ones merged with the user's settings.

use crate::Shared;
use rustycrew_agents::Launch;
use rustycrew_proto::*;

pub struct Catalog {}

#[allow(unused_variables, clippy::todo)]
impl Catalog {
    pub fn new() -> Self {
        todo!()
    }
    /// Last known state. Never waits for a probe.
    pub fn list(&self) -> Vec<AgentInfo> {
        todo!()
    }
    pub fn get(&self, id: &AgentId) -> Option<AgentInfo> {
        todo!()
    }
    /// How to start this agent with the current settings.
    pub fn launch(&self, id: &AgentId, settings: &Settings) -> Option<Launch> {
        todo!()
    }
    /// Probes every enabled agent concurrently and publishes changes as they arrive.
    pub async fn refresh(&self, app: &Shared) -> Vec<AgentInfo> {
        todo!()
    }
    /// Models and commands seen by a live session, richer than the probe.
    pub fn learn(
        &self,
        app: &Shared,
        id: &AgentId,
        models: Option<Vec<ModelInfo>>,
        commands: Option<Vec<SlashCommand>>,
    ) {
        todo!()
    }
}

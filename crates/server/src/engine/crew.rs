//! Subagents and workflows: their work, and stopping them.

use super::*;

impl Engine {
    pub async fn crew_work(&self, app: &Shared, call: CrewWorkGet) -> Reply<CrewWork> {
        let _ = (app, call);
        conflict("The work of this agent cannot be shown yet.")
    }

    pub async fn crew_stop(&self, app: &Shared, id: &ThreadId, who: CrewId) -> Reply<()> {
        let _ = (app, id, who);
        conflict("This agent cannot be stopped yet.")
    }
}

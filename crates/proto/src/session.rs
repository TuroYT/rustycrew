//! Conversations that agents keep on the machine, started outside RustyCrew.

use crate::*;
use serde::{Deserialize, Serialize};

/// Where a session is open at this moment, so that two agents do not write to it at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionHolder {
    Terminal,
    /// Another program that drives the agent.
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Program,
}

/// A conversation that an agent keeps on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PastSession {
    pub agent: AgentId,
    /// The agent's own name for it. Unique for one agent.
    pub id: String,
    pub title: String,
    pub started_at: Millis,
    pub last_active: Millis,
    /// Messages of the user and of the agent. `None` until they are counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Where it ran, when that is not the folder it is listed under: a worktree, a subfolder or
    /// the place the project was at before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_in: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_in: Option<SessionHolder>,
    /// The thread it was imported into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    /// It went on elsewhere since it was imported.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub behind: bool,
}

/// The sessions of one project, or of a folder that is not a project yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFolder {
    pub path: String,
    pub name: String,
    pub project_id: Option<ProjectId>,
    /// The folders of these sessions are gone, and nothing tells which project they were of:
    /// importing one needs a project to put it in. All of them are listed together, last, and
    /// `path` is empty.
    pub missing: bool,
    /// Newest first, never empty.
    pub sessions: Vec<PastSession>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionList {
    /// The one used last comes first.
    pub folders: Vec<SessionFolder>,
    /// Messages are still being counted: ask again for the rest.
    pub counting: bool,
    /// Older sessions were left out.
    pub truncated: bool,
}

//! What a client asks about the files of a workspace and the machine around it: text search,
//! editors, skills and repositories worth adding.

use crate::{AgentId, Millis, ProjectId, ThreadId};
use serde::{Deserialize, Serialize};

/// One line of a file that matches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrepMatch {
    /// Relative to the workspace.
    pub path: String,
    /// Starting at 1.
    pub line: u32,
    /// The line without its break, cut after [`MAX_GREP_LINE_CHARS`] characters.
    pub text: String,
    /// Matches inside `text` as character offsets `[start, end)`.
    pub ranges: Vec<(u32, u32)>,
}

/// Longest line a match carries, in characters.
pub const MAX_GREP_LINE_CHARS: usize = 300;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrepResult {
    pub matches: Vec<GrepMatch>,
    /// More matches exist, or the search ran out of time or files to read.
    pub truncated: bool,
    /// Files that were read.
    pub files: u32,
}

/// A folder work happens in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum FolderRef {
    /// The workspace of a thread.
    Thread(ThreadId),
    /// The folder of a project, for a thread that does not exist yet.
    Project(ProjectId),
}

/// A program the server can open files with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Editor {
    /// Stable name for `EditorOpen`, e.g. `vscode`.
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillSource {
    /// Shipped with RustyCrew.
    App,
    /// In the project folder.
    Project,
    /// In the user's own folder.
    Personal,
    /// Installed with the agent program.
    System,
    /// Offered by the agent or one of its plugins.
    Provider,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub source: SkillSource,
    /// The skill's file, when it is one.
    pub path: Option<String>,
    pub agent: AgentId,
}

/// A repository found on the machine that is not a project yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoCandidate {
    pub path: String,
    pub name: String,
    /// Address of `origin`, with any password removed.
    pub git_remote: Option<String>,
    /// Latest session of an agent in it, or its latest commit.
    pub last_active: Option<Millis>,
    /// Agent sessions found for it.
    pub sessions: u32,
}

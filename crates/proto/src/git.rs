use crate::{Millis, ThreadId, TurnId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Deleted,
    Renamed,
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Modified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStatus {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub untracked: bool,
    pub conflicted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    /// `None` when HEAD is detached.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<FileStatus>,
    pub has_remote: bool,
    /// Hosted on GitHub and `gh` is usable.
    pub can_open_pr: bool,
    /// The branch new work is compared with: the remote's default, else `main` or `master`.
    #[serde(default)]
    pub default_branch: Option<String>,
    /// Commits of HEAD that the default branch lacks. 0 on the default branch itself.
    #[serde(default)]
    pub ahead_of_default: u32,
    #[serde(default)]
    pub host: GitHost,
    /// The pull request of the branch, as last seen. `PrRefresh` asks `gh` again.
    #[serde(default)]
    pub pr: Option<PullRequest>,
}

/// Where the repository lives, which decides whether the change request is a pull request
/// or a merge request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHost {
    GitHub,
    GitLab,
    #[default]
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub name: String,
    pub remote: bool,
    pub current: bool,
    /// Path of the worktree that has it checked out.
    pub checked_out_at: Option<String>,
    pub committed_at: Millis,
    /// The branch of the remote that new work starts from.
    #[serde(default)]
    pub default: bool,
    /// The open pull request of this branch, when `gh` knows one.
    #[serde(default)]
    pub pr: Option<BranchPr>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchPr {
    pub number: u64,
    pub state: PrState,
}

/// One page of branches, the current one first, then the default one, then local ones and
/// remote ones without a local twin, newest commit first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchPage {
    pub branches: Vec<Branch>,
    /// Send it back as `cursor` for the next page. `None` on the last one.
    pub next_cursor: Option<String>,
    /// Branches matching the query, all pages together.
    pub total: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
    pub author: String,
    pub committed_at: Millis,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DiffScope {
    /// Only what one turn changed.
    Turn {
        turn_id: TurnId,
    },
    /// Working tree against HEAD, untracked files included.
    Uncommitted,
    /// Working tree against the point where the branch left its base.
    Branch,
    Commit {
        sha: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineKind {
    Added,
    Removed,
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Context,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    /// Without the leading marker or the newline.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    /// The text after the second `@@`.
    pub header: String,
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub binary: bool,
    pub additions: u32,
    pub deletions: u32,
    pub hunks: Vec<Hunk>,
    /// Too large to show; `hunks` is empty or partial.
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    pub files: Vec<FileDiff>,
}

impl Diff {
    /// Files, added lines, removed lines.
    pub fn totals(&self) -> (u32, u32, u32) {
        self.files.iter().fold((0, 0, 0), |(f, a, d), file| {
            (f + 1, a + file.additions, d + file.deletions)
        })
    }
}

/// What a diff scope adds up to, without the text of the changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffTotals {
    /// The branch or commit the changes are measured from, when the scope has one.
    pub base: Option<String>,
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
}

/// Lines of a file's newer side, to show what lies between two hunks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLines {
    /// Number of the first line in `lines`, starting at 1.
    pub from: u32,
    /// Fewer than asked when the file ends first. Without line breaks.
    pub lines: Vec<String>,
    /// Lines in the whole file.
    pub total: u32,
}

/// The programs found on the server's machine to work with repositories.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceTools {
    /// The version of git. `None` when it is not installed.
    pub git: Option<String>,
    /// The GitHub CLI, which pull requests need.
    pub gh: Option<GhTool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhTool {
    pub version: String,
    /// `None` when it did not say.
    pub signed_in: Option<bool>,
}

/// What a long git or `gh` operation works on, to follow it and to stop it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GitTarget {
    Thread {
        thread_id: ThreadId,
    },
    /// The address given to `ProjectClone`. Any user name or password in it is removed, in
    /// the progress frames and for `GitCancel` alike.
    Clone {
        url: String,
    },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitOperation {
    Push,
    Pull,
    PullRequest,
    Clone,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressPhase {
    Running,
    Done,
    Failed,
    Cancelled,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// Sent while an operation runs, then once more with its end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitProgress {
    pub target: GitTarget,
    pub operation: GitOperation,
    pub phase: ProgressPhase,
    /// What is happening, e.g. `Pushing`.
    pub label: String,
    /// The last line git printed, e.g. `Writing objects: 40% (12/30)`.
    pub detail: Option<String>,
    pub started_at: Millis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrState {
    Draft,
    Open,
    Merged,
    Closed,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Pending,
    Passing,
    Failing,
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    None,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub url: String,
    pub title: String,
    pub state: PrState,
    pub checks: CheckState,
    pub base: String,
    pub head: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    /// Relative to the workspace for file listings, absolute when browsing for a project.
    pub path: String,
    pub is_dir: bool,
    pub is_git: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileContent {
    Text {
        text: String,
        /// Send it back when saving to detect a concurrent change.
        version: String,
        truncated: bool,
    },
    /// Base64, only for images small enough to show.
    Image {
        mime: String,
        data: String,
    },
    Binary {
        size: u64,
    },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

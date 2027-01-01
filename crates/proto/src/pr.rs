//! Pull requests in detail, for the summary tab and the `#` menu.

use crate::{Millis, PrState, PullRequest};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mergeable {
    Mergeable,
    Conflicting,
    #[default]
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
    /// The repository does not require reviews, or nobody reviewed yet.
    #[default]
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Queued,
    Running,
    Passed,
    Failed,
    Skipped,
    Cancelled,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// How the commits of a pull request get into its base branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// What a review says. One that only comments is a [`crate::rpc::PrCommentAdd`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrVerdict {
    Approve,
    RequestChanges,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// Most characters of a comment or a review: what GitHub takes.
pub const MAX_PR_TEXT: usize = 65_536;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrCheck {
    pub name: String,
    pub status: CheckStatus,
    pub started_at: Option<Millis>,
    pub completed_at: Option<Millis>,
    /// Page of the run, when the check has one.
    pub url: Option<String>,
}

impl PrCheck {
    /// How long it ran, `None` while it has not finished or when a time is missing.
    pub fn duration_ms(&self) -> Option<u64> {
        let (start, end) = (self.started_at?, self.completed_at?);
        u64::try_from(end - start).ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrPlace {
    pub path: String,
    /// `None` when the line is not in the newest version of the file.
    pub line: Option<u32>,
}

/// A comment, a review, or the first message of a review thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrComment {
    pub author: String,
    pub bot: bool,
    pub body: String,
    pub created_at: Millis,
    pub url: Option<String>,
    /// The thread is resolved, or the review was dismissed.
    pub settled: bool,
    /// What a review decided.
    pub verdict: ReviewDecision,
    /// The line a review thread is about.
    pub place: Option<PrPlace>,
    pub replies: Vec<PrComment>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrDetail {
    /// A draft has `pr.state == Draft`.
    pub pr: PullRequest,
    pub author: String,
    pub body: String,
    pub mergeable: Mergeable,
    pub review: ReviewDecision,
    pub reviewers: Vec<String>,
    pub labels: Vec<String>,
    pub checks: Vec<PrCheck>,
    pub comments: Vec<PrComment>,
    /// Why the reviews and their threads are missing from `comments`.
    #[serde(default)]
    pub reviews_error: Option<String>,
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
    /// The body or a comment was cut to a size a screen can show, or older comments left out.
    pub truncated: bool,
    /// The newest commit, which a merge or a review is about. Empty when unknown.
    #[serde(default)]
    pub head_sha: String,
    /// The ways the account of `gh` may merge it, the usual one first. Empty when it may not,
    /// or when that is unknown.
    #[serde(default)]
    pub merge_methods: Vec<MergeMethod>,
    /// Opened by the account of `gh`: GitHub does not let it approve its own work.
    #[serde(default)]
    pub own: bool,
    /// Opened by somebody who is neither owner, member nor collaborator of the repository, nor
    /// the account of `gh`. Its checks and bots wake no agent.
    #[serde(default)]
    pub outside: bool,
    /// Its branch is in the copy of somebody else.
    #[serde(default)]
    pub from_fork: bool,
}

/// A line of the pull request list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrSummary {
    pub number: u64,
    pub title: String,
    pub state: PrState,
    pub url: String,
    pub head: String,
    pub author: String,
    pub updated_at: Option<Millis>,
    /// Its branch is in the copy of somebody else.
    #[serde(default)]
    pub from_fork: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(started: Option<Millis>, completed: Option<Millis>) -> PrCheck {
        PrCheck {
            name: "build".into(),
            status: CheckStatus::Passed,
            started_at: started,
            completed_at: completed,
            url: None,
        }
    }

    #[test]
    fn a_check_lasts_from_its_start_to_its_end() {
        assert_eq!(check(Some(1_000), Some(61_000)).duration_ms(), Some(60_000));
        assert_eq!(check(Some(1_000), Some(1_000)).duration_ms(), Some(0));
        assert_eq!(check(Some(1_000), None).duration_ms(), None);
        assert_eq!(check(None, Some(1_000)).duration_ms(), None);
        // A clock that went back is not a negative duration.
        assert_eq!(check(Some(2_000), Some(1_000)).duration_ms(), None);
    }
}

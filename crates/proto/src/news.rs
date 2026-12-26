//! What is worth telling the user about a thread, for every notification: the page's, and those
//! of the app, which gets them on the `watch` stream of `docs/CONNECT.md`.

use crate::{Millis, Thread, ThreadId, ThreadStatus, TurnOutcome};
use serde::{Deserialize, Serialize};

/// What an approved device says of itself in the handshake to be told what needs the user, and
/// nothing else.
pub const WATCH: &str = "watch";

/// What a status means for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum News {
    Approval,
    Question,
    Failed,
    Finished,
    /// Before its end, by the user or by a restart of the machine.
    Stopped,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

impl News {
    fn meant_by(thread: &Thread) -> Option<Self> {
        match thread.status {
            ThreadStatus::NeedsApproval => Some(Self::Approval),
            ThreadStatus::NeedsAnswer => Some(Self::Question),
            ThreadStatus::Failed => Some(Self::Failed),
            ThreadStatus::Idle => match thread.last_turn_outcome {
                Some(TurnOutcome::Interrupted) => Some(Self::Stopped),
                _ => Some(Self::Finished),
            },
            ThreadStatus::Starting | ThreadStatus::Running | ThreadStatus::Unknown => None,
        }
    }

    /// What to say about a thread whose status changed, if anything.
    pub fn of(before: Option<ThreadStatus>, thread: &Thread) -> Option<Self> {
        let now = thread.status;
        if before? == now || thread.archived_at.is_some() {
            return None;
        }
        // Stopping before it began is not worth an interruption.
        if now == ThreadStatus::Idle && before == Some(ThreadStatus::Starting) {
            return None;
        }
        Self::meant_by(thread)
    }

    /// What the user has not seen yet of a thread, and since when: for someone who was away.
    pub fn unseen(thread: &Thread) -> Option<(Self, Millis)> {
        if thread.archived_at.is_some() {
            return None;
        }
        let news = Self::meant_by(thread)?;
        let at = if news.waits() {
            thread.waiting_since
        } else {
            thread.last_turn_ended_at
        };
        at.filter(|at| thread.last_visited_at.is_none_or(|visited| *at > visited))
            .map(|at| (news, at))
    }

    /// The agent goes on only once the user has answered.
    pub fn waits(self) -> bool {
        matches!(self, Self::Approval | Self::Question)
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Approval => "Wants your approval",
            Self::Question => "Asks you a question",
            Self::Failed => "Failed",
            Self::Finished => "Finished",
            Self::Stopped => "Stopped",
            Self::Unknown => "Has news",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub thread_id: ThreadId,
    pub title: String,
    pub news: News,
    /// When it began to wait or ended, by the clock of the machine.
    pub at: Millis,
}

/// Sent by the machine as JSON on the `watch` stream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WatchFrame {
    /// Always the first, and again when the machine lost count: everything that nobody has seen
    /// yet, what waits first. Whatever is not in it was seen.
    Now { at: Millis, notices: Vec<Notice> },
    /// Something new. It replaces what was said of the thread before.
    Told { notice: Notice },
    /// Somebody opened the thread or answered, or it is gone.
    Seen { thread_id: ThreadId },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, Workspace, WorkspaceKind};

    fn thread(status: ThreadStatus) -> Thread {
        let workspace = Workspace {
            kind: WorkspaceKind::Local,
            path: "/srv".into(),
            branch: None,
            base_branch: None,
            borrowed: false,
        };
        let config = Settings::default().default_config;
        let mut thread = Thread::new("t".into(), "p".into(), "é", config, workspace, 0);
        thread.status = status;
        thread
    }

    #[test]
    fn only_changes_that_matter_are_news() {
        use ThreadStatus::*;
        for (before, now, expected) in [
            (None, NeedsApproval, None),
            (Some(Running), Running, None),
            (Some(Running), NeedsApproval, Some(News::Approval)),
            (Some(Running), NeedsAnswer, Some(News::Question)),
            (Some(NeedsAnswer), Running, None),
            (Some(Running), Idle, Some(News::Finished)),
            (Some(Starting), Idle, None),
            (Some(Running), Failed, Some(News::Failed)),
        ] {
            assert_eq!(
                News::of(before, &thread(now)),
                expected,
                "{before:?} to {now:?}"
            );
        }
        let mut archived = thread(Idle);
        archived.archived_at = Some(1);
        assert_eq!(News::of(Some(Running), &archived), None);
    }

    #[test]
    fn what_was_visited_since_is_seen() {
        let mut waits = thread(ThreadStatus::NeedsAnswer);
        assert_eq!(News::unseen(&waits), None, "nobody knows since when");
        waits.waiting_since = Some(10);
        // Of an earlier turn.
        waits.last_turn_ended_at = Some(5);
        assert_eq!(News::unseen(&waits), Some((News::Question, 10)));
        for (visited, seen) in [(9, false), (10, true), (11, true)] {
            waits.last_visited_at = Some(visited);
            assert_eq!(News::unseen(&waits).is_none(), seen, "{visited}");
        }
        let mut ended = thread(ThreadStatus::Idle);
        assert_eq!(News::unseen(&ended), None, "it never ran");
        ended.last_turn_ended_at = Some(5);
        assert_eq!(News::unseen(&ended), Some((News::Finished, 5)));
        ended.last_turn_outcome = Some(TurnOutcome::Interrupted);
        assert_eq!(News::unseen(&ended), Some((News::Stopped, 5)));
        assert_eq!(
            News::of(Some(ThreadStatus::Running), &ended),
            Some(News::Stopped)
        );
        ended.status = ThreadStatus::Running;
        assert_eq!(News::unseen(&ended), None);
        ended.status = ThreadStatus::Failed;
        assert_eq!(News::unseen(&ended), Some((News::Failed, 5)));
        ended.archived_at = Some(6);
        assert_eq!(News::unseen(&ended), None);
    }

    #[test]
    fn an_older_app_reads_what_a_newer_machine_says() {
        let told = r#"{"type":"told","notice":{"thread_id":"t","title":"é","news":"sings","at":1,"more":2}}"#;
        let WatchFrame::Told { notice } = serde_json::from_str(told).unwrap() else {
            panic!("another frame");
        };
        assert_eq!(notice.news, News::Unknown);
        let unknown = serde_json::from_str::<WatchFrame>(r#"{"type":"dance","x":1}"#);
        assert_eq!(unknown.unwrap(), WatchFrame::Unknown);
    }
}

//! What is worth telling the user about a thread, for every notification: the page's, and those
//! of the app, which gets them on the `watch` stream of `docs/CONNECT.md`.

use crate::{Millis, Request, RequestBody, RequestId, Thread, ThreadId, ThreadStatus, TurnOutcome};
use rustycrew_i18n::{common, t};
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
        match thread.shown_status() {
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

    /// What to say about a thread whose [`Thread::shown_status`] changed, if anything.
    pub fn of(before: Option<ThreadStatus>, thread: &Thread) -> Option<Self> {
        let now = thread.shown_status();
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
            Self::Approval => t!("Wants your approval", "Attend votre autorisation"),
            Self::Question => t!("Asks you a question", "Vous pose une question"),
            Self::Failed => common::FAILED.get(),
            Self::Finished => common::FINISHED.get(),
            Self::Stopped => common::STOPPED.get(),
            Self::Unknown => t!("Has news", "Il y a du nouveau"),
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
    /// What the agent waits for. Nothing for a turn that ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestId>,
    /// Only for a device that may answer, and only when this is all that it has to know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<AskedCommand>,
}

/// A command that is short enough to be approved without opening the thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedCommand {
    /// Whole, as it will run.
    pub text: String,
    pub folder: String,
    /// Why the agent asks, when it says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Notice {
    /// What the user has not seen yet of a thread: each of its open requests, or how it ended.
    pub fn of(thread: &Thread, requests: &[Request]) -> Vec<Self> {
        let notice = |news, at, request| Self {
            thread_id: thread.id.clone(),
            title: thread.title.clone(),
            news,
            at,
            request,
            command: None,
        };
        if !thread.status.needs_user() {
            let ended = News::unseen(thread).map(|(news, at)| notice(news, at, None));
            return ended.into_iter().collect();
        }
        if thread.archived_at.is_some() {
            return Vec::new();
        }
        let visited = thread.last_visited_at;
        requests
            .iter()
            .filter(|request| visited.is_none_or(|visited| request.created_at > visited))
            .map(|request| {
                let news = match request.body {
                    RequestBody::Questions { .. } | RequestBody::Secret { .. } => News::Question,
                    _ => News::Approval,
                };
                notice(news, request.created_at, Some(request.id.clone()))
            })
            .collect()
    }
}

/// Sent by the machine as JSON on the `watch` stream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WatchFrame {
    /// Always the first, and again when the machine lost count: everything that nobody has seen
    /// yet, what waits first. Whatever is not in it was seen.
    Now { at: Millis, notices: Vec<Notice> },
    /// Something new. It replaces what was said of the same request, or of the end of the thread.
    Told { notice: Notice },
    /// Somebody opened the thread or answered, or it is gone. For one notice, named as it was told.
    Seen {
        thread_id: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<RequestId>,
    },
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
    fn a_thread_at_work_is_not_finished() {
        use ThreadStatus::*;
        let mut thread = thread(Idle);
        thread.last_turn_ended_at = Some(5);
        thread.last_turn_outcome = Some(TurnOutcome::Completed);
        for (quiet, count) in [(false, 1), (false, 0)] {
            thread.reason = Some(crate::StatusReason::Background { count, quiet });
            assert_eq!(News::of(Some(Running), &thread), None);
            assert_eq!(News::unseen(&thread), None);
            assert!(thread.is_working() && !thread.is_done() && !thread.is_unread());
            assert_eq!(thread.shown_status(), Running);
        }
        // A server left running: the work is done.
        thread.reason = Some(crate::StatusReason::Background {
            count: 1,
            quiet: true,
        });
        assert_eq!(News::of(Some(Running), &thread), Some(News::Finished));
        assert_eq!(News::unseen(&thread), Some((News::Finished, 5)));
        assert!(!thread.is_working() && thread.is_done() && thread.is_unread());
        // What 0.2.0 sends has no `quiet`.
        let old = r#"{"type":"background","count":2}"#;
        let old: crate::StatusReason = serde_json::from_str(old).unwrap();
        assert_eq!(
            old,
            crate::StatusReason::Background {
                count: 2,
                quiet: false
            }
        );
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
    fn each_request_that_nobody_has_seen_is_told() {
        let request = |id: &str, created_at, body| Request {
            id: id.into(),
            thread_id: "t".into(),
            turn_id: "u".into(),
            item_id: None,
            created_at,
            body,
        };
        let plan = RequestBody::Plan {
            markdown: String::new(),
        };
        let asked = RequestBody::Questions {
            questions: Vec::new(),
        };
        let requests = [request("a", 5, plan), request("b", 7, asked)];
        let mut waits = thread(ThreadStatus::NeedsApproval);
        let told = |thread: &Thread| -> Vec<_> {
            let notices = Notice::of(thread, &requests).into_iter();
            notices
                .map(|notice| (notice.news, notice.at, notice.request))
                .collect()
        };
        let second = (News::Question, 7, Some("b".into()));
        assert_eq!(
            told(&waits),
            [(News::Approval, 5, Some("a".into())), second.clone()]
        );
        waits.last_visited_at = Some(5);
        assert_eq!(told(&waits), [second]);
        waits.archived_at = Some(6);
        assert_eq!(told(&waits), []);
        let mut ended = thread(ThreadStatus::Failed);
        ended.last_turn_ended_at = Some(9);
        assert_eq!(told(&ended), [(News::Failed, 9, None)]);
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

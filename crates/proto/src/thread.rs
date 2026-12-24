use crate::*;
use serde::{Deserialize, Serialize};
use std::cmp::{Ordering, Reverse};

/// Snoozed until this date (the end of the year 9999) means until the user wakes it.
pub const SNOOZE_FOREVER: Millis = 253_402_300_799_999;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    #[default]
    Idle,
    /// Creating the worktree or launching the agent.
    Starting,
    Running,
    NeedsApproval,
    NeedsAnswer,
    /// The last turn failed.
    Failed,
}

impl ThreadStatus {
    pub fn is_busy(self) -> bool {
        !matches!(self, Self::Idle | Self::Failed)
    }
    pub fn needs_user(self) -> bool {
        matches!(self, Self::NeedsApproval | Self::NeedsAnswer)
    }
}

/// What a [`ThreadStatus`] alone does not tell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StatusReason {
    /// Starting: the worktree is being created and prepared.
    SettingUp,
    /// Idle, but commands or agents the turn left behind still run.
    Background { count: u32 },
    /// Failed: the agent's usage limit is reached.
    UsageLimited { resets_at: Option<Millis> },
}

/// How the latest finished turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnOutcome {
    Completed,
    /// Stopped by the user or by a restart.
    Interrupted,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    Fork,
    /// Started by another thread's agent through the MCP server.
    Delegate,
    Schedule,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadOrigin {
    pub kind: OriginKind,
    pub thread_id: Option<ThreadId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUsage {
    pub used: u64,
    pub window: Option<u64>,
    /// The agent summarises the conversation by itself from this many tokens on.
    #[serde(default)]
    pub auto_compact_at: Option<u64>,
}

/// A conversation, as listed in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    pub id: ThreadId,
    pub project_id: ProjectId,
    pub title: String,
    pub config: RunConfig,
    pub workspace: Workspace,
    pub status: ThreadStatus,
    pub reason: Option<StatusReason>,
    pub origin: Option<ThreadOrigin>,

    pub pinned: bool,
    /// Place among the pinned threads, see [`crate::order`]. `None` until the user moves it.
    pub pin_order_key: Option<String>,
    /// Place among the active threads, valid until the thread returns after `active_order_at`.
    pub active_order_key: Option<String>,
    pub active_order_at: Option<Millis>,
    /// Done for now. Any new message clears it.
    pub settled_at: Option<Millis>,
    /// When it last came back to the active threads, from settled or snoozed.
    pub unsettled_at: Option<Millis>,
    /// Follows the settings that settle threads by themselves.
    pub auto_settle: bool,
    /// Out of the way until then. Always in the future: the server clears it when it wakes the
    /// thread. [`SNOOZE_FOREVER`] waits for the user.
    pub snoozed_until: Option<Millis>,
    pub snoozed_at: Option<Millis>,
    /// When the clock or an event last ended a snooze. Waking it by hand does not count.
    pub woke_at: Option<Millis>,
    /// Hidden, and refuses messages until restored.
    pub archived_at: Option<Millis>,

    pub created_at: Millis,
    pub last_activity_at: Millis,
    /// When the user last had this thread open. See [`Thread::is_unread`].
    pub last_visited_at: Option<Millis>,
    pub last_user_message_at: Option<Millis>,
    /// Start of the latest turn, running or not.
    pub turn_started_at: Option<Millis>,
    pub last_turn_ended_at: Option<Millis>,
    pub last_turn_outcome: Option<TurnOutcome>,

    /// Subagents at work right now.
    pub subagent_count: u32,
    /// Queued messages wait for the user, e.g. after Stop or a restart.
    pub queue_paused: bool,
    pub pull_request: Option<PullRequest>,
    pub context: Option<ContextUsage>,
}

impl Thread {
    /// A thread without any history.
    pub fn new(
        id: ThreadId,
        project_id: ProjectId,
        title: impl Into<String>,
        config: RunConfig,
        workspace: Workspace,
        now: Millis,
    ) -> Self {
        Self {
            id,
            project_id,
            title: title.into(),
            config,
            workspace,
            status: ThreadStatus::Idle,
            reason: None,
            origin: None,
            pinned: false,
            pin_order_key: None,
            active_order_key: None,
            active_order_at: None,
            settled_at: None,
            unsettled_at: None,
            auto_settle: true,
            snoozed_until: None,
            snoozed_at: None,
            woke_at: None,
            archived_at: None,
            created_at: now,
            last_activity_at: now,
            last_visited_at: None,
            last_user_message_at: None,
            turn_started_at: None,
            last_turn_ended_at: None,
            last_turn_outcome: None,
            subagent_count: 0,
            queue_paused: false,
            pull_request: None,
            context: None,
        }
    }

    /// The thread whose agent started this one. Such threads are not listed by themselves.
    pub fn parent(&self) -> Option<&ThreadId> {
        let origin = self.origin.as_ref()?;
        origin
            .thread_id
            .as_ref()
            .filter(|_| origin.kind == OriginKind::Delegate)
    }

    pub fn is_snoozed(&self) -> bool {
        self.snoozed_until.is_some()
    }

    fn unseen(&self, at: Option<Millis>) -> bool {
        at.is_some_and(|at| self.last_visited_at.is_none_or(|visited| at > visited))
    }

    /// A turn ended or a snooze was over since the last visit.
    pub fn is_unread(&self) -> bool {
        self.unseen(self.last_turn_ended_at) || self.has_woken()
    }

    /// Finished, and the user has not looked yet.
    pub fn is_done(&self) -> bool {
        self.status == ThreadStatus::Idle
            && self.last_turn_outcome == Some(TurnOutcome::Completed)
            && self.unseen(self.last_turn_ended_at)
    }

    /// Failed, and the user has not looked yet.
    pub fn has_failed(&self) -> bool {
        self.status == ThreadStatus::Failed && self.unseen(self.last_turn_ended_at)
    }

    /// Back from a snooze, and the user has not looked yet.
    pub fn has_woken(&self) -> bool {
        !self.is_snoozed() && self.unseen(self.woke_at)
    }

    /// The agent works, or something it started still does.
    pub fn is_working(&self) -> bool {
        match self.status {
            ThreadStatus::Starting | ThreadStatus::Running => true,
            ThreadStatus::Idle => matches!(self.reason, Some(StatusReason::Background { .. })),
            _ => false,
        }
    }

    /// When it last came back to the top of the active threads.
    pub fn returned_at(&self) -> Millis {
        let returns = [
            self.unsettled_at,
            self.turn_started_at,
            self.last_turn_ended_at,
        ];
        returns
            .into_iter()
            .flatten()
            .fold(self.created_at, Millis::max)
    }

    /// Active threads sort by this key, smallest first: the place the user gave, until the
    /// thread returns.
    pub fn active_key(&self) -> String {
        let returned = self.returned_at();
        match &self.active_order_key {
            Some(key) if self.active_order_at.is_some_and(|at| at >= returned) => key.clone(),
            _ => order::implied_key(returned),
        }
    }

    pub fn cmp_active(&self, other: &Self) -> Ordering {
        (self.active_key(), &self.id).cmp(&(other.active_key(), &other.id))
    }

    /// Pinned threads never moved come first, newest first, then the others in their order.
    pub fn cmp_pinned(&self, other: &Self) -> Ordering {
        fn rank(thread: &Thread) -> (Option<&str>, Reverse<Millis>, &ThreadId) {
            let key = thread.pin_order_key.as_deref();
            let created = if key.is_some() { 0 } else { thread.created_at };
            (key, Reverse(created), &thread.id)
        }
        rank(self).cmp(&rank(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: &str, created_at: Millis) -> Thread {
        let workspace = Workspace {
            kind: WorkspaceKind::Local,
            path: "/work".into(),
            branch: None,
            base_branch: None,
        };
        let config = Settings::default().default_config;
        Thread::new(
            id.into(),
            "p".into(),
            "Title",
            config,
            workspace,
            created_at,
        )
    }

    #[test]
    fn a_visit_clears_done_failed_and_woke() {
        let mut thread = thread("t", 1);
        assert!(!thread.is_unread());
        thread.last_turn_ended_at = Some(10);
        thread.last_turn_outcome = Some(TurnOutcome::Completed);
        assert!(thread.is_done() && thread.is_unread());
        thread.last_visited_at = Some(9);
        assert!(thread.is_done());
        thread.last_visited_at = Some(10);
        assert!(!thread.is_done() && !thread.is_unread());

        thread.woke_at = Some(11);
        assert!(thread.has_woken() && thread.is_unread() && !thread.is_done());
        thread.snoozed_until = Some(50);
        assert!(!thread.has_woken());

        thread.status = ThreadStatus::Failed;
        thread.last_turn_ended_at = Some(20);
        thread.last_turn_outcome = Some(TurnOutcome::Failed);
        assert!(thread.has_failed() && !thread.is_done());
    }

    #[test]
    fn a_stopped_turn_is_not_done() {
        let mut thread = thread("t", 1);
        thread.last_turn_ended_at = Some(10);
        thread.last_turn_outcome = Some(TurnOutcome::Interrupted);
        assert!(!thread.is_done() && thread.is_unread());
    }

    #[test]
    fn only_delegated_threads_have_a_parent() {
        let mut thread = thread("t", 1);
        assert_eq!(thread.parent(), None);
        for (kind, parent) in [
            (OriginKind::Delegate, Some(ThreadId::new("a"))),
            (OriginKind::Fork, None),
        ] {
            thread.origin = Some(ThreadOrigin {
                kind,
                thread_id: Some("a".into()),
            });
            assert_eq!(thread.parent(), parent.as_ref());
        }
    }

    #[test]
    fn a_place_given_by_hand_holds_until_the_thread_returns() {
        let (old, mut new) = (thread("old", 10), thread("new", 20));
        assert!(new.cmp_active(&old).is_lt());
        new.active_order_key = order::key_between(Some(&old.active_key()), None);
        new.active_order_at = Some(30);
        assert!(new.cmp_active(&old).is_gt());
        new.turn_started_at = Some(31);
        assert!(new.cmp_active(&old).is_lt());
    }

    #[test]
    fn pinned_threads_sort_by_key_after_those_never_moved() {
        let mut all = [
            thread("a", 1),
            thread("b", 2),
            thread("c", 3),
            thread("d", 4),
        ];
        all[2].pin_order_key = Some("b".into());
        all[3].pin_order_key = Some("bn".into());
        all.sort_by(Thread::cmp_pinned);
        assert_eq!(
            all.map(|thread| thread.id.as_str().to_owned()),
            ["b", "a", "c", "d"]
        );
    }
}

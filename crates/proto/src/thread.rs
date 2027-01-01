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
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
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
    Background {
        count: u32,
        /// Only commands that are taken for servers: the work is done all the same.
        #[serde(default)]
        quiet: bool,
    },
    /// Failed: the agent's usage limit is reached.
    UsageLimited { resets_at: Option<Millis> },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// A thread that was stopped from outside, which the server takes up again by itself: once
/// the usage limit is over ([`Settings::auto_resume`]), or after RustyCrew closed while it
/// was at work ([`Settings::resume_after_restart`]). Any new turn removes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoResume {
    /// The turn that was stopped.
    pub turn_id: TurnId,
    /// When to go on. `None` when only the user may: after too many tries, or too late.
    pub at: Option<Millis>,
    /// Automatic tries that ran into the limit again.
    #[serde(default)]
    pub tries: u8,
    /// Only the stop holds the queue back.
    #[serde(default)]
    pub unpause: bool,
    /// RustyCrew closed while the thread was at work.
    #[serde(default)]
    pub restart: bool,
}

/// How the latest finished turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnOutcome {
    Completed,
    /// Stopped by the user or by a restart.
    Interrupted,
    Failed,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    Fork,
    /// Started by another thread's agent through the MCP server.
    Delegate,
    Schedule,
    /// A side conversation: questions about the other thread, asked next to it.
    Side,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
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
    /// When the latest work ended: a turn, or later what it left running.
    pub last_turn_ended_at: Option<Millis>,
    pub last_turn_outcome: Option<TurnOutcome>,
    /// When it last asked for an approval or an answer. Stays after that.
    #[serde(default)]
    pub waiting_since: Option<Millis>,
    #[serde(default)]
    pub auto_resume: Option<AutoResume>,
    /// Taken up after a restart, with no message of the user since. A restart that cuts it
    /// off again leaves it to the user, so that nothing goes round in circles.
    #[serde(default)]
    pub restart_resumed: bool,
    /// The user pressed Stop on the latest turn.
    #[serde(default)]
    pub stop_asked: bool,

    /// Subagents at work right now.
    pub subagent_count: u32,
    /// Queued messages wait for the user, e.g. after Stop or a restart.
    pub queue_paused: bool,
    pub pull_request: Option<PullRequest>,
    /// Whether failed checks and reviews of the pull request start a turn. `None` follows
    /// [`Settings::watch_pull_requests`].
    #[serde(default)]
    pub watch_pull_request: Option<bool>,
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
            waiting_since: None,
            auto_resume: None,
            restart_resumed: false,
            stop_asked: false,
            subagent_count: 0,
            queue_paused: false,
            pull_request: None,
            watch_pull_request: None,
            context: None,
        }
    }

    /// Plans to take the thread up after RustyCrew closed while it was at work: its turn
    /// `turn_id` was cut off at `at`. `unpause` when only that holds the queue back.
    /// A thread that was taken up this way already waits for the user.
    pub fn cut_off(&mut self, turn_id: TurnId, at: Millis, unpause: bool) {
        self.auto_resume = Some(AutoResume {
            turn_id,
            at: (!self.restart_resumed).then_some(at),
            tries: 0,
            unpause,
            restart: true,
        });
        self.last_turn_outcome = Some(TurnOutcome::Interrupted);
    }

    /// The thread whose agent started this one, or that this one is beside. Such threads are
    /// not listed by themselves.
    pub fn parent(&self) -> Option<&ThreadId> {
        let origin = self.origin.as_ref()?;
        origin
            .thread_id
            .as_ref()
            .filter(|_| matches!(origin.kind, OriginKind::Delegate | OriginKind::Side))
    }

    /// The thread that this side conversation is about. `None` for every other thread.
    pub fn beside(&self) -> Option<&ThreadId> {
        self.parent().filter(|_| self.is_side())
    }

    /// Whether this is a side conversation.
    pub fn is_side(&self) -> bool {
        let kind = self.origin.as_ref().map(|origin| origin.kind);
        kind == Some(OriginKind::Side)
    }

    pub fn is_snoozed(&self) -> bool {
        self.snoozed_until.is_some()
    }

    fn unseen(&self, at: Option<Millis>) -> bool {
        at.is_some_and(|at| self.last_visited_at.is_none_or(|visited| at > visited))
    }

    /// Work ended or a snooze was over since the last visit.
    pub fn is_unread(&self) -> bool {
        (!self.is_working() && self.unseen(self.last_turn_ended_at)) || self.has_woken()
    }

    /// Finished, and the user has not looked yet.
    pub fn is_done(&self) -> bool {
        self.status == ThreadStatus::Idle
            && !self.is_working()
            && self.last_turn_outcome == Some(TurnOutcome::Completed)
            && self.unseen(self.last_turn_ended_at)
    }

    /// Back from a snooze, and the user has not looked yet.
    pub fn has_woken(&self) -> bool {
        !self.is_snoozed() && self.unseen(self.woke_at)
    }

    /// The thread whose agent started this one, at once or through a schedule it made.
    pub fn creator(&self) -> Option<&ThreadId> {
        let origin = self.origin.as_ref()?;
        matches!(origin.kind, OriginKind::Delegate | OriginKind::Schedule)
            .then_some(origin.thread_id.as_ref())?
    }

    /// What [`Self::watches_pull_request`] says when nothing was chosen for this thread. Work
    /// that an agent gave away is for that agent to follow.
    pub fn watches_by_default(&self, settings: &Settings) -> bool {
        settings.watch_pull_requests && self.creator().is_none()
    }

    /// Whether failed checks and reviews of the pull request start a turn here. Never in a side
    /// conversation: its thread is the one that works on it.
    pub fn watches_pull_request(&self, settings: &Settings) -> bool {
        !self.is_side()
            && (settings.wake_on_checks || settings.wake_on_reviews)
            && self
                .watch_pull_request
                .unwrap_or_else(|| self.watches_by_default(settings))
    }

    /// The agent works, or something it started still does.
    pub fn is_working(&self) -> bool {
        match self.status {
            ThreadStatus::Starting | ThreadStatus::Running => true,
            ThreadStatus::Idle => {
                matches!(
                    self.reason,
                    Some(StatusReason::Background { quiet: false, .. })
                )
            }
            _ => false,
        }
    }

    /// A turn is open, or what one left behind still works.
    pub fn is_at_work(&self) -> bool {
        self.status.is_busy() || self.is_working()
    }

    /// The status a person should be told: a thread at work does not rest.
    pub fn shown_status(&self) -> ThreadStatus {
        match self.status {
            ThreadStatus::Idle if self.is_working() => ThreadStatus::Running,
            status => status,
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

    /// Listed in this section, or on the shelf of working threads taken from it.
    pub fn is_in(&self, section: rpc::ThreadSection) -> bool {
        let listed = !self.is_snoozed()
            && self.settled_at.is_none()
            && self.archived_at.is_none()
            && self.parent().is_none();
        listed && self.pinned == (section == rpc::ThreadSection::Pinned)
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

/// The keys to write to move a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    /// Of the thread itself.
    pub key: String,
    /// Of the others in its new section, when there was no room between two of them.
    pub others: Vec<(ThreadId, String)>,
}

/// Puts a thread right above `before`, or last. `None` when `before` is not in the section.
pub fn arrange<'a>(
    threads: impl IntoIterator<Item = &'a Thread>,
    id: &ThreadId,
    section: rpc::ThreadSection,
    before: Option<&ThreadId>,
    now: Millis,
) -> Option<Move> {
    let threads = threads.into_iter();
    let mut others: Vec<&Thread> = threads
        .filter(|thread| thread.id != *id && thread.is_in(section))
        .collect();
    match section {
        rpc::ThreadSection::Pinned => others.sort_by(|a, b| a.cmp_pinned(b)),
        rpc::ThreadSection::Active => others.sort_by(|a, b| a.cmp_active(b)),
    }
    let index = match before {
        None => others.len(),
        Some(before) => others.iter().position(|other| other.id == *before)?,
    };
    if let Some(key) = key_at(&others, index, section, now) {
        let others = Vec::new();
        return Some(Move { key, others });
    }
    let mut keys = order::spread_keys(others.len() + 1);
    let key = keys.remove(index);
    let others = others.iter().map(|other| other.id.clone()).zip(keys);
    let others = others.collect();
    Some(Move { key, others })
}

/// The key for a thread put at `index` of a sorted section. `None` when there is no room:
/// every thread of the section then needs a new key.
fn key_at(
    others: &[&Thread],
    index: usize,
    section: rpc::ThreadSection,
    now: Millis,
) -> Option<String> {
    let above = index.checked_sub(1).and_then(|above| others.get(above));
    let below = others.get(index);
    match section {
        rpc::ThreadSection::Pinned => {
            // Threads never moved come first, by date: nothing fits among them.
            if below.is_some_and(|below| below.pin_order_key.is_none()) {
                return None;
            }
            let above = above.and_then(|above| above.pin_order_key.as_deref());
            order::key_between(
                above,
                below.and_then(|below| below.pin_order_key.as_deref()),
            )
        }
        rpc::ThreadSection::Active => {
            let below = below.map(|below| below.active_key());
            let Some(above) = above else {
                // Threads that come back later still go above this one.
                let top = order::implied_key(now);
                return order::key_between(Some(&top), below.as_deref())
                    .or_else(|| order::key_between(None, below.as_deref()));
            };
            order::key_between(Some(&above.active_key()), below.as_deref())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpc::ThreadSection;

    fn thread(id: &str, created_at: Millis) -> Thread {
        let workspace = Workspace {
            kind: WorkspaceKind::Local,
            path: "/work".into(),
            branch: None,
            base_branch: None,
            borrowed: false,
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
    fn a_thread_follows_the_settings_until_it_says_otherwise() {
        let mut thread = thread("t", 1);
        let mut settings = Settings::default();
        assert!(!thread.watches_pull_request(&settings));
        thread.watch_pull_request = Some(true);
        assert!(thread.watches_pull_request(&settings));
        settings.watch_pull_requests = true;
        thread.watch_pull_request = Some(false);
        assert!(!thread.watches_pull_request(&settings));
        thread.watch_pull_request = None;
        assert!(thread.watches_pull_request(&settings));
        // Work of another agent is not followed unless it is chosen.
        thread.origin = Some(ThreadOrigin {
            kind: OriginKind::Delegate,
            thread_id: Some("lead".into()),
        });
        assert!(!thread.watches_pull_request(&settings));
        thread.watch_pull_request = Some(true);
        assert!(thread.watches_pull_request(&settings));
        // A side conversation is not for work, whatever was chosen.
        let origin = thread.origin.replace(ThreadOrigin {
            kind: OriginKind::Side,
            thread_id: Some("lead".into()),
        });
        assert!(!thread.watches_pull_request(&settings));
        thread.origin = origin;
        // With nothing left to be told about, nobody is woken.
        settings.wake_on_checks = false;
        assert!(thread.watches_pull_request(&settings));
        settings.wake_on_reviews = false;
        assert!(!thread.watches_pull_request(&settings));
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
        assert!(thread.is_unread() && !thread.is_done());
    }

    #[test]
    fn a_stopped_turn_is_not_done() {
        let mut thread = thread("t", 1);
        thread.last_turn_ended_at = Some(10);
        thread.last_turn_outcome = Some(TurnOutcome::Interrupted);
        assert!(!thread.is_done() && thread.is_unread());
    }

    #[test]
    fn only_delegated_threads_and_side_conversations_have_a_parent() {
        let mut thread = thread("t", 1);
        assert_eq!((thread.parent(), thread.beside()), (None, None));
        for (kind, parent) in [
            (OriginKind::Delegate, Some(ThreadId::new("a"))),
            (OriginKind::Side, Some(ThreadId::new("a"))),
            (OriginKind::Fork, None),
        ] {
            thread.origin = Some(ThreadOrigin {
                kind,
                thread_id: Some("a".into()),
            });
            assert_eq!(thread.parent(), parent.as_ref());
            let is_side = kind == OriginKind::Side;
            assert_eq!(thread.is_side(), is_side);
            assert_eq!(thread.beside(), parent.as_ref().filter(|_| is_side));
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

    #[test]
    fn pinned_threads_never_moved_leave_no_room_between_them() {
        let mut others = [thread("a", 2), thread("b", 1)];
        let at = |others: &[Thread], index| {
            let others: Vec<&Thread> = others.iter().collect();
            key_at(&others, index, ThreadSection::Pinned, 9)
        };
        assert_eq!(at(&others, 0), None);
        assert_eq!(at(&others, 1), None);
        assert!(at(&others, 2).is_some(), "the end is free");
        assert!(at(&[], 0).is_some());
        others[1].pin_order_key = Some("n".into());
        assert!(at(&others, 1).unwrap().as_str() < "n");
        others[0].pin_order_key = Some("n".into());
        assert_eq!(at(&others, 1), None, "two threads with the same key");
    }

    #[test]
    fn a_thread_dropped_on_top_stays_below_later_returns() {
        let other = thread("a", 1_000);
        let at = |index, now| key_at(&[&other], index, ThreadSection::Active, now).unwrap();
        let key = at(0, 5_000);
        assert!(key < other.active_key());
        assert!(key > order::implied_key(5_001));
        // Two things in the same millisecond still have an order.
        assert!(at(0, 1_000) < other.active_key());
        assert!(at(1, 5_000) > other.active_key());
    }

    #[test]
    fn a_move_without_room_gives_every_thread_a_key() {
        let mut all = [
            thread("a", 3),
            thread("b", 2),
            thread("c", 1),
            thread("d", 4),
        ];
        all[..3].iter_mut().for_each(|thread| thread.pinned = true);
        let go = |all: &[Thread], section, before: Option<&str>| {
            let before = before.map(ThreadId::new);
            arrange(all, &"d".into(), section, before.as_ref(), 9)
        };
        let moved = go(&all, ThreadSection::Pinned, Some("b")).unwrap();
        assert_eq!(moved.others.len(), 3);
        for (id, key) in &moved.others {
            let known = all.iter_mut().find(|thread| thread.id == *id).unwrap();
            known.pin_order_key = Some(key.clone());
        }
        all[3].pinned = true;
        all[3].pin_order_key = Some(moved.key);
        all.sort_by(Thread::cmp_pinned);
        assert_eq!(
            all.each_ref().map(|thread| thread.id.as_str()),
            ["a", "d", "b", "c"]
        );
        // From now on one key is enough.
        let again = go(&all, ThreadSection::Pinned, Some("c")).unwrap();
        assert!(again.others.is_empty());

        assert!(
            go(&all, ThreadSection::Active, None)
                .unwrap()
                .others
                .is_empty()
        );
        assert_eq!(
            go(&all, ThreadSection::Active, Some("a")),
            None,
            "a is pinned"
        );
    }
}

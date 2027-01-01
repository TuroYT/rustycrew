//! How a thread moves between pinned, active, snoozed and settled. The server decides; the
//! rules are here so that a client can show the result at once.

use crate::rpc::ThreadPatch;
use crate::*;

fn conflict<T>(message: impl Into<String>) -> Result<T, RpcError> {
    Err(RpcError::new(ErrorCode::Conflict, message))
}

impl Thread {
    /// Refuses a patch before anything of it is done. `queued` messages wait in the thread,
    /// and `background` agents or commands run in it.
    pub fn check_place(
        &self,
        patch: &ThreadPatch,
        queued: usize,
        background: u32,
        now: Millis,
    ) -> Result<(), RpcError> {
        if patch.settled == Some(true) && self.settled_at.is_none() {
            self.can_settle(queued, background)?;
        }
        if patch.unread == Some(true) && self.last_turn_ended_at.is_none() {
            return conflict(
                "No work has ended in this thread yet, so there is nothing to mark as unread.",
            );
        }
        if let Some(Some(until)) = patch.snoozed_until {
            if self.archived_at.is_some() {
                return conflict("This thread is archived. Restore it before snoozing.");
            }
            if until <= now {
                return conflict("That snooze time has passed. Choose another time.");
            }
            if self.status == ThreadStatus::NeedsApproval {
                return conflict(
                    "This thread is waiting on an approval. Answer it before snoozing.",
                );
            }
        }
        Ok(())
    }

    pub fn can_settle(&self, queued: usize, background: u32) -> Result<(), RpcError> {
        let why = if self.status.needs_user() {
            "is waiting on an approval or question. Answer it before settling."
        } else if self.status.is_busy() {
            "is still running. Stop it before settling."
        } else if queued > 0 {
            "has a queued message. Send it or remove it from the queue before settling."
        } else if background > 0 {
            "is still running background agents or commands, and settling would end them. Wait for them to finish, or press Stop, then settle."
        } else {
            return Ok(());
        };
        conflict(format!("This thread {why}"))
    }

    /// Applies the parts of a patch about its place, once [`Self::check_place`] allowed them.
    pub fn apply_place(&mut self, patch: &ThreadPatch, now: Millis) {
        match patch.unread {
            // As if the user had last looked right before the end of the last turn.
            Some(true) => self.last_visited_at = self.last_turn_ended_at.map(|end| end - 1),
            Some(false) => self.see(now),
            None => {}
        }
        match patch.pinned {
            Some(true) => {
                self.come_back(now);
                self.pinned = true;
            }
            Some(false) => self.unpin(),
            None => {}
        }
        match patch.settled {
            Some(true) => self.settle(now),
            Some(false) if self.settled_at.is_some() => self.come_back(now),
            _ => {}
        }
        match patch.snoozed_until {
            Some(Some(until)) => {
                self.settled_at = None;
                self.snoozed_until = Some(until);
                self.snoozed_at = Some(now);
                self.woke_at = None;
            }
            Some(None) if self.is_snoozed() => self.come_back(now),
            _ => {}
        }
        match patch.archived {
            Some(true) => {
                // Out of the list, it has nothing to come back for.
                self.end_snooze();
                self.archived_at.get_or_insert(now);
            }
            Some(false) => self.archived_at = None,
            None => {}
        }
        self.auto_settle = patch.auto_settle.unwrap_or(self.auto_settle);
        self.watch_pull_request = patch.watch_pull_request.unwrap_or(self.watch_pull_request);
    }

    /// Gives it the place [`arrange`] found.
    pub fn put(&mut self, section: rpc::ThreadSection, key: String, now: Millis) {
        self.come_back(now);
        match section {
            rpc::ThreadSection::Pinned => {
                self.pinned = true;
                self.pin_order_key = Some(key);
            }
            rpc::ThreadSection::Active => {
                self.unpin();
                self.active_order_key = Some(key);
                self.active_order_at = Some(now);
            }
        }
    }

    pub fn settle(&mut self, now: Millis) {
        self.unpin();
        self.end_snooze();
        self.active_order_key = None;
        self.active_order_at = None;
        self.settled_at.get_or_insert(now);
    }

    /// Back among the active threads, on top, if it was settled or snoozed.
    pub fn come_back(&mut self, now: Millis) {
        if self.settled_at.take().is_some() || self.is_snoozed() {
            self.unsettled_at = Some(now);
        }
        self.end_snooze();
    }

    /// The user looked at it.
    pub fn see(&mut self, now: Millis) {
        self.last_visited_at = self.last_visited_at.max(Some(now));
    }

    fn unpin(&mut self) {
        self.pinned = false;
        self.pin_order_key = None;
    }

    fn end_snooze(&mut self) {
        self.snoozed_until = None;
        self.snoozed_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::ThreadSection;

    fn thread() -> Thread {
        let workspace = Workspace {
            kind: WorkspaceKind::Local,
            path: "/work".into(),
            branch: None,
            base_branch: None,
            borrowed: false,
        };
        let config = Settings::default().default_config;
        Thread::new("t".into(), "p".into(), "T", config, workspace, 1)
    }

    fn settled(on: bool) -> ThreadPatch {
        ThreadPatch {
            settled: Some(on),
            ..Default::default()
        }
    }

    fn snoozed(until: Option<Millis>) -> ThreadPatch {
        ThreadPatch {
            snoozed_until: Some(until),
            ..Default::default()
        }
    }

    #[test]
    fn settling_is_refused_while_something_is_left() {
        let refusal = |status, queued, background| {
            let mut thread = thread();
            thread.status = status;
            let check = thread.check_place(&settled(true), queued, background, 9);
            check.err().map(|error| error.message)
        };
        assert_eq!(refusal(ThreadStatus::Idle, 0, 0), None);
        assert_eq!(refusal(ThreadStatus::Failed, 0, 0), None);
        for (status, queued, background, word) in [
            (ThreadStatus::NeedsApproval, 1, 1, "approval or question"),
            (ThreadStatus::NeedsAnswer, 0, 0, "approval or question"),
            (ThreadStatus::Running, 1, 1, "still running. Stop it"),
            (ThreadStatus::Starting, 0, 0, "still running. Stop it"),
            (ThreadStatus::Idle, 1, 1, "queued message"),
            (ThreadStatus::Idle, 0, 1, "background agents"),
        ] {
            let message = refusal(status, queued, background).unwrap();
            assert!(message.contains(word), "{status:?}: {message}");
        }
    }

    #[test]
    fn a_settled_thread_can_be_settled_again() {
        let mut thread = thread();
        thread.settled_at = Some(5);
        thread.status = ThreadStatus::Running;
        assert_eq!(thread.check_place(&settled(true), 1, 1, 9), Ok(()));
        thread.apply_place(&settled(true), 9);
        assert_eq!(thread.settled_at, Some(5));
    }

    #[test]
    fn settling_forgets_the_place_and_coming_back_puts_it_on_top() {
        let mut thread = thread();
        thread.put(ThreadSection::Pinned, "n".into(), 3);
        assert_eq!(
            (thread.pinned, thread.pin_order_key.as_deref()),
            (true, Some("n"))
        );
        thread.apply_place(&settled(true), 10);
        assert_eq!((thread.pinned, &thread.pin_order_key), (false, &None));
        assert!(!thread.is_in(ThreadSection::Active));
        thread.apply_place(&settled(false), 20);
        assert_eq!((thread.settled_at, thread.unsettled_at), (None, Some(20)));
        thread.apply_place(&settled(false), 30);
        assert_eq!(thread.unsettled_at, Some(20), "it was already back");
    }

    #[test]
    fn a_snooze_needs_a_time_to_come() {
        let mut thread = thread();
        for (until, allowed) in [(8, false), (9, false), (10, true), (SNOOZE_FOREVER, true)] {
            let check = thread.check_place(&snoozed(Some(until)), 0, 0, 9);
            assert_eq!(check.is_ok(), allowed, "{until}");
        }
        thread.woke_at = Some(4);
        thread.apply_place(&snoozed(Some(10)), 9);
        assert!(thread.is_snoozed() && thread.woke_at.is_none());
        thread.apply_place(&snoozed(None), 9);
        assert!(!thread.is_snoozed() && !thread.has_woken());
        assert_eq!(thread.unsettled_at, Some(9));
        thread.archived_at = Some(9);
        assert!(thread.check_place(&snoozed(Some(10)), 0, 0, 9).is_err());
    }

    #[test]
    fn archiving_ends_a_snooze_and_restoring_does_not_bring_it_back() {
        let mut thread = thread();
        thread.apply_place(&snoozed(Some(90)), 9);
        for (archived, at) in [(true, Some(10)), (false, None)] {
            let patch = ThreadPatch {
                archived: Some(archived),
                ..Default::default()
            };
            thread.apply_place(&patch, 10);
            assert_eq!(
                (thread.archived_at, thread.is_snoozed()),
                (at, false),
                "{archived}"
            );
        }
    }

    #[test]
    fn unread_goes_back_to_right_before_the_end() {
        let mut thread = thread();
        let unread = |on| ThreadPatch {
            unread: Some(on),
            ..Default::default()
        };
        assert!(thread.check_place(&unread(true), 0, 0, 9).is_err());
        thread.last_turn_ended_at = Some(7);
        thread.last_turn_outcome = Some(TurnOutcome::Completed);
        thread.apply_place(&unread(true), 9);
        assert!(thread.is_unread() && thread.is_done());
        thread.apply_place(&unread(false), 9);
        assert!(!thread.is_unread());
    }
}

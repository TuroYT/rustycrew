//! Where a thread stands in the user's list: pinned, active, snoozed or settled, and
//! whether it wants a look.

use super::{Engine, Reply, actor::Actor, conflict, not_found};
use crate::{
    Shared,
    util::{internal, now},
};
use rustycrew_proto::{rpc::*, *};

/// A place in the pinned or the active threads.
enum Place {
    Pinned(String),
    Active(String),
}

impl Engine {
    /// Moves a thread right above another one, or to the end of a section.
    pub async fn reorder(&self, app: &Shared, call: ThreadReorder) -> Reply<Thread> {
        let ThreadReorder {
            id,
            section,
            before,
        } = call;
        // The place of one thread depends on the keys of its neighbours.
        let _alone = self.ordering.lock().await;
        let threads = app.store.threads(false).await.map_err(internal)?;
        let Some(moved) = arrange(&threads, &id, section, before.as_ref(), now()) else {
            return conflict("The thread at that place has moved meanwhile. Drop this one again.");
        };
        let thread = self.place(app, &id, section, moved.key).await?;
        for (other, key) in moved.others {
            self.place(app, &other, section, key).await?;
        }
        Ok(thread)
    }

    async fn place(
        &self,
        app: &Shared,
        id: &ThreadId,
        section: ThreadSection,
        key: String,
    ) -> Reply<Thread> {
        let place = match section {
            ThreadSection::Pinned => Place::Pinned(key),
            ThreadSection::Active => Place::Active(key),
        };
        self.ask(app, id, |actor| Box::pin(actor.place(place)))
            .await
    }

    pub async fn visit(&self, app: &Shared, id: &ThreadId) -> Reply<Thread> {
        self.ask(app, id, |actor| Box::pin(actor.visit())).await
    }
}

impl Actor {
    /// Refuses a patch before anything of it is done.
    pub(super) fn check_place(&self, patch: &ThreadPatch) -> Reply<()> {
        if patch.settled == Some(true) && self.thread.settled_at.is_none() {
            self.refuse_to_settle()?;
        }
        if patch.unread == Some(true) && self.thread.last_turn_ended_at.is_none() {
            return conflict(
                "No work has ended in this thread yet, so there is nothing to mark as unread.",
            );
        }
        if let Some(Some(until)) = patch.snoozed_until {
            if self.thread.archived_at.is_some() {
                return conflict("This thread is archived. Restore it before snoozing.");
            }
            if until <= now() {
                return conflict("That snooze time has passed. Choose another time.");
            }
            if self.thread.status == ThreadStatus::NeedsApproval {
                return conflict(
                    "This thread is waiting on an approval. Answer it before snoozing.",
                );
            }
        }
        Ok(())
    }

    fn refuse_to_settle(&self) -> Reply<()> {
        let status = self.thread.status;
        let why = if status.needs_user() {
            "is waiting on an approval or question. Answer it before settling."
        } else if status.is_busy() {
            "is still running. Stop it before settling."
        } else if !self.queue.is_empty() {
            "has a queued message. Send it or remove it from the queue before settling."
        } else if self.timeline.background_count() > 0 {
            "is still running background agents or commands, and settling would end them. Wait for them to finish, or press Stop, then settle."
        } else {
            return Ok(());
        };
        conflict(format!("This thread {why}"))
    }

    /// Applies the parts of a patch about its place. [`Self::check_place`] came before.
    pub(super) fn apply_place(&mut self, patch: &ThreadPatch) {
        let now = now();
        match patch.unread {
            // As if the user had last looked right before the end of the last turn.
            Some(true) => {
                self.thread.last_visited_at = self.thread.last_turn_ended_at.map(|end| end - 1);
            }
            Some(false) => self.see(now),
            None => {}
        }
        match patch.pinned {
            Some(true) => {
                self.come_back(now);
                self.thread.pinned = true;
            }
            Some(false) => self.unpin(),
            None => {}
        }
        match patch.settled {
            Some(true) => self.settle(now),
            Some(false) if self.thread.settled_at.is_some() => self.come_back(now),
            _ => {}
        }
        match patch.snoozed_until {
            Some(Some(until)) => {
                self.thread.settled_at = None;
                self.thread.snoozed_until = Some(until);
                self.thread.snoozed_at = Some(now);
                self.thread.woke_at = None;
                self.app.engine.alarm.notify_one();
            }
            Some(None) if self.thread.is_snoozed() => self.come_back(now),
            _ => {}
        }
        self.thread.auto_settle = patch.auto_settle.unwrap_or(self.thread.auto_settle);
    }

    fn unpin(&mut self) {
        self.thread.pinned = false;
        self.thread.pin_order_key = None;
    }

    fn settle(&mut self, now: Millis) {
        self.unpin();
        self.end_snooze();
        self.thread.active_order_key = None;
        self.thread.active_order_at = None;
        self.thread.settled_at.get_or_insert(now);
    }

    pub(super) fn end_snooze(&mut self) {
        self.thread.snoozed_until = None;
        self.thread.snoozed_at = None;
    }

    /// Back among the active threads, on top, if it was settled or snoozed.
    pub(super) fn come_back(&mut self, now: Millis) {
        if self.thread.settled_at.take().is_some() || self.thread.is_snoozed() {
            self.thread.unsettled_at = Some(now);
        }
        self.end_snooze();
    }

    /// Ends a snooze because something needs the user, or the time came. The caller saves.
    pub(super) fn wake_up(&mut self) {
        if self.thread.is_snoozed() {
            let now = now();
            self.come_back(now);
            self.thread.woke_at = Some(now);
        }
    }

    pub(super) async fn wake_if_due(&mut self, now: Millis) -> Reply<()> {
        if self.thread.snoozed_until.is_some_and(|until| until <= now) {
            self.wake_up();
            return self.save_alone().await;
        }
        Ok(())
    }

    pub(super) fn see(&mut self, now: Millis) {
        self.thread.last_visited_at = self.thread.last_visited_at.max(Some(now));
    }

    pub(super) async fn visit(&mut self) -> Reply<Thread> {
        self.refuse_if_deleting()?;
        self.see(now());
        self.save_alone().await?;
        Ok(self.thread.clone())
    }

    async fn place(&mut self, place: Place) -> Reply<Thread> {
        self.available()?;
        let now = now();
        self.come_back(now);
        match place {
            Place::Pinned(key) => {
                self.thread.pinned = true;
                self.thread.pin_order_key = Some(key);
            }
            Place::Active(key) => {
                self.unpin();
                self.thread.active_order_key = Some(key);
                self.thread.active_order_at = Some(now);
            }
        }
        self.save_alone().await?;
        Ok(self.thread.clone())
    }

    /// Settles a thread that nobody asked to settle.
    async fn settle_alone(&mut self) -> Reply<()> {
        self.settle(now());
        self.save_alone().await?;
        self.retire().await
    }

    pub(super) async fn settle_if_untouched_since(&mut self, time: Millis) -> Reply<()> {
        let snoozed = self.thread.is_snoozed();
        if !snoozed && is_forgotten(&self.thread, time) && self.may_settle_alone() {
            return self.settle_alone().await;
        }
        Ok(())
    }

    /// Its pull request was just merged or closed.
    pub(super) async fn settle_with_pull_request(&mut self) -> Reply<()> {
        let settings = self.app.store.settings().await.map_err(internal)?;
        if settings.settle_on_merge && self.may_settle_alone() {
            return self.settle_alone().await;
        }
        Ok(())
    }

    fn may_settle_alone(&self) -> bool {
        let thread = &self.thread;
        thread.auto_settle
            && !thread.pinned
            && thread.settled_at.is_none()
            && thread.archived_at.is_none()
            && thread.status == ThreadStatus::Idle
            && self.refuse_to_settle().is_ok()
    }

    /// Names the thread again from what was said in it.
    pub(super) async fn rename(&mut self, title: String) -> Reply<Thread> {
        self.refuse_if_deleting()?;
        self.thread.title = title;
        self.save_alone().await?;
        Ok(self.thread.clone())
    }
}

/// Whether nothing happened to the thread since `time`.
pub(super) fn is_forgotten(thread: &Thread, time: Millis) -> bool {
    Some(thread.last_activity_at).max(thread.unsettled_at) < Some(time)
}

impl Engine {
    /// Names a thread again from its conversation, with the writer agent when there is one.
    pub async fn retitle(&self, app: &Shared, id: &ThreadId) -> Reply<Thread> {
        if app.store.thread(id).await.map_err(internal)?.is_none() {
            return not_found(super::NO_THREAD);
        }
        let messages = app.store.messages(id).await.map_err(internal)?;
        let Some(prompt) = super::writer::retitle_prompt(&messages) else {
            return conflict(
                "Nothing was said in this thread yet, so it cannot be named after it.",
            );
        };
        let answer = self.write_text(app, &app.config.home, &prompt).await?;
        let title = match answer {
            Some(answer) => super::writer::clean_title(&answer)
                .ok_or_else(|| super::failed("The agent did not find a title. Try again."))?,
            None => super::writer::first_title(&messages),
        };
        self.ask(app, id, |actor| Box::pin(actor.rename(title)))
            .await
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
        Thread::new(id.into(), "p".into(), "T", config, workspace, created_at)
    }

    #[test]
    fn coming_back_counts_as_activity() {
        let mut thread = thread("a", 10);
        assert!(!is_forgotten(&thread, 10));
        assert!(is_forgotten(&thread, 11));
        thread.unsettled_at = Some(20);
        assert!(!is_forgotten(&thread, 20));
        assert!(is_forgotten(&thread, 21));
    }
}

//! Where a thread stands in the user's list: pinned, active, snoozed or settled, and
//! whether it wants a look.

use super::{Engine, Reply, actor::Actor, conflict, not_found};
use crate::{
    Shared,
    util::{internal, now},
};
use rustycrew_proto::{rpc::*, *};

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
        self.ask(app, id, move |actor| Box::pin(actor.place(section, key)))
            .await
    }

    pub async fn visit(&self, app: &Shared, id: &ThreadId) -> Reply<Thread> {
        self.ask(app, id, |actor| Box::pin(actor.visit())).await
    }
}

impl Actor {
    /// Ends a snooze because something needs the user, or the time came. The caller saves.
    pub(super) fn wake_up(&mut self) {
        if self.thread.is_snoozed() {
            let now = now();
            self.thread.come_back(now);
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

    pub(super) async fn visit(&mut self) -> Reply<Thread> {
        self.refuse_if_deleting()?;
        self.thread.see(now());
        self.save_alone().await?;
        Ok(self.thread.clone())
    }

    async fn place(&mut self, section: ThreadSection, key: String) -> Reply<Thread> {
        self.available()?;
        self.thread.put(section, key, now());
        self.save_alone().await?;
        Ok(self.thread.clone())
    }

    /// Settles a thread that nobody asked to settle.
    async fn settle_alone(&mut self) -> Reply<()> {
        self.thread.settle(now());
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
            && thread
                .can_settle(self.queue.len(), self.timeline.background_count())
                .is_ok()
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
    /// Names a thread again from its conversation, as it was named at its start.
    pub async fn retitle(&self, app: &Shared, id: &ThreadId) -> Reply<Thread> {
        let Some(thread) = app.store.thread(id).await.map_err(internal)? else {
            return not_found(super::NO_THREAD);
        };
        let messages = app.store.messages(id).await.map_err(internal)?;
        let Some(prompt) = super::writer::retitle_prompt(&messages) else {
            return conflict(
                "Nothing was said in this thread yet, so it cannot be named after it.",
            );
        };
        let answer = self.write_title(app, &thread.config.agent, &prompt).await?;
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
            borrowed: false,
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

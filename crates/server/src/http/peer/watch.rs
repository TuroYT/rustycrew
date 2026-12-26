//! A device that only wants to be told what needs the user: the `watch` stream.
//!
//! It gets no `Hello` and no change of the shell, so that a phone in a pocket receives a few
//! hundred bytes for each notice and nothing else.

use super::{
    super::calls::{End, every},
    port::{LANE_ROOM, Port},
};
use crate::{Shared, auth::Session, util::now};
use rustycrew_peer::{Event, Lane};
use rustycrew_proto::{
    News, Notice, ServerFrame, ShellChange, Thread, ThreadId, ThreadStatus, WatchFrame,
};
use std::{cmp::Reverse, collections::HashMap, time::Duration};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until},
};

/// Whoever has the thread on screen has seen the end of a turn by then, and no phone rings for it.
const GRACE: Duration = Duration::from_secs(3);
/// Android shows 50 notifications of an app at most.
const MAX_NOTICES: usize = 50;

pub(super) struct Watch<'a> {
    pub app: &'a Shared,
    pub session: &'a Session,
    pub port: &'a Port,
    pub number: u32,
    /// How often to look whether the device is still approved.
    pub renew: Duration,
}

impl Watch<'_> {
    /// Until the circuit ends.
    pub async fn run(
        &self,
        mut frames: mpsc::Receiver<ServerFrame>,
        mut events: mpsc::UnboundedReceiver<Event>,
    ) -> End {
        let mut unseen = Unseen::default();
        let mut renew = every(self.renew);
        let mut outcome = self.start(&mut unseen).await;
        while outcome.is_ok() {
            let due = unseen.due();
            outcome = tokio::select! {
                event = events.recv() => match event {
                    Some(Event::Closed(_) | Event::Failed(_)) | None => Err(End::Gone),
                    // It has nothing to ask.
                    Some(_) => Err(End::Garbled),
                },
                _ = renew.tick() => self.session.check().await.map(|_| ()),
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    let ripe = unseen.ripe(Instant::now());
                    ripe.into_iter().try_for_each(|notice| self.send(&WatchFrame::Told { notice }))
                }
                frame = frames.recv() => match frame {
                    // The hub drops a client that is still here only when it is revoked.
                    None => Err(End::Revoked),
                    Some(ServerFrame::Lagged) => self.start(&mut unseen).await,
                    Some(ServerFrame::Shell { change }) => match unseen.follow(&change) {
                        Some(thread_id) => self.send(&WatchFrame::Seen { thread_id }),
                        None => Ok(()),
                    },
                    Some(_) => Ok(()),
                },
            };
        }
        outcome.err().unwrap_or(End::Gone)
    }

    async fn start(&self, unseen: &mut Unseen) -> Result<(), End> {
        let at = now();
        let threads = self.app.store.threads(false).await.map_err(|error| {
            tracing::error!("could not read what needs the user: {error}");
            End::Failed
        })?;
        let notices = unseen.begin(&threads);
        self.send(&WatchFrame::Now { at, notices })
    }

    fn send(&self, frame: &WatchFrame) -> Result<(), End> {
        let waiting = |circuit: &rustycrew_peer::Circuit| circuit.waiting(Lane::Watch);
        if self.port.look(self.number, waiting).ok_or(End::Gone)? > LANE_ROOM {
            // It has not read for long. Connected again, it hears what is still true.
            return Err(End::Silent);
        }
        let bytes = serde_json::to_vec(frame).map_err(|error| {
            tracing::error!("could not encode a notice: {error}");
            End::Failed
        })?;
        self.port
            .act(|link| link.circuit(self.number)?.send(Lane::Watch, bytes))
            .map_err(|_| End::Gone)
    }
}

/// What this device was told and nobody has seen since, or will be told in a moment.
#[derive(Default)]
struct Unseen {
    /// Of every thread that is not archived.
    statuses: HashMap<ThreadId, ThreadStatus>,
    told: HashMap<ThreadId, Notice>,
    ripening: HashMap<ThreadId, (Instant, Notice)>,
}

impl Unseen {
    fn begin(&mut self, threads: &[Thread]) -> Vec<Notice> {
        let statuses = threads
            .iter()
            .map(|thread| (thread.id.clone(), thread.status));
        self.statuses = statuses.collect();
        self.ripening.clear();
        let mut notices: Vec<Notice> = threads.iter().filter_map(notice).collect();
        notices.sort_by_key(|notice| (!notice.news.waits(), Reverse(notice.at)));
        notices.truncate(MAX_NOTICES);
        let told = notices
            .iter()
            .map(|notice| (notice.thread_id.clone(), notice.clone()));
        self.told = told.collect();
        notices
    }

    /// Returns the thread whose notice is out of date.
    fn follow(&mut self, change: &ShellChange) -> Option<ThreadId> {
        let thread = match change {
            ShellChange::Thread { thread } => thread,
            ShellChange::ThreadRemoved { id } => {
                self.statuses.remove(id);
                return self.forget(id);
            }
            _ => return None,
        };
        let before = self.statuses.insert(thread.id.clone(), thread.status);
        let now = notice(thread);
        if let Some(notice) = &now
            && News::of(before, thread).is_some()
        {
            let ripe = Instant::now() + GRACE;
            self.ripening
                .insert(thread.id.clone(), (ripe, notice.clone()));
            return None;
        }
        // A title may change without that being news.
        let since = now.map(|notice| (notice.news, notice.at));
        let waits = |notice: &Notice| Some((notice.news, notice.at)) == since;
        let is_true = self.told.get(&thread.id).is_some_and(waits)
            || self
                .ripening
                .get(&thread.id)
                .is_some_and(|(_, notice)| waits(notice));
        if is_true {
            None
        } else {
            self.forget(&thread.id)
        }
    }

    fn forget(&mut self, id: &ThreadId) -> Option<ThreadId> {
        self.ripening.remove(id);
        self.told.remove(id).map(|notice| notice.thread_id)
    }

    fn due(&self) -> Option<Instant> {
        self.ripening.values().map(|(ripe, _)| *ripe).min()
    }

    /// What nobody has seen in time, the oldest first.
    fn ripe(&mut self, now: Instant) -> Vec<Notice> {
        let ripe = self.ripening.extract_if(|_, (ripe, _)| *ripe <= now);
        let mut notices: Vec<Notice> = ripe.map(|(_, (_, notice))| notice).collect();
        notices.sort_by_key(|notice| notice.at);
        for notice in &notices {
            self.told.insert(notice.thread_id.clone(), notice.clone());
        }
        notices
    }
}

fn notice(thread: &Thread) -> Option<Notice> {
    News::unseen(thread).map(|(news, at)| Notice {
        thread_id: thread.id.clone(),
        title: thread.title.clone(),
        news,
        at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Settings, Workspace, WorkspaceKind};

    fn thread(id: &str, status: ThreadStatus) -> Thread {
        let workspace = Workspace {
            kind: WorkspaceKind::Local,
            path: "/srv".into(),
            branch: None,
            base_branch: None,
            borrowed: false,
        };
        let config = Settings::default().default_config;
        let mut thread = Thread::new(id.into(), "p".into(), "é", config, workspace, 0);
        thread.status = status;
        thread
    }

    fn changed(thread: &Thread) -> ShellChange {
        ShellChange::Thread {
            thread: thread.clone(),
        }
    }

    fn later() -> Instant {
        Instant::now() + GRACE + Duration::from_millis(1)
    }

    #[test]
    fn news_is_told_once_nobody_has_looked_at_it() {
        let mut unseen = Unseen::default();
        let mut t = thread("t", ThreadStatus::Running);
        assert_eq!(unseen.begin(std::slice::from_ref(&t)), []);
        assert_eq!(unseen.due(), None);
        t.status = ThreadStatus::Idle;
        t.last_turn_ended_at = Some(5);
        assert_eq!(unseen.follow(&changed(&t)), None);
        assert_eq!(unseen.ripe(Instant::now()), [], "too early");
        // A change of something else keeps it.
        t.title = "new".into();
        assert_eq!(unseen.follow(&changed(&t)), None);
        let told = unseen.ripe(later());
        assert_eq!((told[0].news, told[0].at), (News::Finished, 5));
        assert_eq!(unseen.due(), None);
        t.last_visited_at = Some(6);
        assert_eq!(unseen.follow(&changed(&t)), Some("t".into()));
        assert_eq!(unseen.follow(&changed(&t)), None, "said once");
    }

    #[test]
    fn what_somebody_sees_at_once_is_never_told() {
        let mut unseen = Unseen::default();
        let mut t = thread("t", ThreadStatus::Running);
        unseen.begin(std::slice::from_ref(&t));
        t.status = ThreadStatus::NeedsApproval;
        t.waiting_since = Some(5);
        unseen.follow(&changed(&t));
        assert!(unseen.due().is_some());
        t.last_visited_at = Some(5);
        assert_eq!(unseen.follow(&changed(&t)), None);
        assert_eq!(unseen.ripe(later()), []);
    }

    #[test]
    fn an_answer_or_a_removal_takes_the_notice_back() {
        let mut unseen = Unseen::default();
        let mut t = thread("t", ThreadStatus::NeedsAnswer);
        t.waiting_since = Some(5);
        let mut old = thread("old", ThreadStatus::Failed);
        old.last_turn_ended_at = Some(9);
        let first = unseen.begin(&[old, t.clone()]);
        let order: Vec<_> = first.iter().map(|notice| notice.news).collect();
        assert_eq!(order, [News::Question, News::Failed], "what waits first");
        t.status = ThreadStatus::Running;
        assert_eq!(unseen.follow(&changed(&t)), Some("t".into()));
        // The next question is another one.
        t.status = ThreadStatus::NeedsAnswer;
        t.waiting_since = Some(7);
        unseen.follow(&changed(&t));
        assert_eq!(unseen.ripe(later())[0].at, 7);
        let removed = |id: &str| ShellChange::ThreadRemoved { id: id.into() };
        assert_eq!(unseen.follow(&removed("t")), Some("t".into()));
        assert_eq!(unseen.follow(&removed("old")), Some("old".into()));
        assert_eq!(unseen.follow(&removed("other")), None);
    }

    #[test]
    fn marking_as_unread_is_no_news_and_the_first_list_is_bounded() {
        let mut unseen = Unseen::default();
        let mut t = thread("t", ThreadStatus::Idle);
        t.last_turn_ended_at = Some(5);
        t.last_visited_at = Some(6);
        unseen.begin(std::slice::from_ref(&t));
        t.last_visited_at = Some(4);
        assert_eq!(unseen.follow(&changed(&t)), None);
        assert_eq!(unseen.due(), None);
        let many: Vec<_> = (0..=MAX_NOTICES)
            .map(|n| {
                let mut thread = thread(&n.to_string(), ThreadStatus::Idle);
                thread.last_turn_ended_at = Some(n as i64);
                thread
            })
            .collect();
        let first = unseen.begin(&many);
        assert_eq!(first.len(), MAX_NOTICES);
        assert_eq!(first.last().unwrap().at, 1, "the oldest is left out");
    }
}

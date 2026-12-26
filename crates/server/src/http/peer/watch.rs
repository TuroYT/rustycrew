//! A device that only wants to be told what needs the user: the `watch` stream.
//!
//! It gets no `Hello` and no change of the shell, so that a phone in a pocket receives a few
//! hundred bytes for each notice and nothing else.

use super::{
    super::calls::{End, every},
    asked,
    port::{LANE_ROOM, Port},
};
use crate::{Shared, auth::Session, util::now};
use rustycrew_peer::{Event, Lane};
use rustycrew_proto::{
    Access, News, Notice, Request, RequestId, ServerFrame, ShellChange, Thread, ThreadId,
    ThreadStatus, WatchFrame,
};
use std::{cmp::Reverse, collections::HashMap, fmt::Display, time::Duration};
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
    /// A device that may only watch is not told what it could answer.
    pub access: Access,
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
                _ = renew.tick() => self.look_again().await,
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    let ripe = unseen.ripe(Instant::now());
                    ripe.into_iter().try_for_each(|notice| self.send(&WatchFrame::Told { notice }))
                }
                frame = frames.recv() => match frame {
                    // The hub drops a client that is still here only when it is revoked.
                    None => Err(End::Revoked),
                    Some(ServerFrame::Lagged) => self.start(&mut unseen).await,
                    Some(ServerFrame::Shell { change }) => self.follow(&mut unseen, &change).await,
                    Some(_) => Ok(()),
                },
            };
        }
        outcome.err().unwrap_or(End::Gone)
    }

    /// Whether the device is still approved, for what it was let in for.
    async fn look_again(&self) -> Result<(), End> {
        let device = self.session.check().await?;
        if device.access == self.access {
            Ok(())
        } else {
            Err(End::Changed)
        }
    }

    async fn start(&self, unseen: &mut Unseen) -> Result<(), End> {
        let at = now();
        let threads = self.app.store.threads(false).await;
        let mut states = Vec::new();
        for thread in threads.map_err(failed)? {
            states.push(self.state(&thread).await?);
        }
        let notices = unseen.begin(states);
        self.send(&WatchFrame::Now { at, notices })
    }

    async fn follow(&self, unseen: &mut Unseen, change: &ShellChange) -> Result<(), End> {
        let gone = match change {
            ShellChange::Thread { thread } => unseen.follow(self.state(thread).await?),
            ShellChange::ThreadRemoved { id } => unseen.remove(id),
            _ => return Ok(()),
        };
        gone.into_iter().try_for_each(|(thread_id, request)| {
            self.send(&WatchFrame::Seen { thread_id, request })
        })
    }

    async fn state(&self, thread: &Thread) -> Result<State, End> {
        let requests = if thread.status.needs_user() {
            let requests = self.app.store.requests(&thread.id).await;
            requests.map_err(failed)?
        } else {
            Vec::new()
        };
        Ok(State::of(thread, &requests, self.access))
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

fn failed(error: impl Display) -> End {
    tracing::error!("could not read what needs the user: {error}");
    End::Failed
}

/// What there is to say of a thread now.
struct State {
    thread: Thread,
    /// Open now, seen or not.
    requests: Vec<RequestId>,
    notices: Vec<Notice>,
}

impl State {
    fn of(thread: &Thread, requests: &[Request], access: Access) -> Self {
        let mut notices = Notice::of(thread, requests);
        if access == Access::Full {
            for notice in &mut notices {
                let asked = requests
                    .iter()
                    .find(|request| Some(&request.id) == notice.request.as_ref());
                notice.command =
                    asked.and_then(|request| asked::command(request, &thread.workspace.path));
            }
        }
        Self {
            thread: thread.clone(),
            requests: requests.iter().map(|request| request.id.clone()).collect(),
            notices,
        }
    }
}

/// One notification of the phone.
type Key = (ThreadId, Option<RequestId>);

fn key(notice: &Notice) -> Key {
    (notice.thread_id.clone(), notice.request.clone())
}

struct Known {
    status: ThreadStatus,
    requests: Vec<RequestId>,
}

/// What this device was told and nobody has seen since, or will be told in a moment.
#[derive(Default)]
struct Unseen {
    /// Every thread that is not archived.
    threads: HashMap<ThreadId, Known>,
    told: HashMap<Key, Notice>,
    ripening: HashMap<Key, (Instant, Notice)>,
}

impl Unseen {
    fn begin(&mut self, states: Vec<State>) -> Vec<Notice> {
        self.threads.clear();
        self.ripening.clear();
        let mut notices = Vec::new();
        for state in states {
            notices.extend(state.notices);
            let known = Known {
                status: state.thread.status,
                requests: state.requests,
            };
            self.threads.insert(state.thread.id, known);
        }
        notices.sort_by_key(|notice| (!notice.news.waits(), Reverse(notice.at)));
        notices.truncate(MAX_NOTICES);
        let told = notices.iter().map(|notice| (key(notice), notice.clone()));
        self.told = told.collect();
        notices
    }

    /// Returns what was told and is out of date.
    fn follow(&mut self, state: State) -> Vec<Key> {
        let State {
            thread,
            requests,
            notices,
        } = state;
        let known = Known {
            status: thread.status,
            requests,
        };
        let before = self.threads.insert(thread.id.clone(), known);
        // A title may change without that being news.
        let is_true = |old: &Notice| {
            let same = |now: &Notice| (now.news, now.at) == (old.news, old.at);
            notices.iter().any(|now| key(now) == key(old) && same(now))
        };
        let gone = self.forget(&thread.id, |notice| !is_true(notice));
        let has_ended = News::of(before.as_ref().map(|known| known.status), &thread).is_some();
        let ripe = Instant::now() + GRACE;
        for notice in notices {
            // Marked as unread, an old request is no news.
            let is_news = match &notice.request {
                Some(request) => before
                    .as_ref()
                    .is_none_or(|known| !known.requests.contains(request)),
                None => has_ended,
            };
            if is_news {
                self.ripening.insert(key(&notice), (ripe, notice));
            }
        }
        gone
    }

    fn remove(&mut self, id: &ThreadId) -> Vec<Key> {
        self.threads.remove(id);
        self.forget(id, |_| true)
    }

    fn forget(&mut self, id: &ThreadId, is_old: impl Fn(&Notice) -> bool) -> Vec<Key> {
        self.ripening
            .retain(|(thread, _), (_, notice)| thread != id || !is_old(notice));
        let gone = self
            .told
            .extract_if(|(thread, _), notice| thread == id && is_old(notice));
        gone.map(|(key, _)| key).collect()
    }

    fn due(&self) -> Option<Instant> {
        self.ripening.values().map(|(ripe, _)| *ripe).min()
    }

    /// What nobody has seen in time, the oldest first.
    fn ripe(&mut self, now: Instant) -> Vec<Notice> {
        let ripe = self.ripening.extract_if(|_, (ripe, _)| *ripe <= now);
        let mut notices: Vec<Notice> = ripe.map(|(_, (_, notice))| notice).collect();
        notices.sort_by_key(|notice| notice.at);
        let told = notices.iter().map(|notice| (key(notice), notice.clone()));
        self.told.extend(told);
        notices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{RequestBody, Settings, ToolKind, Workspace, WorkspaceKind};
    use serde_json::json;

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

    fn request(id: &str, at: i64) -> Request {
        Request {
            id: id.into(),
            thread_id: "t".into(),
            turn_id: "u".into(),
            item_id: None,
            created_at: at,
            body: RequestBody::Approval {
                tool: "Bash".into(),
                kind: ToolKind::Command,
                title: "ls".into(),
                reason: None,
                input: json!({ "command": "ls", "cwd": "/srv" }),
                changes: Vec::new(),
                can_allow_session: false,
                can_allow_project: false,
            },
        }
    }

    fn state(thread: &Thread, requests: &[Request]) -> State {
        State::of(thread, requests, Access::Full)
    }

    fn later() -> Instant {
        Instant::now() + GRACE + Duration::from_millis(1)
    }

    fn of(request: &str) -> Key {
        ("t".into(), Some(request.into()))
    }

    #[test]
    fn news_is_told_once_nobody_has_looked_at_it() {
        let mut unseen = Unseen::default();
        let mut t = thread("t", ThreadStatus::Running);
        assert_eq!(unseen.begin(vec![state(&t, &[])]), []);
        assert_eq!(unseen.due(), None);
        t.status = ThreadStatus::Idle;
        t.last_turn_ended_at = Some(5);
        assert_eq!(unseen.follow(state(&t, &[])), []);
        assert_eq!(unseen.ripe(Instant::now()), [], "too early");
        // A change of something else keeps it.
        t.title = "new".into();
        assert_eq!(unseen.follow(state(&t, &[])), []);
        let told = unseen.ripe(later());
        assert_eq!((told[0].news, told[0].at), (News::Finished, 5));
        assert_eq!(unseen.due(), None);
        t.last_visited_at = Some(6);
        assert_eq!(unseen.follow(state(&t, &[])), [("t".into(), None)]);
        assert_eq!(unseen.follow(state(&t, &[])), [], "said once");
    }

    #[test]
    fn what_somebody_sees_at_once_is_never_told() {
        let mut unseen = Unseen::default();
        let mut t = thread("t", ThreadStatus::Running);
        unseen.begin(vec![state(&t, &[])]);
        t.status = ThreadStatus::NeedsApproval;
        let asked = [request("a", 5)];
        unseen.follow(state(&t, &asked));
        assert!(unseen.due().is_some());
        t.last_visited_at = Some(5);
        assert_eq!(unseen.follow(state(&t, &asked)), []);
        assert_eq!(unseen.ripe(later()), []);
        // Marked as unread, it is still no news.
        t.last_visited_at = None;
        assert_eq!(unseen.follow(state(&t, &asked)), []);
        assert_eq!(unseen.due(), None);
    }

    #[test]
    fn two_requests_at_once_are_told_and_taken_back_one_by_one() {
        let mut unseen = Unseen::default();
        let mut t = thread("t", ThreadStatus::Running);
        unseen.begin(vec![state(&t, &[])]);
        t.status = ThreadStatus::NeedsApproval;
        let (a, b) = (request("a", 5), request("b", 7));
        unseen.follow(state(&t, std::slice::from_ref(&a)));
        assert_eq!(key(&unseen.ripe(later())[0]), of("a"));
        assert_eq!(unseen.follow(state(&t, &[a, b.clone()])), []);
        let second = unseen.ripe(later());
        assert_eq!(second.len(), 1);
        assert_eq!((key(&second[0]), second[0].at), (of("b"), 7));
        assert_eq!(unseen.follow(state(&t, &[b])), [of("a")]);
        t.status = ThreadStatus::Running;
        assert_eq!(unseen.follow(state(&t, &[])), [of("b")]);
        assert_eq!(unseen.due(), None);
    }

    #[test]
    fn what_waits_comes_first_and_goes_with_its_thread() {
        let mut unseen = Unseen::default();
        let t = thread("t", ThreadStatus::NeedsApproval);
        let mut old = thread("old", ThreadStatus::Failed);
        old.last_turn_ended_at = Some(9);
        let first = unseen.begin(vec![state(&old, &[]), state(&t, &[request("a", 5)])]);
        let order: Vec<_> = first.iter().map(|notice| notice.news).collect();
        assert_eq!(order, [News::Approval, News::Failed]);
        assert_eq!(unseen.remove(&"t".into()), [of("a")]);
        assert_eq!(unseen.remove(&"old".into()), [("old".into(), None)]);
        assert_eq!(unseen.remove(&"other".into()), []);
    }

    #[test]
    fn only_a_device_that_may_answer_gets_the_command() {
        let t = thread("t", ThreadStatus::NeedsApproval);
        for (access, has_command) in [(Access::Full, true), (Access::ReadOnly, false)] {
            let state = State::of(&t, &[request("a", 5)], access);
            assert_eq!(state.notices[0].command.is_some(), has_command);
        }
    }

    #[test]
    fn marking_as_unread_is_no_news_and_the_first_list_is_bounded() {
        let mut unseen = Unseen::default();
        let mut t = thread("t", ThreadStatus::Idle);
        t.last_turn_ended_at = Some(5);
        t.last_visited_at = Some(6);
        unseen.begin(vec![state(&t, &[])]);
        t.last_visited_at = Some(4);
        assert_eq!(unseen.follow(state(&t, &[])), []);
        assert_eq!(unseen.due(), None);
        let many = (0..=MAX_NOTICES).map(|n| {
            let mut thread = thread(&n.to_string(), ThreadStatus::Idle);
            thread.last_turn_ended_at = Some(n as i64);
            state(&thread, &[])
        });
        let first = unseen.begin(many.collect());
        assert_eq!(first.len(), MAX_NOTICES);
        assert_eq!(first.last().unwrap().at, 1, "the oldest is left out");
    }
}

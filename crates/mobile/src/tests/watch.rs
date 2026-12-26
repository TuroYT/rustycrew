//! The watch, against the server that people run and a machine that misbehaves.

use super::{
    connect::{Hub, sign_in},
    machine::{CODE, Machine as Fake},
    phone::Phone,
    server::Desk,
};
use crate::*;
use rustycrew_proto::{
    Access, Project, Settings, ShellChange, Thread, ThreadStatus, Workspace, WorkspaceKind,
};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::mpsc,
    time::{Instant, timeout},
};

const SOON: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq)]
enum Said {
    Tell(PhoneNotice),
    Seen(String),
    Keep(Vec<String>),
    Changed(Vec<Watched>),
}

struct Recorder(mpsc::UnboundedSender<Said>);

impl Watcher for Recorder {
    fn tell(&self, notice: PhoneNotice) {
        let _ = self.0.send(Said::Tell(notice));
    }
    fn seen(&self, _: String, thread: String) {
        let _ = self.0.send(Said::Seen(thread));
    }
    fn keep(&self, _: String, threads: Vec<String>) {
        let _ = self.0.send(Said::Keep(threads));
    }
    fn changed(&self, machines: Vec<Watched>) {
        let _ = self.0.send(Said::Changed(machines));
    }
}

struct Notices {
    watch: Watch,
    said: mpsc::UnboundedReceiver<Said>,
}

impl Notices {
    async fn of(phone: &Phone) -> Self {
        let (sender, said) = mpsc::unbounded_channel();
        let watch = phone.core.watch(Arc::new(Recorder(sender))).await.unwrap();
        Self { watch, said }
    }

    async fn any(&mut self) -> Said {
        let said = timeout(SOON, self.said.recv()).await;
        said.expect("nothing was said").unwrap()
    }

    /// What is said next about threads.
    async fn next(&mut self) -> Said {
        loop {
            match self.any().await {
                Said::Changed(_) => {}
                said => return said,
            }
        }
    }

    /// The first time that every machine is in a state that fits.
    async fn all(&mut self, fits: impl Fn(&Watched) -> bool) -> Vec<Watched> {
        loop {
            if let Said::Changed(machines) = self.any().await
                && machines.iter().all(&fits)
            {
                return machines;
            }
        }
    }
}

fn threads(ids: &[&str]) -> Said {
    Said::Keep(ids.iter().map(|&id| id.to_owned()).collect())
}

impl Desk {
    async fn thread(&self, id: &str) -> Thread {
        let project = Project {
            id: "p".into(),
            name: "Shop".into(),
            path: "/shop".into(),
            is_git: false,
            default_branch: None,
            missing: false,
            position: 0,
            pinned: false,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            scratch: false,
            actions: Vec::new(),
        };
        self.app.store.project_save(&project).await.unwrap();
        let workspace = Workspace {
            kind: WorkspaceKind::Local,
            path: "/shop".into(),
            branch: None,
            base_branch: None,
            borrowed: false,
        };
        let config = Settings::default().default_config;
        let mut thread = Thread::new(id.into(), "p".into(), "Été", config, workspace, 0);
        thread.status = ThreadStatus::Running;
        self.save(&thread).await;
        thread
    }

    async fn save(&self, thread: &Thread) {
        self.app.store.thread_save(thread).await.unwrap();
        let thread = thread.clone();
        self.app.hub.shell(ShellChange::Thread { thread });
    }
}

fn wants(thread: &mut Thread, at: i64) {
    thread.status = ThreadStatus::NeedsApproval;
    thread.waiting_since = Some(at);
}

fn ends(thread: &mut Thread, at: i64) {
    thread.status = ThreadStatus::Idle;
    thread.last_turn_ended_at = Some(at);
}

fn is_told(said: Said, thread: &str, kind: NoticeKind) {
    let Said::Tell(notice) = said else {
        panic!("{said:?}")
    };
    assert_eq!((notice.thread.as_str(), notice.kind), (thread, kind));
    assert_eq!(notice.title, "Été");
    assert_eq!(notice.machine_name, "bureau été");
}

#[tokio::test]
async fn what_happens_reaches_two_phones_and_is_taken_back_on_both() {
    let desk = Desk::start().await;
    let mut old = desk.thread("old").await;
    ends(&mut old, 1);
    desk.save(&old).await;
    let mut thread = desk.thread("t").await;
    let mut phones = Vec::new();
    // One of them may only watch.
    for access in [Access::Full, Access::ReadOnly] {
        let phone = Phone::new();
        phone
            .core
            .pair(desk.code(access).await, false)
            .await
            .unwrap();
        let mut notices = Notices::of(&phone).await;
        let machines = notices.all(|m| m.state == WatchState::Watching).await;
        assert_eq!(machines.len(), 1);
        // What ended long before this was turned on is no news.
        assert_eq!(notices.next().await, threads(&["old"]));
        phones.push((phone, notices));
    }
    wants(&mut thread, 5);
    desk.save(&thread).await;
    for (_, notices) in &mut phones {
        is_told(notices.next().await, "t", NoticeKind::Approval);
    }
    thread.last_visited_at = Some(6);
    desk.save(&thread).await;
    for (_, notices) in &mut phones {
        assert_eq!(notices.next().await, Said::Seen("t".into()));
    }
}

#[tokio::test]
async fn a_phone_that_was_away_hears_what_it_missed_once() {
    let desk = Desk::start().await;
    let (mut done, mut waits) = (desk.thread("done").await, desk.thread("waits").await);
    let phone = Phone::new();
    let link = desk.code(Access::Full).await;
    phone.core.pair(link, false).await.unwrap();
    let mut notices = Notices::of(&phone).await;
    assert_eq!(notices.next().await, threads(&[]));
    let known = async || phone.core.machines_told_until().await;
    super::machine::until("the phone notes the time", async || known().await > 0).await;
    let start = known().await;
    drop(notices);

    ends(&mut done, start + 10);
    desk.save(&done).await;
    wants(&mut waits, start + 5);
    desk.save(&waits).await;
    let mut notices = Notices::of(&phone).await;
    assert_eq!(notices.next().await, threads(&["waits", "done"]));
    is_told(notices.next().await, "done", NoticeKind::Finished);
    is_told(notices.next().await, "waits", NoticeKind::Approval);
    super::machine::until("the end is confirmed", async || known().await == start + 10).await;
    drop(notices);

    // As after a restart of the phone: what waits is said again, what ended is not.
    let mut notices = Notices::of(&phone).await;
    assert_eq!(notices.next().await, threads(&["waits", "done"]));
    is_told(notices.next().await, "waits", NoticeKind::Approval);
    done.last_visited_at = Some(start + 11);
    desk.save(&done).await;
    assert_eq!(notices.next().await, Said::Seen("done".into()));
}

#[tokio::test]
async fn the_watch_follows_the_list_and_ends_with_the_approval() {
    let desk = Desk::start().await;
    let phone = Phone::new();
    let mut notices = Notices::of(&phone).await;
    assert_eq!(notices.any().await, Said::Changed(Vec::new()));
    let link = desk.code(Access::Full).await;
    let machine = phone.core.pair(link, false).await.unwrap();
    let watching = |m: &Watched| m.state == WatchState::Watching;
    assert_eq!(notices.all(watching).await.len(), 1);
    notices.watch.check().await;

    let device = desk.app.store.devices().await.unwrap().remove(0);
    rustycrew_server::auth::Auth::revoke(&desk.app, &device.id)
        .await
        .unwrap();
    let ended = |m: &Watched| matches!(&m.state, WatchState::Ended { problem } if problem.contains("no longer approved"));
    assert_eq!(notices.all(ended).await.len(), 1);
    notices.watch.check().await;
    // Another code, another key: watched again.
    let link = desk.code(Access::Full).await;
    phone.core.pair(link, true).await.unwrap();
    assert_eq!(notices.all(watching).await.len(), 1);
    phone.core.forget(machine.id).await.unwrap();
    assert!(notices.all(|_| false).await.is_empty());
}

#[tokio::test]
async fn a_machine_that_is_away_is_named_and_found_again_when_the_phone_asks() {
    let desk = Fake::start().await;
    let phone = Phone::new();
    phone.pair(&desk.address, CODE).await.unwrap();
    let mut notices = Notices::of(&phone).await;
    // It answers a watch with its whole state, as a version before the stream did.
    let old = |m: &Watched| matches!(&m.state, WatchState::Waiting { problem } if problem.contains("too old"));
    notices.all(old).await;
    let stopped = desk.stop().await;
    notices.watch.check().await;
    let gone = |m: &Watched| matches!(&m.state, WatchState::Waiting { problem } if problem.contains("does not answer"));
    notices.all(gone).await;
    // Every failure doubles the wait, and a question ends it.
    let _desk = stopped.start().await;
    let start = Instant::now();
    notices.watch.check().await;
    notices.all(old).await;
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn one_line_to_connect_carries_every_machine_and_ends_with_the_last() {
    let mut hub = Hub::start().await;
    let phone = Phone::new();
    sign_in(&phone, &hub, "ada").await.unwrap();
    let (mut desks, mut known, mut ids) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..2 {
        let desk = Desk::start().await;
        hub.link(&desk, &hub.owner).await;
        let list = phone.core.connect_machines(String::new()).await.unwrap();
        let mut listed = list.machines.into_iter().map(|machine| machine.id);
        let id = listed.find(|id| !known.contains(id)).unwrap();
        let code = desk.code(Access::Full).await.code;
        let link = read_pairing_link(&format!("{}/m/{id}/#pair={code}", hub.origin)).unwrap();
        // It listens on its own only, so there is no way but Connect.
        ids.push(phone.core.pair(link, false).await.unwrap().id);
        known.push(id);
        desks.push(desk);
    }

    let mut notices = Notices::of(&phone).await;
    let watching = |machine: &Watched| machine.state == WatchState::Watching;
    assert_eq!(notices.all(watching).await.len(), 2);
    assert_eq!(notices.watch.sharing().await, 2);
    for (desk, name) in desks.iter().zip(["a", "b"]) {
        let mut thread = desk.thread(name).await;
        wants(&mut thread, 5);
        desk.save(&thread).await;
        let said = loop {
            match notices.next().await {
                Said::Keep(_) => {}
                said => break said,
            }
        };
        is_told(said, name, NoticeKind::Approval);
    }

    hub.stop().await;
    let gone = notices.all(|machine| matches!(machine.state, WatchState::Waiting { .. }));
    assert_eq!(gone.await.len(), 2);
    hub.start_again().await;
    notices.watch.check().await;
    notices.all(watching).await;
    assert_eq!(notices.watch.sharing().await, 2);

    for (id, left) in ids.into_iter().zip([1, 0]) {
        phone.core.forget(id).await.unwrap();
        while notices.all(|_| true).await.len() != left {}
        assert_eq!(notices.watch.sharing().await, left);
    }
}

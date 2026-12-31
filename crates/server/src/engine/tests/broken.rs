//! A store that takes nothing for a while, e.g. because the disk is full, and agents that do
//! not start again. No turn may stay open because of either.

use super::*;
use crate::hub::ClientId;
use rustycrew_store::NativeSession;
use tokio::sync::mpsc::Receiver;

const EVERY: [&str; 3] = ["INSERT", "UPDATE", "DELETE"];
const TABLES: [&str; 5] = ["turns", "items", "threads", "requests", "queue"];

fn quick() -> Timing {
    Timing {
        stop_grace: Duration::from_millis(200),
        ..Timing::default()
    }
}

/// Someone who watches a thread, and what they were told last.
struct Watcher {
    _client: ClientId,
    frames: Receiver<ServerFrame>,
    thread: Option<Thread>,
    turn: Option<Turn>,
}

impl Watcher {
    /// Reads until the thread rests and its last turn has ended.
    async fn sees_the_end(&mut self) -> (Thread, Turn) {
        let read = async {
            loop {
                match self.frames.recv().await.expect("still connected") {
                    ServerFrame::Shell {
                        change: ShellChange::Thread { thread },
                    } => self.thread = Some(thread),
                    ServerFrame::Thread {
                        change: ThreadChange::Turn { turn },
                        ..
                    } => self.turn = Some(turn),
                    _ => continue,
                }
                if let (Some(thread), Some(turn)) = (&self.thread, &self.turn)
                    && !thread.status.is_busy()
                    && turn.ended_at.is_some()
                {
                    return (thread.clone(), turn.clone());
                }
            }
        };
        tokio::time::timeout(PATIENCE, read).await.expect("the end")
    }
}

impl World {
    fn database(&self) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open(self.app.config.database()).unwrap();
        conn.busy_timeout(PATIENCE).unwrap();
        conn
    }

    /// From now on, these changes of a table fail.
    fn refuse(&self, table: &str, changes: &[&str]) {
        for change in changes {
            let sql = format!(
                "CREATE TRIGGER refuse_{table}_{change} BEFORE {change} ON {table} \
                 BEGIN SELECT RAISE(ABORT, 'the disk is full'); END"
            );
            self.database().execute_batch(&sql).unwrap();
        }
    }

    /// Everything works again.
    fn accept(&self) {
        let conn = self.database();
        let mut names = conn
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type = 'trigger' AND name LIKE 'refuse_%'",
            )
            .unwrap();
        let names: Vec<String> = names
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for name in names {
            conn.execute_batch(&format!("DROP TRIGGER {name}")).unwrap();
        }
    }

    async fn watch(&self, id: &ThreadId) -> Watcher {
        let (client, frames) = self.app.hub.connect();
        self.app.hub.gate(id).await.subscribe(client);
        Watcher {
            _client: client,
            frames,
            thread: None,
            turn: None,
        }
    }

    /// Changes the thread behind the back of its actor's rules.
    async fn meddle(&self, id: &ThreadId, change: fn(&mut Actor)) {
        let done = self.app.engine.ask(&self.app, id, move |actor| {
            Box::pin(async move {
                change(actor);
                Ok(())
            })
        });
        done.await.unwrap();
    }

    async fn hanging(&self) -> ThreadId {
        let id = self.start("hang").await;
        self.until(&id, |view| view.thread.status == ThreadStatus::Running)
            .await;
        id
    }

    async fn session(&self, id: &ThreadId) -> Option<NativeSession> {
        self.app.store.session(id).await.unwrap()
    }

    fn resume_fails(&self, how: Option<&str>) -> impl FnOnce(&mut Settings) + use<> {
        let how = how.map(str::to_owned);
        move |settings| {
            let agent = settings.agents.get_mut(&"fake".into()).unwrap();
            agent.env.remove("RUSTYCREW_FAKE_RESUME");
            if let Some(how) = how {
                agent.env.insert("RUSTYCREW_FAKE_RESUME".into(), how);
            }
        }
    }
}

fn queued(view: &ThreadView) -> Vec<&str> {
    view.queue.iter().map(|message| &*message.text).collect()
}

#[tokio::test]
async fn a_turn_ends_although_its_usage_cannot_be_recorded() {
    for table in ["usage", "recorded"] {
        let world = World::new().await;
        world.refuse(table, &EVERY);
        let id = world.start("hello").await;
        let view = world.settled(&id).await;
        assert_eq!(statuses(&view), [TurnStatus::Completed], "{table}");
        assert!(view.turns[0].usage.is_some());
        world.accept();
        let view = world.turn(&id, "hello").await;
        assert_eq!(statuses(&view), [TurnStatus::Completed; 2]);
    }
}

#[tokio::test]
async fn a_turn_ends_for_everyone_while_the_store_fails_and_is_written_later() {
    for refused in TABLES
        .map(|table| vec![table])
        .into_iter()
        .chain([TABLES.to_vec()])
    {
        let world = World::with(quick()).await;
        let id = world.hanging().await;
        world.send(&id, "later").await;
        let steer = world.deliver(&id, "unread", Delivery::Steer).await;
        steer.unwrap();
        let mut watcher = world.watch(&id).await;
        for table in &refused {
            world.refuse(table, &EVERY);
        }
        // Stop itself works too.
        world.interrupt(&id).await;
        let (thread, turn) = watcher.sees_the_end().await;
        assert_eq!(thread.status, ThreadStatus::Idle, "{refused:?}");
        assert!(thread.queue_paused);
        assert_eq!(turn.status, TurnStatus::Interrupted);
        world.accept();
        let view = world.settled(&id).await;
        assert_eq!(statuses(&view), [TurnStatus::Interrupted], "{refused:?}");
        let view = world.until(&id, |view| view.queue.len() == 2).await;
        assert_eq!(queued(&view), ["unread", "later"], "{refused:?}");
        assert!(view.thread.queue_paused);
        let view = world.turn(&id, "history").await;
        assert_eq!(view.turns[1].status, TurnStatus::Completed);
        assert_eq!(queued(&view), ["unread", "later"]);
    }
}

#[tokio::test]
async fn an_open_request_goes_with_its_turn_although_it_cannot_be_deleted() {
    let world = World::new().await;
    let id = world.start_in(PermissionMode::Supervised, "edit").await;
    world.request(&id).await;
    let mut watcher = world.watch(&id).await;
    world.refuse("requests", &EVERY);
    world.interrupt(&id).await;
    let (thread, _) = watcher.sees_the_end().await;
    assert_eq!(thread.status, ThreadStatus::Idle);
    world.accept();
    world.until(&id, |view| view.requests.is_empty()).await;
    world.settled(&id).await;
}

/// The store never recovers before the server stops.
#[tokio::test]
async fn a_message_nobody_read_survives_a_stop_while_the_store_fails() {
    let mut world = World::with(quick()).await;
    let id = world.hanging().await;
    let steer = world.deliver(&id, "unread", Delivery::Steer).await;
    steer.unwrap();
    for table in TABLES {
        world.refuse(table, &EVERY);
    }
    let mut watcher = world.watch(&id).await;
    world.interrupt(&id).await;
    watcher.sees_the_end().await;
    world.app.engine.shutdown(&world.app).await;
    world.accept();
    world.app = open_app(world.dir.path().join("data"), quick());
    Engine::start(&world.app).await.unwrap();
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
    assert_eq!(queued(&view), ["unread"]);
}

#[tokio::test]
async fn a_message_that_cannot_be_saved_leaves_the_thread_usable() {
    for table in ["turns", "items"] {
        let world = World::new().await;
        let id = world.start("hello").await;
        world.settled(&id).await;
        world.refuse(table, &["INSERT"]);
        let sent = world.deliver(&id, "refused", Delivery::Queue).await;
        assert!(is_refused(sent, ErrorCode::Internal), "{table}");
        let view = world.view(&id).await;
        assert_eq!(view.thread.status, ThreadStatus::Idle);
        world.accept();
        let view = world.turn(&id, "history").await;
        assert_eq!(view.thread.status, ThreadStatus::Idle);
        assert_eq!(view.turns.last().unwrap().status, TurnStatus::Completed);
        let wrote: Vec<_> = wrote(&view).into_iter().map(|(text, _)| text).collect();
        assert_eq!(wrote, ["hello", "history"], "{table}");
    }
}

#[tokio::test]
async fn a_queued_message_is_answered_once_although_the_queue_cannot_be_saved() {
    let world = World::new().await;
    let id = world.start("endless").await;
    world.until(&id, |view| !said(view).is_empty()).await;
    world.send(&id, "status").await;
    world.refuse("queue", &["DELETE"]);
    std::fs::write(world.dir.path().join("fake/enough"), "").unwrap();
    let answered =
        |view: &ThreadView| view.turns.len() == 2 && view.turns[1].status == TurnStatus::Completed;
    let view = world.until(&id, answered).await;
    assert_eq!(queued(&view), ["status"], "not written yet");
    world.accept();
    world.until(&id, |view| view.queue.is_empty()).await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Completed; 2]);
}

#[tokio::test]
async fn stop_repairs_a_thread_that_works_without_a_turn() {
    // Only the actor believes it, only the store does, or both.
    for (here, stored) in [(true, false), (false, true), (true, true)] {
        let world = World::new().await;
        let id = world.start("hello").await;
        let mut turn = world.settled(&id).await.turns.remove(0);
        if stored {
            (turn.status, turn.ended_at) = (TurnStatus::Running, None);
            world.app.store.turn_save(&turn).await.unwrap();
        }
        if here {
            let work = |actor: &mut Actor| actor.thread.status = ThreadStatus::Running;
            world.meddle(&id, work).await;
        }
        world.interrupt(&id).await;
        let view = world.settled(&id).await;
        assert_eq!(view.thread.status, ThreadStatus::Idle);
        let expected = match stored {
            true => TurnStatus::Interrupted,
            false => TurnStatus::Completed,
        };
        assert_eq!(statuses(&view), [expected], "{here} {stored}");
        // Nothing to repair any more.
        world.interrupt(&id).await;
        let view = world.turn(&id, "history").await;
        assert_eq!(view.turns[1].status, TurnStatus::Completed);
    }
}

#[tokio::test]
async fn the_queue_goes_on_by_itself_once_the_store_works_again() {
    let world = World::new().await;
    let id = world.start("endless").await;
    world.until(&id, |view| !said(view).is_empty()).await;
    world.send(&id, "history").await;
    let mut watcher = world.watch(&id).await;
    world.refuse("turns", &EVERY);
    std::fs::write(world.dir.path().join("fake/enough"), "").unwrap();
    let (thread, turn) = watcher.sees_the_end().await;
    assert_eq!(turn.status, TurnStatus::Completed);
    assert!(!thread.queue_paused);
    assert_eq!(queued(&world.view(&id).await), ["history"]);
    world.accept();
    let answered =
        |view: &ThreadView| view.turns.len() == 2 && view.turns[1].status == TurnStatus::Completed;
    let view = world.until(&id, answered).await;
    assert_eq!(statuses(&view), [TurnStatus::Completed; 2]);
    assert!(view.queue.is_empty() && !view.thread.queue_paused);
}

#[tokio::test]
async fn stop_repairs_a_thread_although_its_turns_cannot_be_read() {
    let world = World::new().await;
    let id = world.start("hello").await;
    world.settled(&id).await;
    let work = |actor: &mut Actor| actor.thread.status = ThreadStatus::Running;
    world.meddle(&id, work).await;
    let rename = |from: &str, to: &str| {
        let sql = format!("ALTER TABLE {from} RENAME TO {to}");
        world.database().execute_batch(&sql).unwrap();
    };
    rename("turns", "turns_away");
    world.interrupt(&id).await;
    rename("turns_away", "turns");
    let view = world.settled(&id).await;
    assert_eq!(view.thread.status, ThreadStatus::Idle);
    assert_eq!(statuses(&view), [TurnStatus::Completed]);
    let view = world.turn(&id, "history").await;
    assert_eq!(view.turns[1].status, TurnStatus::Completed);
}

/// The end snapshot of a turn is not a turn that was left open.
#[tokio::test]
async fn stop_during_the_end_snapshot_repairs_nothing() {
    let world = World::new().await;
    world.slow_snapshots(1.0);
    let id = world.start("edit").await;
    world
        .until(&id, |view| view.turns[0].status == TurnStatus::Completed)
        .await;
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Completed]);
    let ready = matches!(view.turns[0].checkpoint, Checkpoint::Ready { .. });
    assert!(ready, "{:?}", view.turns[0].checkpoint);
}

#[tokio::test]
async fn a_turn_nobody_works_on_ends() {
    let world = World::with(quick()).await;
    let id = world.hanging().await;
    world.meddle(&id, |actor| actor.live = None).await;
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Failed]);
    assert!(view.turns[0].error.is_some());
}

#[tokio::test]
async fn an_agent_is_killed_once_although_the_store_fails() {
    let world = World::with(quick()).await;
    let id = world.hanging().await;
    let mut watcher = world.watch(&id).await;
    for table in ["items", "turns", "threads", "crew"] {
        world.refuse(table, &EVERY);
    }
    world.interrupt(&id).await;
    let (thread, turn) = watcher.sees_the_end().await;
    assert_eq!(thread.status, ThreadStatus::Idle);
    assert_eq!(turn.status, TurnStatus::Interrupted);
    let rests = world.app.engine.ask(&world.app, &id, |actor| {
        Box::pin(async { Ok(actor.open.is_none() && actor.unsaved.retry_at.is_some()) })
    });
    assert!(rests.await.unwrap(), "it waits before it tries again");
    world.accept();
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Interrupted]);
}

#[tokio::test]
async fn a_conversation_that_does_not_open_this_time_is_kept() {
    for how in ["crash", "refuse"] {
        let mut world = World::new().await;
        let id = world.start("first").await;
        world.settled(&id).await;
        let session = world.session(&id).await;
        assert!(session.is_some());
        world.set(world.resume_fails(Some(how))).await;
        world.restart().await;
        for turns in 2..4 {
            let view = world.turn(&id, "again").await;
            assert_eq!(view.turns.len(), turns);
            let last = view.turns.last().unwrap();
            assert_eq!(last.status, TurnStatus::Failed, "{how}");
            assert!(last.error.is_some());
            assert!(notices(&view).is_empty(), "{:?}", notices(&view));
            assert_eq!(world.session(&id).await, session, "{how}");
        }
        world.set(world.resume_fails(None)).await;
        let view = world.turn(&id, "history").await;
        assert_eq!(view.turns.last().unwrap().status, TurnStatus::Completed);
        assert!(said(&view).last().unwrap().contains("1. first"), "resumed");
        assert_eq!(world.session(&id).await, session);
    }
}

#[tokio::test]
async fn a_worktree_stays_while_a_thread_cannot_be_read() {
    let world = World::new().await;
    let damaged = world.start("hello").await;
    world.settled(&damaged).await;
    let mut new = world.options(PermissionMode::FullAccess, Some("hello"));
    new.workspace = WorkspaceKind::Worktree;
    let id = world.create(new).await.unwrap().id;
    let path = world.settled(&id).await.thread.workspace.path;
    let sql = "UPDATE threads SET data = '{' WHERE id = ?1";
    let changed = world.database().execute(sql, [damaged.as_str()]);
    assert_eq!(changed.unwrap(), 1);
    let refused = world.delete(&id, true).await;
    assert!(is_refused(refused, ErrorCode::Conflict));
    assert!(Path::new(&path).is_dir());
    world.delete(&id, false).await.unwrap();
    assert!(Path::new(&path).is_dir());
}

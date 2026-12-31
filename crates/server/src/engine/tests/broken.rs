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

    /// The server stops while the store still fails, and starts again when it works.
    async fn reopen(&mut self) {
        self.app.engine.shutdown(&self.app).await;
        self.accept();
        self.app = open_app(self.dir.path().join("data"), self.app.engine.timing);
        Engine::start(&self.app).await.unwrap();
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

/// Whatever the store refuses, a message is neither lost nor there twice after a restart.
#[tokio::test]
async fn a_message_sent_into_a_turn_is_kept_once_whatever_the_store_refuses() {
    for table in TABLES {
        let mut world = World::with(quick()).await;
        let id = world.hanging().await;
        world.send(&id, "later").await;
        let steer = world.deliver(&id, "unread", Delivery::Steer).await;
        steer.unwrap();
        world.refuse(table, &EVERY);
        let mut watcher = world.watch(&id).await;
        world.interrupt(&id).await;
        watcher.sees_the_end().await;
        world.reopen().await;
        let view = world.settled(&id).await;
        assert_eq!(statuses(&view), [TurnStatus::Interrupted], "{table}");
        assert_eq!(queued(&view), ["unread", "later"], "{table}");
    }
}

/// The message leaves the queue with its turn, or not at all.
#[tokio::test]
async fn a_queued_message_is_answered_once_whatever_the_store_refuses() {
    for table in ["queue", "turns", "items"] {
        let mut world = World::new().await;
        let id = world.start("endless").await;
        world.until(&id, |view| !said(view).is_empty()).await;
        world.send(&id, "status").await;
        // The end of the running turn is written, the start of the next one is not.
        let sql = match table {
            "queue" => {
                "CREATE TRIGGER refuse_queue BEFORE DELETE ON queue \
                 BEGIN SELECT RAISE(ABORT, 'the disk is full'); END"
            }
            "turns" => {
                "CREATE TRIGGER refuse_turns BEFORE INSERT ON turns WHEN NEW.ordinal = 2 \
                 BEGIN SELECT RAISE(ABORT, 'the disk is full'); END"
            }
            _ => {
                "CREATE TRIGGER refuse_items BEFORE INSERT ON items WHEN NEW.kind = 'user' \
                 BEGIN SELECT RAISE(ABORT, 'the disk is full'); END"
            }
        };
        world.database().execute_batch(sql).unwrap();
        std::fs::write(world.dir.path().join("fake/enough"), "").unwrap();
        let view = world.until(&id, |view| view.thread.queue_paused).await;
        assert_eq!(statuses(&view), [TurnStatus::Completed], "{table}");
        assert_eq!(queued(&view), ["status"], "{table}");
        world.reopen().await;
        let view = world.view(&id).await;
        assert_eq!(queued(&view), ["status"], "{table}");
        let engine = &world.app.engine;
        engine.queue_resume(&world.app, &id).await.unwrap();
        let view = world.until(&id, |view| view.turns.len() == 2).await;
        assert!(view.queue.is_empty());
        let view = world.settled(&id).await;
        let wrote: Vec<_> = wrote(&view).into_iter().map(|(text, _)| text).collect();
        assert_eq!(wrote, ["endless", "status"], "{table}");
    }
}

/// Whoever was told of a failure sends the message again: the first one must not come back.
#[tokio::test]
async fn a_message_refused_by_the_queue_is_there_once_when_it_is_sent_again() {
    for table in ["queue", "threads"] {
        let mut world = World::with(quick()).await;
        let id = world.hanging().await;
        world.refuse(table, &EVERY);
        for _ in 0..2 {
            let sent = world.deliver(&id, "later", Delivery::Queue).await;
            assert!(is_refused(sent, ErrorCode::Internal), "{table}");
            assert_eq!(world.app.store.queue(&id).await.unwrap(), [], "{table}");
        }
        world.accept();
        world.send(&id, "later").await;
        assert_eq!(queued(&world.view(&id).await), ["later"], "{table}");
        world.restart().await;
        let texts = world.app.store.queue(&id).await.unwrap();
        assert_eq!(texts.len(), 1, "{table}: {texts:?}");
    }
}

/// The store takes the queue, but not what is written after it.
#[tokio::test]
async fn a_refused_message_that_was_written_on_the_way_leaves_the_store() {
    let world = World::with(quick()).await;
    let id = world.hanging().await;
    let refused = QueuedMessage {
        id: "refused".into(),
        text: "refused".into(),
        attachments: Vec::new(),
        comments: Vec::new(),
        fresh: false,
        created_at: 1,
    };
    // As after a late write that took it along.
    let store = &world.app.store;
    store.queue_set(&id, vec![refused.clone()]).await.unwrap();
    world.refuse("threads", &EVERY);
    let sent = world.app.engine.ask(&world.app, &id, move |actor| {
        Box::pin(actor.send("key", refused, Delivery::Queue, Sender::User))
    });
    assert!(is_refused(sent.await, ErrorCode::Internal));
    world.accept();
    let deadline = Instant::now() + PATIENCE;
    while !store.queue(&id).await.unwrap().is_empty() {
        assert!(Instant::now() < deadline, "it is still there");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The agent never read what was sent while it looked for its conversation.
#[tokio::test]
async fn messages_sent_to_an_agent_that_starts_over_follow_the_first_one() {
    let mut world = World::new().await;
    let id = world.start("first").await;
    world.settled(&id).await;
    world.restart().await;
    world.set(world.resume_fails(Some("lost"))).await;
    world.send(&id, "history").await;
    world
        .until(&id, |view| view.thread.status == ThreadStatus::Running)
        .await;
    for steer in ["status", "hello"] {
        let sent = world.deliver(&id, steer, Delivery::Steer).await;
        sent.unwrap();
    }
    world.send(&id, "last").await;
    let steers = |view: &ThreadView, wanted: MessageState| {
        let state =
            |item: &Item| matches!(&item.body, ItemBody::User { state, .. } if *state == wanted);
        view.items.iter().filter(|item| state(item)).count()
    };
    assert_eq!(steers(&world.view(&id).await, MessageState::Pending), 2);
    std::fs::write(world.dir.path().join("fake/enough"), "").unwrap();
    let view = world.until(&id, |view| view.turns.len() == 5).await;
    assert!(!view.thread.queue_paused);
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Completed; 5]);
    assert_eq!(steers(&view, MessageState::Cancelled), 2);
    let own = |item: &Item| match &item.body {
        ItemBody::User { text, state, .. } if *state == MessageState::Sent => Some(text.clone()),
        _ => None,
    };
    let answered: Vec<String> = view.items.iter().filter_map(own).collect();
    assert_eq!(answered, ["first", "history", "status", "hello", "last"]);
    assert!(view.queue.is_empty());
}

/// Nothing builds on them, except what removes their rows.
#[tokio::test]
async fn subagents_that_cannot_be_written_hold_nothing_up() {
    let world = World::new().await;
    // Rows make a place in this table when they are inserted.
    world.refuse("crew", &["UPDATE"]);
    let id = world.start("subagent").await;
    world.settled(&id).await;
    world.send(&id, "endless").await;
    world
        .until(&id, |view| view.thread.status == ThreadStatus::Running)
        .await;
    world.send(&id, "history").await;
    std::fs::write(world.dir.path().join("fake/enough"), "").unwrap();
    let view = world.until(&id, |view| view.turns.len() == 3).await;
    assert!(!view.thread.queue_paused);
    let view = world.settled(&id).await;
    assert_eq!(statuses(&view), [TurnStatus::Completed; 3]);
    let refused = world.revert(&id, &view.turns[2], false).await;
    assert!(is_refused(refused, ErrorCode::Internal));
    let written = || -> i64 {
        let sql = "SELECT COUNT(*) FROM crew WHERE data IS NOT NULL";
        let conn = world.database();
        conn.query_row(sql, [], |row| row.get(0)).unwrap()
    };
    assert_eq!(written(), 0);
    world.accept();
    world.revert(&id, &view.turns[2], false).await.unwrap();
    assert!(written() > 0);
    assert_eq!(world.settled(&id).await.turns.len(), 2);
}

/// Its message has left the queue, and nothing else would wake the thread.
#[tokio::test]
async fn a_queued_turn_that_cannot_be_prepared_ends() {
    let world = World::with(quick()).await;
    let id = world.hanging().await;
    world.send(&id, "status").await;
    world.interrupt(&id).await;
    let view = world.settled(&id).await;
    assert!(view.thread.queue_paused);
    // An agent that is still there would wake the thread with its next event.
    world.meddle(&id, |actor| actor.live = None).await;
    let project = "UPDATE projects SET data = ?1";
    let read = "SELECT data FROM projects";
    let data: String = world
        .database()
        .query_row(read, [], |row| row.get(0))
        .unwrap();
    world.database().execute(project, ["{"]).unwrap();
    let mut watcher = world.watch(&id).await;
    let engine = &world.app.engine;
    engine.queue_resume(&world.app, &id).await.unwrap();
    // Not by asking for the thread, which would wake it too.
    while watcher.sees_the_end().await.1.ordinal != 2 {}
    let view = world.settled(&id).await;
    assert_eq!(view.thread.status, ThreadStatus::Failed);
    assert_eq!(view.turns[1].status, TurnStatus::Failed);
    assert!(view.queue.is_empty());
    world.database().execute(project, [&*data]).unwrap();
    let view = world.turn(&id, "history").await;
    assert_eq!(view.turns[2].status, TurnStatus::Completed);
}

/// The agent is still there when the store fails, and gone when it works again.
#[tokio::test]
async fn what_became_of_subagents_is_written_later() {
    let world = World::with(quick()).await;
    // Rows make a place in this table when they are inserted.
    world.refuse("crew", &["UPDATE"]);
    let done = world.start("subagent").await;
    world.settled(&done).await;
    // Its turn ends while the subagent goes on, for long enough to be stopped.
    let slow = |settings: &mut Settings| {
        let agent = settings.agents.get_mut(&"fake".into()).unwrap();
        agent
            .env
            .insert("RUSTYCREW_FAKE_SPEED".into(), "0.1".into());
    };
    world.set(slow).await;
    let cut = world.start("bgagent").await;
    let left_behind =
        |view: &ThreadView| view.thread.status == ThreadStatus::Idle && view.thread.is_working();
    world.until(&cut, left_behind).await;
    world.interrupt(&cut).await;
    world.settled(&cut).await;
    // Threads whose subagents are written down, and rows that say one is at work.
    let saved = || -> (i64, i64) {
        let sql = "SELECT COUNT(DISTINCT thread_id), TOTAL(open) FROM crew WHERE data IS NOT NULL";
        let conn = world.database();
        conn.query_row(sql, [], |row| {
            Ok((row.get(0)?, row.get::<_, f64>(1)? as i64))
        })
        .unwrap()
    };
    assert_eq!(saved(), (0, 0));
    world.accept();
    let deadline = Instant::now() + PATIENCE;
    while saved() != (2, 0) {
        assert!(Instant::now() < deadline, "never written: {:?}", saved());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for id in [done, cut] {
        let crew = world.view(&id).await.crew;
        assert!(crew.members.iter().all(|member| member.state.is_over()));
    }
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

/// An agent whose words for a lost conversation nobody knows must not be stuck for ever.
#[tokio::test]
async fn a_conversation_refused_twice_in_a_row_is_given_up() {
    let mut world = World::new().await;
    let flags = async |world: &World, flags: &str| {
        let flags = flags.to_owned();
        let change = |settings: &mut Settings| {
            let agent = settings.agents.get_mut(&"fake".into()).unwrap();
            agent.driver = Some(Driver::Acp);
            agent.args = vec!["acp".into()];
            agent.env.insert("RUSTYCREW_FAKE_ACP".into(), flags);
        };
        world.set(change).await;
    };
    flags(&world, "").await;
    let id = world.start("first").await;
    world.settled(&id).await;
    let session = world.session(&id).await;

    // Refused once, then opened: the next refusal is a first one again.
    for _ in 0..2 {
        world.restart().await;
        flags(&world, "refuse-load").await;
        let view = world.turn(&id, "status").await;
        assert_eq!(view.turns.last().unwrap().status, TurnStatus::Failed);
        assert_eq!(world.session(&id).await, session);
        flags(&world, "").await;
        let view = world.turn(&id, "history").await;
        assert_eq!(view.turns.last().unwrap().status, TurnStatus::Completed);
        assert_eq!(world.session(&id).await, session);
    }

    flags(&world, "refuse-load").await;
    let view = world.turn(&id, "status").await;
    assert_eq!(view.turns.last().unwrap().status, TurnStatus::Failed);
    assert_eq!(world.session(&id).await, session);
    let view = world.turn(&id, "history").await;
    assert_eq!(view.turns.last().unwrap().status, TurnStatus::Completed);
    assert!(said(&view).last().unwrap().contains("You said: first"));
    assert!(
        notices(&view)
            .last()
            .unwrap()
            .1
            .contains("starts a new one")
    );
    assert_ne!(world.session(&id).await, session);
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

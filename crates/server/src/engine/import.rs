//! Threads made of a conversation that an agent held somewhere else, and bringing them up to
//! date when it went on there.

use super::{Engine, Reply, actor::Actor, conflict, limits, timeline::Timeline, turn::outcome};
use crate::{
    Shared,
    util::{internal, new_id, now},
};
use rustycrew_agents::history::{History, PastRow, PastTurn, SessionFile, Source};
use rustycrew_proto::*;
use rustycrew_store::{Import, NativeSession};
use std::{io, path::Path, time::Duration};
use tokio::time::{Instant, sleep};

/// Rows saved at once, so that other threads can use the store in between.
const BATCH: usize = 500;
/// Clocks and records of the same moment may be this far apart.
const SAME_MOMENT: Millis = 2_000;
const MEASURING: Duration = Duration::from_secs(10);

/// Past turns, ready to be saved.
#[derive(Default)]
struct Rows {
    turns: Vec<Turn>,
    items: Vec<Item>,
}

/// The conversation in a file, each row as short as those of a running agent.
pub(crate) fn read(source: &Source, file: &SessionFile, folder: &Path) -> io::Result<History> {
    source.read(file, folder, &|body| limits::body(body))
}

/// Whether the conversation went on after what the thread holds.
pub(crate) fn is_behind(import: &Import, thread: &Thread, last_active: Millis) -> bool {
    let known = thread.last_turn_ended_at.unwrap_or(0).max(import.seen_at);
    last_active > known + SAME_MOMENT
}

impl Engine {
    /// Saves a new thread with its past. It is settled and read: it is there to be found, not
    /// to be looked at now.
    pub(crate) async fn import(
        &self,
        app: &Shared,
        mut thread: Thread,
        import: Import,
        past: Vec<PastTurn>,
    ) -> Reply<Thread> {
        let messages = past.iter().flat_map(|turn| &turn.rows);
        thread.last_user_message_at = messages
            .filter(|row| matches!(row.body, ItemBody::User { .. }))
            .map(|row| row.at)
            .max();
        let rows = rows(app, &thread, 0, 0, past).await?;
        follow(&mut thread, &rows.turns);
        thread.settled_at = Some(thread.last_activity_at);
        let import = Import {
            last_turn: rows.turns.last().map_or(0, |turn| turn.ordinal),
            ..import
        };
        if let Err(error) = save(app, &thread, &import, &rows).await {
            let _ = app.store.thread_delete(&thread.id).await;
            return Err(error);
        }
        app.hub.shell(ShellChange::Thread {
            thread: thread.clone(),
        });
        Ok(thread)
    }

    /// Adds what was said elsewhere since.
    pub(crate) async fn catch_up(
        &self,
        app: &Shared,
        import: Import,
        past: Vec<PastTurn>,
    ) -> Reply<Thread> {
        let id = import.thread_id.clone();
        // The files of a turn are measured after its end, which the user does not see.
        let end = Instant::now() + MEASURING;
        while Instant::now() < end
            && self
                .ask(app, &id, |actor| {
                    Box::pin(async { Ok(actor.open.is_none() && !actor.is_idle()) })
                })
                .await?
        {
            sleep(Duration::from_millis(50)).await;
        }
        self.ask(app, &id, |actor| {
            Box::pin(async move { actor.catch_up(import, past).await })
        })
        .await
    }
}

impl Actor {
    async fn catch_up(&mut self, mut import: Import, past: Vec<PastTurn>) -> Reply<Thread> {
        self.available()?;
        if !self.is_idle() {
            return conflict("The agent is working in this thread. Try again when it is done.");
        }
        // An agent that waits here does not know what was said elsewhere.
        self.retire().await?;
        self.flush().await?;
        let store = &self.app.store;
        let turns = store.turns(&self.id).await.map_err(internal)?;
        let last = turns.last();
        // The newest turn may have been read while it was still going on: it is read again.
        let again = last.filter(|last| last.ordinal <= import.last_turn);
        let past: Vec<PastTurn> = match (again, last) {
            (Some(again), _) => past
                .into_iter()
                .filter(|turn| turn.started_at >= again.started_at)
                .collect(),
            (None, Some(last)) => {
                let end = last.ended_at.unwrap_or(last.started_at);
                past.into_iter()
                    .filter(|turn| turn.started_at > end)
                    .collect()
            }
            (None, None) => past,
        };
        if past.is_empty() {
            store.import_save(&import).await.map_err(internal)?;
            return Ok(self.thread.clone());
        }
        let first = again.map(|turn| turn.ordinal);
        let mut gate = self.app.hub.gate(&self.id).await;
        if let Some(first) = first {
            let removed = store.truncate(&self.id, first, now()).await;
            let (turns, items) = removed.map_err(internal)?;
            gate.publish(ThreadChange::TurnsRemoved { ids: turns });
            gate.publish(ThreadChange::ItemsRemoved { ids: items });
        }
        let after = first.map_or(self.last_turn, |first| first - 1);
        let row = store.last_ordinal(&self.id).await.map_err(internal)?;
        let rows = rows(&self.app, &self.thread, after, row, past).await?;
        follow(&mut self.thread, &rows.turns);
        self.last_turn = rows.turns.last().map_or(after, |turn| turn.ordinal);
        import.last_turn = self.last_turn;
        save(&self.app, &self.thread, &import, &rows).await?;
        self.timeline = Timeline::after(row + rows.items.len() as i64);
        for turn in rows.turns {
            gate.publish(ThreadChange::Turn { turn });
        }
        for item in rows.items {
            gate.publish(ThreadChange::Item { item });
        }
        self.save_thread(&gate).await?;
        Ok(self.thread.clone())
    }
}

/// Dates of a thread whose newest turns these are. The user has seen them elsewhere.
fn follow(thread: &mut Thread, turns: &[Turn]) {
    let Some(last) = turns.last() else {
        return;
    };
    thread.status = ThreadStatus::Idle;
    thread.reason = None;
    thread.turn_started_at = Some(last.started_at);
    thread.last_turn_ended_at = last.ended_at;
    thread.last_turn_outcome = outcome(last.status);
    let end = last.ended_at.unwrap_or(last.started_at);
    thread.last_activity_at = thread.last_activity_at.max(end);
    thread.last_visited_at = thread.last_visited_at.max(Some(end));
}

async fn save(app: &Shared, thread: &Thread, import: &Import, rows: &Rows) -> Reply<()> {
    let store = &app.store;
    store.thread_save(thread).await.map_err(internal)?;
    for turn in &rows.turns {
        store.turn_save(turn).await.map_err(internal)?;
    }
    for items in rows.items.chunks(BATCH) {
        let saved = store.items_save(&thread.id, items.to_vec()).await;
        saved.map_err(internal)?;
    }
    let native = NativeSession {
        agent: import.agent.clone(),
        native_id: import.native_id.clone(),
    };
    let linked = store.session_set(&thread.id, Some(native)).await;
    linked.map_err(internal)?;
    store.import_save(import).await.map_err(internal)
}

async fn rows(
    app: &Shared,
    thread: &Thread,
    last_turn: u32,
    last_row: i64,
    past: Vec<PastTurn>,
) -> Reply<Rows> {
    let mut rows = Rows::default();
    let mut ordinal = last_row;
    for (turn, number) in past.into_iter().zip(last_turn + 1..) {
        let id = TurnId::new(new_id("turn"));
        for row in turn.rows {
            ordinal += 1;
            rows.items.push(Item {
                id: new_id("item").into(),
                turn_id: Some(id.clone()),
                parent_id: None,
                ordinal,
                created_at: row.at,
                ended_at: Some(row.ended_at),
                body: with_images(app, row).await?,
            });
        }
        rows.turns.push(Turn {
            id,
            thread_id: thread.id.clone(),
            ordinal: number,
            status: if turn.interrupted {
                TurnStatus::Interrupted
            } else {
                TurnStatus::Completed
            },
            error: None,
            failure: None,
            config: thread.config.clone(),
            started_at: turn.started_at,
            ended_at: Some(turn.ended_at),
            usage: None,
            checkpoint: Checkpoint::Unavailable,
        });
    }
    Ok(rows)
}

/// Images of a message become attachments, as if they had been uploaded here.
async fn with_images(app: &Shared, row: PastRow) -> Reply<ItemBody> {
    let mut body = row.body;
    if let ItemBody::User { attachments, .. } = &mut body {
        for (image, number) in row.images.into_iter().zip(1..) {
            let kind = image.mime.trim_start_matches("image/");
            let attachment = Attachment {
                id: new_id("att").into(),
                name: format!("image-{number}.{kind}"),
                size: image.data.len() as u64,
                mime: image.mime,
            };
            let path = app.config.attachment(&attachment.id);
            let written = tokio::fs::write(&path, image.data).await;
            written.map_err(internal)?;
            let added = app.store.attachment_add(&attachment, now()).await;
            added.map_err(internal)?;
            attachments.push(attachment);
        }
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_is_behind_once_the_conversation_went_on() {
        let config = Settings::default().default_config;
        let workspace = Workspace {
            kind: WorkspaceKind::Local,
            path: "/work".into(),
            branch: None,
            base_branch: None,
        };
        let mut thread = Thread::new("t".into(), "p".into(), "T", config, workspace, 0);
        let import = Import {
            thread_id: "t".into(),
            agent: "claude".into(),
            native_id: "s".into(),
            last_turn: 1,
            seen_at: 10_000,
        };
        assert!(!is_behind(&import, &thread, 10_000 + SAME_MOMENT));
        assert!(is_behind(&import, &thread, 10_001 + SAME_MOMENT));
        // It went on here.
        thread.last_turn_ended_at = Some(50_000);
        assert!(!is_behind(&import, &thread, 50_000));
        assert!(is_behind(&import, &thread, 60_000));
    }
}

//! The rows of a conversation: which agent key is which item, and which text the store
//! does not have yet.

use super::{Reply, actor::Actor, limits};
use crate::util::{internal, new_id, now};
use rustycrew_proto::*;
use std::collections::HashMap;
use tokio::time::Instant;

#[derive(Default)]
pub(super) struct Timeline {
    last_ordinal: i64,
    /// Every row of the current session. Agents may come back to an old one, e.g. when a
    /// background task ends.
    places: HashMap<String, Place>,
    open: HashMap<String, OpenRow>,
    /// When text must be written to the store. Set while some is not.
    pub flush_at: Option<Instant>,
}

/// An item without its body.
#[derive(Clone)]
struct Place {
    id: ItemId,
    turn_id: Option<TurnId>,
    parent_id: Option<ItemId>,
    ordinal: i64,
    created_at: Millis,
    ended_at: Option<Millis>,
}

/// A row that still changes.
struct OpenRow {
    item: Item,
    /// Its newest text is in the hub's overlay.
    live: bool,
    unsaved: bool,
}

impl Timeline {
    /// Continues a conversation whose newest row has this ordinal.
    pub fn after(last_ordinal: i64) -> Self {
        Self {
            last_ordinal,
            ..Self::default()
        }
    }

    pub fn knows(&self, key: &str) -> bool {
        self.places.contains_key(key)
    }

    pub fn item_id(&self, key: &str) -> Option<ItemId> {
        self.places.get(key).map(|place| place.id.clone())
    }

    /// Keys are only unique within one session. Rows still open are not the session's: see
    /// [`Self::close_session`].
    pub fn forget_keys(&mut self) {
        self.places.retain(|key, _| self.open.contains_key(key));
    }

    /// Closes what an agent that is gone left open. The setup of a worktree goes on: it is
    /// done by the server, before the next agent starts.
    pub fn close_session(&mut self) -> Vec<Item> {
        let (setup, session): (HashMap<_, _>, HashMap<_, _>) = std::mem::take(&mut self.open)
            .into_iter()
            .partition(|(_, row)| matches!(row.item.body, ItemBody::Setup { .. }));
        self.open = session;
        let closed = self.close(false);
        self.open = setup;
        closed
    }

    pub fn new_item(&mut self, turn: Option<&TurnId>, body: ItemBody) -> Item {
        self.last_ordinal += 1;
        let created_at = now();
        Item {
            id: new_id("item").into(),
            turn_id: turn.cloned(),
            parent_id: None,
            ordinal: self.last_ordinal,
            created_at,
            ended_at: ended_at(&body, None, created_at),
            body,
        }
    }

    /// The item for a key, with this body. A known key keeps its place.
    fn item(
        &mut self,
        key: &str,
        parent: Option<&str>,
        turn: Option<&TurnId>,
        body: ItemBody,
    ) -> Item {
        if let Some(place) = self.places.get_mut(key) {
            place.ended_at = ended_at(&body, place.ended_at, now());
            let place = place.clone();
            return Item {
                id: place.id,
                turn_id: place.turn_id,
                parent_id: place.parent_id,
                ordinal: place.ordinal,
                created_at: place.created_at,
                ended_at: place.ended_at,
                body,
            };
        }
        let mut item = self.new_item(turn, body);
        item.parent_id = parent.and_then(|key| self.item_id(key));
        let place = Place {
            id: item.id.clone(),
            turn_id: item.turn_id.clone(),
            parent_id: item.parent_id.clone(),
            ordinal: item.ordinal,
            created_at: item.created_at,
            ended_at: item.ended_at,
        };
        self.places.insert(key.to_owned(), place);
        item
    }

    /// Tool rows the agent does not wait for.
    fn background(&self) -> impl Iterator<Item = (&Item, &ToolCall)> {
        self.open.values().filter_map(|row| match &row.item.body {
            ItemBody::Tool(call) if call.background && call.is_running() => Some((&row.item, call)),
            _ => None,
        })
    }

    /// Commands and agents a turn left behind, not counting what those started themselves.
    pub fn background_count(&self) -> u32 {
        let own = self
            .background()
            .filter(|(item, _)| item.parent_id.is_none());
        u32::try_from(own.count()).unwrap_or(u32::MAX)
    }

    /// Subagents at work.
    pub fn subagent_count(&self) -> u32 {
        let agents = self.open.values().filter(|row| {
            matches!(&row.item.body, ItemBody::Tool(call)
                if call.kind == ToolKind::Subagent && call.is_running())
        });
        u32::try_from(agents.count()).unwrap_or(u32::MAX)
    }

    /// Closes the rows still open and returns them. With `keep_background`, background
    /// work stays open, with everything in it.
    pub fn close(&mut self, keep_background: bool) -> Vec<Item> {
        let mut kept: Vec<ItemId> = Vec::new();
        if keep_background {
            kept.extend(self.background().map(|(item, _)| item.id.clone()));
            // A row and what is in it are at most a few levels deep.
            while let Some(inside) = self.open.values().map(|row| &row.item).find(|item| {
                let parent = item.parent_id.as_ref();
                parent.is_some_and(|parent| kept.contains(parent)) && !kept.contains(&item.id)
            }) {
                kept.push(inside.id.clone());
            }
        }
        let (keep, done): (HashMap<_, _>, HashMap<_, _>) = std::mem::take(&mut self.open)
            .into_iter()
            .partition(|(_, row)| kept.contains(&row.item.id));
        self.open = keep;
        let mut closed: Vec<Item> = done.into_values().map(|row| row.item).collect();
        closed.iter_mut().for_each(close);
        closed.sort_by_key(|item| item.ordinal);
        closed
    }
}

pub(super) fn is_open(body: &ItemBody) -> bool {
    match body {
        ItemBody::Assistant { streaming, .. } | ItemBody::Reasoning { streaming, .. } => *streaming,
        ItemBody::Tool(call) => call.is_running(),
        ItemBody::Compacted { state, .. } => *state == CompactState::Running,
        ItemBody::Setup { steps, .. } => steps
            .iter()
            .any(|step| matches!(step.state, SetupState::Pending | SetupState::Running)),
        _ => false,
    }
}

/// When a row with this body was complete. A row that stays complete keeps its date.
fn ended_at(body: &ItemBody, known: Option<Millis>, now: Millis) -> Option<Millis> {
    if is_open(body) {
        return None;
    }
    match body {
        ItemBody::Tool(call) => call.ended_at.or(known),
        _ => known,
    }
    .or(Some(now))
}

/// Ends a row that nobody will finish.
pub(super) fn close(item: &mut Item) {
    let now = now();
    match &mut item.body {
        ItemBody::Assistant { streaming, .. } | ItemBody::Reasoning { streaming, .. } => {
            *streaming = false;
        }
        ItemBody::Tool(call) if call.is_running() => {
            call.status = ToolStatus::Cancelled;
            call.ended_at.get_or_insert(now);
        }
        ItemBody::Compacted { state, .. } if *state == CompactState::Running => {
            *state = CompactState::Stopped;
        }
        ItemBody::Setup { steps, .. } => {
            for step in steps {
                step.state = match step.state {
                    SetupState::Pending => SetupState::Skipped,
                    SetupState::Running => {
                        step.ended_at = Some(now);
                        SetupState::Failed
                    }
                    ended => ended,
                };
            }
        }
        _ => {}
    }
    item.ended_at = ended_at(&item.body, item.ended_at, now);
}

impl Actor {
    /// Inserts or replaces the row of an agent's key.
    pub(super) async fn record(
        &mut self,
        key: &str,
        parent: Option<&str>,
        mut body: ItemBody,
    ) -> Reply<()> {
        limits::body(&mut body);
        let turn = self.open.as_ref().map(|open| &open.turn.id);
        let item = self.timeline.item(key, parent, turn, body);
        let mut gate = self.app.hub.gate(&self.id).await;
        self.app
            .store
            .items_save(&self.id, vec![item.clone()])
            .await
            .map_err(internal)?;
        gate.live_clear(&item.id);
        gate.publish(ThreadChange::Item { item: item.clone() });
        if is_open(&item.body) {
            let row = OpenRow {
                item,
                live: false,
                unsaved: false,
            };
            self.timeline.open.insert(key.to_owned(), row);
        } else {
            self.timeline.open.remove(key);
        }
        if self.follow_rows() {
            self.save_thread(&gate).await?;
        }
        Ok(())
    }

    /// Text is shown at once and stored a little later.
    pub(super) async fn append(&mut self, key: &str, text: &str) -> Reply<()> {
        let Some(row) = self.timeline.open.get_mut(key) else {
            // The final version of the row has the whole text.
            return Ok(());
        };
        let mut gate = self.app.hub.gate(&self.id).await;
        if !row.live {
            gate.live_set(row.item.clone());
            row.live = true;
        }
        let Some(known) = row.item.body.text_mut() else {
            return Ok(());
        };
        known.push_str(text);
        // Not at the limit itself: every later piece would then rewrite the row.
        let replaced = known.len() > 2 * limits::OUTPUT && limits::output(&mut row.item.body);
        if replaced {
            self.app
                .store
                .items_save(&self.id, vec![row.item.clone()])
                .await
                .map_err(internal)?;
            row.unsaved = false;
            gate.live_set(row.item.clone());
            gate.publish(ThreadChange::Item {
                item: row.item.clone(),
            });
            return Ok(());
        }
        gate.live_append(&row.item.id, text);
        gate.publish(ThreadChange::Append {
            item_id: row.item.id.clone(),
            text: text.to_owned(),
        });
        row.unsaved = true;
        let due = Instant::now() + self.app.engine.timing.flush;
        self.timeline.flush_at.get_or_insert(due);
        Ok(())
    }

    /// Writes streamed text to the store.
    pub(super) async fn flush(&mut self) -> Reply<()> {
        self.timeline.flush_at = None;
        let mut items = Vec::new();
        for row in self.timeline.open.values_mut() {
            if std::mem::take(&mut row.unsaved) {
                items.push(row.item.clone());
            }
        }
        if items.is_empty() {
            return Ok(());
        }
        self.app
            .store
            .items_save(&self.id, items)
            .await
            .map_err(internal)
    }

    /// Closes rows whose agent is gone.
    pub(super) async fn close_rows(&mut self) -> Reply<()> {
        let rows = self.timeline.close_session();
        self.save_rows(rows).await?;
        if self.follow_rows() {
            self.save_alone().await?;
        }
        Ok(())
    }

    pub(super) async fn save_rows(&mut self, rows: Vec<Item>) -> Reply<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut gate = self.app.hub.gate(&self.id).await;
        self.app
            .store
            .items_save(&self.id, rows.clone())
            .await
            .map_err(internal)?;
        for item in rows {
            gate.live_clear(&item.id);
            gate.publish(ThreadChange::Item { item });
        }
        Ok(())
    }

    /// A line from RustyCrew itself.
    pub(super) async fn notice(
        &mut self,
        level: NoticeLevel,
        text: impl Into<String>,
    ) -> Reply<()> {
        let turn = self.open.as_ref().map(|open| &open.turn.id);
        let text = text.into();
        let item = self
            .timeline
            .new_item(turn, ItemBody::Notice { level, text });
        self.save_rows(vec![item]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(status: ToolStatus) -> ItemBody {
        ItemBody::Tool(ToolCall {
            status,
            ..ToolCall::new("Bash", ToolKind::Command, "ls")
        })
    }

    fn background(kind: ToolKind) -> ItemBody {
        ItemBody::Tool(ToolCall {
            background: true,
            ..ToolCall::new("Task", kind, "look around")
        })
    }

    fn compacted(state: CompactState) -> ItemBody {
        ItemBody::Compacted {
            state,
            before: None,
            after: None,
            reason: None,
        }
    }

    impl Timeline {
        fn put(&mut self, key: &str, parent: Option<&str>, body: ItemBody) {
            let item = self.item(key, parent, None, body);
            if is_open(&item.body) {
                let row = OpenRow {
                    item,
                    live: false,
                    unsaved: false,
                };
                self.open.insert(key.into(), row);
            } else {
                self.open.remove(key);
            }
        }
    }

    #[test]
    fn a_key_keeps_its_place() {
        let mut timeline = Timeline::after(7);
        let first = timeline.item("a", None, Some(&"t1".into()), tool(ToolStatus::Running));
        let child = timeline.item("b", Some("a"), None, compacted(CompactState::Done));
        let again = timeline.item("a", None, Some(&"t2".into()), tool(ToolStatus::Completed));
        assert_eq!((first.ordinal, child.ordinal, again.ordinal), (8, 9, 8));
        assert_eq!((&again.id, again.turn_id), (&first.id, first.turn_id));
        assert_eq!(child.parent_id, Some(first.id));
        assert_eq!(first.ended_at, None);
        assert!(again.ended_at.is_some() && child.ended_at.is_some());
    }

    #[test]
    fn a_complete_row_keeps_the_date_it_ended() {
        let done = tool(ToolStatus::Completed);
        assert_eq!(ended_at(&done, None, 9), Some(9));
        assert_eq!(ended_at(&done, Some(5), 9), Some(5));
        assert_eq!(ended_at(&tool(ToolStatus::Running), Some(5), 9), None);
        let call = ItemBody::Tool(ToolCall {
            status: ToolStatus::Failed,
            ended_at: Some(3),
            ..ToolCall::new("Bash", ToolKind::Command, "ls")
        });
        assert_eq!(ended_at(&call, None, 9), Some(3), "the agent knows better");
    }

    #[test]
    fn rows_left_open_say_how_they_ended() {
        let mut timeline = Timeline::default();
        let step = |state| SetupStep {
            label: "Step".into(),
            state,
            started_at: None,
            ended_at: None,
        };
        let steps = vec![
            step(SetupState::Done),
            step(SetupState::Running),
            step(SetupState::Pending),
        ];
        let output = String::new();
        timeline.put("setup", None, ItemBody::Setup { steps, output });
        timeline.put("compact", None, compacted(CompactState::Running));
        let closed = timeline.close(true);
        let ItemBody::Setup { steps, .. } = &closed[0].body else {
            panic!("{closed:?}");
        };
        let states: Vec<_> = steps.iter().map(|step| step.state).collect();
        assert_eq!(
            states,
            [SetupState::Done, SetupState::Failed, SetupState::Skipped]
        );
        assert_eq!(closed[1].body, compacted(CompactState::Stopped));
        assert!(closed.iter().all(|item| item.ended_at.is_some()));
    }

    #[test]
    fn background_subagents_outlive_a_turn_but_not_their_agent() {
        let mut timeline = Timeline::default();
        timeline.put("foreground", None, tool(ToolStatus::Running));
        timeline.put("inside", Some("foreground"), tool(ToolStatus::Running));
        timeline.put("background", None, background(ToolKind::Subagent));
        timeline.put(
            "still at work",
            Some("background"),
            tool(ToolStatus::Running),
        );
        timeline.put("server", None, background(ToolKind::Command));
        timeline.put("nested", Some("background"), background(ToolKind::Command));
        assert_eq!(
            (timeline.background_count(), timeline.subagent_count()),
            (2, 1)
        );
        let closed = timeline.close(true);
        assert_eq!(closed.len(), 2);
        assert_eq!(
            (timeline.background_count(), timeline.subagent_count()),
            (2, 1)
        );
        assert!(closed[0].ordinal < closed[1].ordinal);
        assert!(closed.iter().all(|item| !is_open(&item.body)));
        assert_eq!(timeline.close(false).len(), 4);
        assert!(timeline.open.is_empty());
        assert_eq!(
            (timeline.background_count(), timeline.subagent_count()),
            (0, 0)
        );
    }
}

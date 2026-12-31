//! The rows of a conversation: which agent key is which item, and which text the store
//! does not have yet.

use super::{Reply, actor::Actor, limits, unsaved::Changes};
use crate::util::{internal, new_id, now};
use rustycrew_proto::*;
use std::collections::{HashMap, HashSet};
use tokio::time::Instant;

#[derive(Default)]
pub(super) struct Timeline {
    last_ordinal: i64,
    /// Every row of the current session. Agents may come back to an old one, e.g. when a
    /// background task ends.
    places: HashMap<String, Place>,
    open: HashMap<String, OpenRow>,
    /// What is known of commands that have run for long.
    verdicts: HashMap<ItemId, Verdict>,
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

/// What a command left running turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    /// It never ends. It stays one, or its thread would be told as finished twice.
    Server,
    /// It is work, at least until this time.
    Works(Millis),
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

    pub fn key_of(&self, id: &ItemId) -> Option<&str> {
        let mut places = self.places.iter();
        places
            .find(|(_, place)| place.id == *id)
            .map(|(key, _)| key.as_str())
    }

    /// The row of the subagent that wrote this one.
    pub fn member_of(&self, id: &ItemId) -> Option<ItemId> {
        let mut places = self.places.values();
        places.find(|place| place.id == *id)?.parent_id.clone()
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
            ended_at: body.ended_at(None, created_at),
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
            // The agent takes its own time, which can be before this row was written.
            let ended_at = body.ended_at(place.ended_at, now());
            place.ended_at = ended_at.map(|end| end.max(place.created_at));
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

    /// What a turn left behind, not counting what a task still running started itself.
    fn left_behind(&self) -> impl Iterator<Item = (&Item, &ToolCall)> {
        let running: HashSet<&ItemId> = self.background().map(|(item, _)| &item.id).collect();
        self.background().filter(move |(item, _)| {
            let parent = item.parent_id.as_ref();
            parent.is_none_or(|parent| !running.contains(parent))
        })
    }

    /// Commands and agents left behind.
    pub fn background_count(&self) -> u32 {
        u32::try_from(self.left_behind().count()).unwrap_or(u32::MAX)
    }

    /// Those that count as work, and when to look whether the next of them is a server. A
    /// command gets `patience` before the first look.
    pub fn working(&self, patience: Millis) -> (u32, Option<Millis>) {
        let (mut count, mut next) = (0_u32, None::<Millis>);
        for (item, call) in self.left_behind() {
            if !surely_ends(call) {
                let Some(until) = self.look_at(item, patience) else {
                    continue;
                };
                next = Some(next.map_or(until, |next| next.min(until)));
            }
            count = count.saturating_add(1);
        }
        (count, next)
    }

    /// When to look at a command. `None` for a server.
    fn look_at(&self, item: &Item, patience: Millis) -> Option<Millis> {
        match self.verdicts.get(&item.id) {
            Some(Verdict::Server) => None,
            Some(Verdict::Works(until)) => Some(*until),
            None => Some(item.created_at.saturating_add(patience)),
        }
    }

    /// The commands to look at now.
    pub fn suspects(&self, now: Millis, patience: Millis) -> Vec<(ItemId, ToolCall)> {
        self.left_behind()
            .filter(|(_, call)| !surely_ends(call))
            .filter(|(item, _)| self.look_at(item, patience).is_some_and(|at| at <= now))
            .map(|(item, call)| (item.id.clone(), call.clone()))
            .collect()
    }

    pub fn judge(&mut self, id: ItemId, verdict: Verdict) {
        let open: HashSet<&ItemId> = self.open.values().map(|row| &row.item.id).collect();
        self.verdicts.retain(|id, _| open.contains(id));
        self.verdicts.insert(id, verdict);
    }

    /// Subagents at work. A workflow is not one: see [`super::crew::Book::at_work`].
    pub fn subagent_count(&self) -> u32 {
        let agents = self.open.values().filter(|row| {
            matches!(&row.item.body, ItemBody::Tool(call)
                if call.kind == ToolKind::Subagent && call.is_running()
                    && !call.agent.as_ref().is_some_and(|agent| agent.run))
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
        let now = now();
        closed.iter_mut().for_each(|item| item.close(now));
        closed.sort_by_key(|item| item.ordinal);
        closed
    }
}

/// Agents do, and what an agent watches to be told about it.
fn surely_ends(call: &ToolCall) -> bool {
    call.kind == ToolKind::Subagent
        || call.agent.is_some()
        // The first resumed a subagent.
        || matches!(call.name.as_str(), "SendMessage" | "Monitor")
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
        self.unsaved.forget_item(&item.id);
        gate.live_clear(&item.id);
        gate.publish(ThreadChange::Item { item: item.clone() });
        self.crew_saw(&item);
        if item.body.is_open() {
            let row = OpenRow {
                item,
                live: false,
                unsaved: false,
            };
            self.timeline.open.insert(key.to_owned(), row);
        } else {
            self.timeline.open.remove(key);
        }
        if self.follow_rows(self.live.is_some()) {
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

    /// Writes streamed text to the store, and tells who moved on.
    pub(super) async fn flush(&mut self) -> Reply<()> {
        self.flush_text().await?;
        self.flush_crew().await
    }

    async fn flush_text(&mut self) -> Reply<()> {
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

    /// Closes rows whose agent is gone, whatever the store says.
    pub(super) async fn close_rows(&mut self) {
        let items = self.timeline.close_session();
        if !items.is_empty() {
            let closed = Changes {
                items,
                ..Changes::default()
            };
            self.keep(closed).await;
        }
        self.crew.stop_all();
        if self.flush_crew().await.is_err() {
            let stopped = Changes {
                crew: true,
                ..Changes::default()
            };
            self.keep(stopped).await;
        }
        self.crew.clear();
        if self.follow_rows(false) {
            self.keep(Changes::thread()).await;
        }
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
            self.crew_saw(&item);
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
            if item.body.is_open() {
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
        assert_eq!(done.ended_at(None, 9), Some(9));
        assert_eq!(done.ended_at(Some(5), 9), Some(5));
        assert_eq!(tool(ToolStatus::Running).ended_at(Some(5), 9), None);
        let call = ItemBody::Tool(ToolCall {
            status: ToolStatus::Failed,
            ended_at: Some(3),
            ..ToolCall::new("Bash", ToolKind::Command, "ls")
        });
        assert_eq!(call.ended_at(None, 9), Some(3), "the agent knows better");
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
        assert!(closed.iter().all(|item| !item.body.is_open()));
        assert_eq!(timeline.close(false).len(), 4);
        assert!(timeline.open.is_empty());
        assert_eq!(
            (timeline.background_count(), timeline.subagent_count()),
            (0, 0)
        );
    }

    #[test]
    fn what_counts_as_work_left_behind() {
        let mut timeline = Timeline::after(0);
        let put = |timeline: &mut Timeline, key: &str, parent: Option<&str>, body: ItemBody| {
            let item = timeline.item(key, parent, None, body);
            let row = OpenRow {
                item,
                live: false,
                unsaved: false,
            };
            timeline.open.insert(key.to_owned(), row);
        };
        put(&mut timeline, "agent", None, tool(ToolStatus::Running));
        // Left by a subagent that has returned: its row is closed.
        put(
            &mut timeline,
            "nested",
            Some("gone"),
            background(ToolKind::Command),
        );
        assert_eq!(timeline.background_count(), 1);
        put(&mut timeline, "sub", None, background(ToolKind::Subagent));
        put(
            &mut timeline,
            "inside",
            Some("sub"),
            background(ToolKind::Command),
        );
        assert_eq!(timeline.background_count(), 2);
        let began = timeline.open["nested"].item.created_at;
        let nested = timeline.open["nested"].item.id.clone();
        let suspects = |timeline: &Timeline, at| {
            let found = timeline.suspects(at, 1000).into_iter();
            found.map(|(id, _)| id).collect::<Vec<_>>()
        };
        assert_eq!(timeline.working(1000), (2, Some(began + 1000)));
        assert!(suspects(&timeline, began + 999).is_empty());
        assert_eq!(
            suspects(&timeline, began + 1000),
            std::slice::from_ref(&nested)
        );
        // It still counts, and is looked at again later.
        timeline.judge(nested.clone(), Verdict::Works(began + 5000));
        assert_eq!(timeline.working(1000), (2, Some(began + 5000)));
        assert!(suspects(&timeline, began + 4999).is_empty());
        assert_eq!(
            suspects(&timeline, began + 5000),
            std::slice::from_ref(&nested)
        );
        // Of a server, only the subagent is left.
        timeline.judge(nested, Verdict::Server);
        assert_eq!(timeline.working(1000), (1, None));
        assert!(suspects(&timeline, Millis::MAX).is_empty());
        assert_eq!(timeline.background_count(), 2);
        // What an agent watches is work for as long as it lasts.
        let mut watched = background(ToolKind::Command);
        if let ItemBody::Tool(call) = &mut watched {
            call.name = "Monitor".into();
        }
        put(&mut timeline, "watched", None, watched);
        assert_eq!(timeline.working(1000), (2, None));
        assert!(suspects(&timeline, Millis::MAX).is_empty());
    }
}

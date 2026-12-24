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

    /// Keys are only unique within one session.
    pub fn forget_keys(&mut self) {
        self.places.clear();
        self.open.clear();
        self.flush_at = None;
    }

    pub fn new_item(&mut self, turn: Option<&TurnId>, body: ItemBody) -> Item {
        self.last_ordinal += 1;
        Item {
            id: new_id("item").into(),
            turn_id: turn.cloned(),
            parent_id: None,
            ordinal: self.last_ordinal,
            created_at: now(),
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
        if let Some(place) = self.places.get(key).cloned() {
            return Item {
                id: place.id,
                turn_id: place.turn_id,
                parent_id: place.parent_id,
                ordinal: place.ordinal,
                created_at: place.created_at,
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
        };
        self.places.insert(key.to_owned(), place);
        item
    }

    /// Closes the rows still open and returns them. With `keep_background`, those of a
    /// subagent whose call already returned stay open: its work goes on.
    pub fn close(&mut self, keep_background: bool) -> Vec<Item> {
        let open: Vec<ItemId> = self.open.values().map(|row| row.item.id.clone()).collect();
        let background = |item: &Item| {
            let parent = item.parent_id.as_ref();
            keep_background && parent.is_some_and(|parent| !open.contains(parent))
        };
        let (keep, done): (HashMap<_, _>, HashMap<_, _>) = std::mem::take(&mut self.open)
            .into_iter()
            .partition(|(_, row)| background(&row.item));
        self.open = keep;
        let mut closed: Vec<Item> = done.into_values().map(|row| row.item).collect();
        closed.iter_mut().for_each(|item| close(&mut item.body));
        closed.sort_by_key(|item| item.ordinal);
        closed
    }
}

pub(super) fn is_open(body: &ItemBody) -> bool {
    match body {
        ItemBody::Assistant { streaming, .. } | ItemBody::Reasoning { streaming, .. } => *streaming,
        ItemBody::Tool(call) => call.status == ToolStatus::Running,
        _ => false,
    }
}

pub(super) fn close(body: &mut ItemBody) {
    match body {
        ItemBody::Assistant { streaming, .. } | ItemBody::Reasoning { streaming, .. } => {
            *streaming = false;
        }
        ItemBody::Tool(call) if call.status == ToolStatus::Running => {
            call.status = ToolStatus::Cancelled;
            call.ended_at.get_or_insert_with(now);
        }
        _ => {}
    }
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
        let mut replaced = false;
        match &mut row.item.body {
            ItemBody::Assistant { text: known, .. } | ItemBody::Reasoning { text: known, .. } => {
                known.push_str(text);
            }
            ItemBody::Tool(call) => {
                call.output.push_str(text);
                // Not at the limit itself: every later piece would then rewrite the row.
                replaced = call.output.len() > 2 * limits::OUTPUT && limits::output(call);
            }
            _ => return Ok(()),
        }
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
        let rows = self.timeline.close(false);
        self.save_rows(rows).await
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
            name: "Bash".into(),
            kind: ToolKind::Command,
            title: "ls".into(),
            status,
            input: serde_json::Value::Null,
            output: String::new(),
            output_truncated: false,
            exit_code: None,
            changes: Vec::new(),
            ended_at: None,
        })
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
        let child = timeline.item("b", Some("a"), None, ItemBody::Compacted);
        let again = timeline.item("a", None, Some(&"t2".into()), tool(ToolStatus::Completed));
        assert_eq!((first.ordinal, child.ordinal, again.ordinal), (8, 9, 8));
        assert_eq!((&again.id, again.turn_id), (&first.id, first.turn_id));
        assert_eq!(child.parent_id, Some(first.id));
    }

    #[test]
    fn background_subagents_outlive_a_turn_but_not_their_agent() {
        let mut timeline = Timeline::default();
        timeline.put("foreground", None, tool(ToolStatus::Running));
        timeline.put("inside", Some("foreground"), tool(ToolStatus::Running));
        timeline.put("background", None, tool(ToolStatus::Completed));
        timeline.put(
            "still at work",
            Some("background"),
            tool(ToolStatus::Running),
        );
        let closed = timeline.close(true);
        assert_eq!(closed.len(), 2);
        assert!(closed[0].ordinal < closed[1].ordinal);
        assert!(closed.iter().all(|item| !is_open(&item.body)));
        assert_eq!(timeline.close(false).len(), 1);
        assert!(timeline.open.is_empty());
    }
}

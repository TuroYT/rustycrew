//! The items of a turn, whole or as they are written, and the rows they make.

use super::*;

impl Machine {
    pub(super) fn row_key(params: &Value) -> Option<String> {
        let turn = params["turnId"].as_str()?;
        let item = params["itemId"]
            .as_str()
            .or(params["item"]["id"].as_str())?;
        Some(format!("{turn}/{item}"))
    }

    pub(super) fn item_started(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        if params["item"]["type"] == "userMessage" {
            return self.user_message(&params["item"]);
        }
        if self.note_agents(params, false) || self.note_plan(&key, &params["item"], false) {
            return;
        }
        self.note_patch(&key, &params["item"]);
        match items::shape(&params["item"], &self.root, false, now()) {
            Shape::Text { thought, text } => {
                let mut row = TextRow {
                    thought,
                    text,
                    shown: false,
                };
                self.show_text(&key, &mut row);
                self.rows.insert(key, Row::Text(row));
            }
            Shape::Tool(call) => {
                self.item(&key, ItemBody::Tool((*call).clone()));
                self.rows.insert(key, Row::Tool(call));
            }
            Shape::Compacted => {
                let before = self.meter.used();
                self.item(&key, compacted(CompactState::Running, before));
                self.rows.insert(key, Row::Compacting(before));
            }
            Shape::Ignore => {}
        }
    }

    pub(super) fn item_completed(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        if self.note_agents(params, true) || self.note_plan(&key, &params["item"], true) {
            return;
        }
        self.patches.remove(&key);
        let before = self.rows.remove(&key);
        match items::shape(&params["item"], &self.root, true, now()) {
            Shape::Text { thought, text } => {
                let before = match before {
                    Some(Row::Text(row)) => Some(row),
                    _ => None,
                };
                let shown = before.as_ref().is_some_and(|row| row.shown);
                let text = if text.is_empty() {
                    before.map(|row| row.text).unwrap_or_default()
                } else {
                    text
                };
                if !text.trim().is_empty() || shown {
                    let row = TextRow {
                        thought,
                        text,
                        shown: true,
                    };
                    self.item(&key, text_body(&row, false));
                }
            }
            Shape::Tool(mut call) => {
                if let Some(Row::Tool(before)) = before {
                    // The streamed output stands when the final item brings none.
                    if call.output.is_empty() {
                        call.output = before.output;
                        call.output_truncated = before.output_truncated;
                    }
                }
                self.item(&key, ItemBody::Tool(*call));
            }
            Shape::Compacted => {
                let tokens = match before {
                    Some(Row::Compacting(tokens)) => tokens,
                    _ => None,
                };
                self.item(&key, compacted(CompactState::Done, tokens));
            }
            Shape::Ignore => {}
        }
    }

    /// The first text makes the row appear, the next ones are appended.
    pub(super) fn show_text(&mut self, key: &str, row: &mut TextRow) {
        if !row.shown && !row.text.is_empty() {
            row.shown = true;
            self.item(key, text_body(row, true));
        }
    }

    pub(super) fn text_delta(&mut self, params: &Value, thought: bool) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        let Some(delta) = params["delta"].as_str().filter(|delta| !delta.is_empty()) else {
            return;
        };
        self.append_text(&key, thought, delta);
    }

    pub(super) fn append_text(&mut self, key: &str, thought: bool, delta: &str) {
        let row = self.rows.entry(key.to_owned()).or_insert_with(|| {
            Row::Text(TextRow {
                thought,
                text: String::new(),
                shown: false,
            })
        });
        let Row::Text(row) = row else { return };
        row.text.push_str(delta);
        let event = if row.shown {
            AgentEvent::Append {
                key: key.to_owned(),
                text: delta.to_owned(),
            }
        } else {
            row.shown = true;
            AgentEvent::Item {
                key: key.to_owned(),
                parent: None,
                body: text_body(row, true),
            }
        };
        self.emit(event);
    }

    /// Summaries of a thought are separate paragraphs.
    pub(super) fn part_added(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        if matches!(self.rows.get(&key), Some(Row::Text(row)) if !row.text.is_empty() && !row.text.ends_with("\n\n"))
        {
            self.append_text(&key, true, "\n\n");
        }
    }

    pub(super) fn output_delta(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        let Some(delta) = params["delta"].as_str() else {
            return;
        };
        let Some(Row::Tool(call)) = self.rows.get_mut(&key) else {
            return;
        };
        let delta = crate::text::plain(delta);
        let room = MAX_OUTPUT.saturating_sub(call.output.len());
        let kept = fit(&delta, room);
        if kept.len() < delta.len() {
            // The final item carries the output cut in the middle.
            call.output_truncated = true;
        }
        if kept.is_empty() {
            return;
        }
        call.output.push_str(kept);
        let text = kept.to_owned();
        self.emit(AgentEvent::Append { key, text });
    }

    pub(super) fn patch_updated(&mut self, params: &Value) {
        let Some(key) = Self::row_key(params) else {
            return;
        };
        self.note_patch(&key, params);
        let changes = patch::changes(&params["changes"], &self.root);
        let Some(Row::Tool(call)) = self.rows.get_mut(&key) else {
            return;
        };
        call.title = patch::title(&changes);
        call.changes = changes;
        let body = ItemBody::Tool((**call).clone());
        self.item(&key, body);
    }
}

pub(super) fn text_body(row: &TextRow, streaming: bool) -> ItemBody {
    let text = row.text.clone();
    if row.thought {
        ItemBody::Reasoning { text, streaming }
    } else {
        ItemBody::Assistant { text, streaming }
    }
}

/// The longest start of `text` that fits in `max` bytes.
pub(super) fn fit(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

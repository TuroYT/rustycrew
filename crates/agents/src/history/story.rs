//! A past conversation, put together while it is read: its first message and its most recent
//! part, however long it is.

use crate::PromptImage;
use rustycrew_proto::*;
use std::collections::VecDeque;

const MAX_ROWS: usize = 4_000;
/// Of text and images.
const MAX_BYTES: usize = 48 * 1024 * 1024;

/// One message of the user and all that followed it.
#[derive(Debug)]
pub struct PastTurn {
    pub started_at: Millis,
    pub ended_at: Millis,
    /// The user stopped it.
    pub interrupted: bool,
    pub rows: Vec<PastRow>,
}

#[derive(Clone, Debug)]
pub struct PastRow {
    pub at: Millis,
    pub ended_at: Millis,
    pub body: ItemBody,
    /// Sent with the message.
    pub images: Vec<PromptImage>,
}

/// Names a row while the story goes on, also after it was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place(usize);

/// A row that never was.
const PASSED_OVER: Place = Place(usize::MAX);

struct Row {
    turn: usize,
    bytes: usize,
    row: PastRow,
}

#[derive(Clone, Copy)]
struct Span {
    started_at: Millis,
    ended_at: Millis,
    interrupted: bool,
}

pub(crate) struct Story<'a> {
    trim: &'a dyn Fn(&mut ItemBody),
    /// Turns that began earlier are passed over.
    since: Millis,
    max_rows: usize,
    max_bytes: usize,
    spans: Vec<Span>,
    rows: VecDeque<Row>,
    /// Rows left out before the first of `rows`.
    before: usize,
    /// Messages among them, without `first`.
    unsaid: usize,
    first: Option<Row>,
    bytes: usize,
    now: Millis,
}

impl<'a> Story<'a> {
    pub fn new(trim: &'a dyn Fn(&mut ItemBody), since: Millis) -> Self {
        Self {
            since,
            ..Self::within(trim, MAX_ROWS, MAX_BYTES)
        }
    }

    fn within(trim: &'a dyn Fn(&mut ItemBody), max_rows: usize, max_bytes: usize) -> Self {
        Self {
            trim,
            since: Millis::MIN,
            max_rows,
            max_bytes,
            spans: Vec::new(),
            rows: VecDeque::new(),
            before: 0,
            unsaid: 0,
            first: None,
            bytes: 0,
            now: 0,
        }
    }

    /// What follows happened then. Records are not always in order: time never goes back.
    pub fn at(&mut self, date: Option<Millis>) {
        self.now = date.unwrap_or_default().max(self.now);
        if let Some(span) = self.spans.last_mut() {
            span.ended_at = self.now;
        }
    }

    pub fn turns(&self) -> usize {
        self.spans.len()
    }

    /// A message that starts a turn.
    pub fn prompt(&mut self, text: String, images: Vec<PromptImage>) {
        // The time up to it was the user's.
        if let Some(span) = self.spans.last_mut() {
            span.ended_at = self
                .rows
                .back()
                .map_or(span.ended_at, |last| last.row.ended_at);
        }
        self.begin();
        self.user(text, MessageState::Sent, images);
    }

    /// A message sent while the agent was at work.
    pub fn steer(&mut self, text: String, images: Vec<PromptImage>) {
        self.user(text, MessageState::Read, images);
    }

    fn is_passed_over(&self) -> bool {
        self.spans
            .last()
            .is_some_and(|span| span.started_at < self.since)
    }

    fn begin(&mut self) {
        self.spans.push(Span {
            started_at: self.now,
            ended_at: self.now,
            interrupted: false,
        });
    }

    fn user(&mut self, text: String, state: MessageState, images: Vec<PromptImage>) {
        let body = ItemBody::User {
            text,
            attachments: Vec::new(),
            comments: Vec::new(),
            state,
            fresh: false,
        };
        self.add(body, images);
    }

    pub fn push(&mut self, body: ItemBody) -> Place {
        self.add(body, Vec::new())
    }

    fn add(&mut self, mut body: ItemBody, images: Vec<PromptImage>) -> Place {
        if self.spans.is_empty() {
            self.begin();
        }
        if self.is_passed_over() {
            return PASSED_OVER;
        }
        (self.trim)(&mut body);
        let row = PastRow {
            at: self.now,
            ended_at: self.now,
            body,
            images,
        };
        let row = Row {
            turn: self.spans.len() - 1,
            bytes: weight(&row),
            row,
        };
        self.bytes += row.bytes;
        self.rows.push_back(row);
        let place = Place(self.before + self.rows.len() - 1);
        self.leave_out();
        place
    }

    /// Changes a row that is still kept. It is complete from now on.
    pub fn complete(&mut self, place: Place, change: impl FnOnce(&mut ItemBody)) {
        let Some(kept) = place.0.checked_sub(self.before) else {
            return;
        };
        let Some(row) = self.rows.get_mut(kept) else {
            return;
        };
        change(&mut row.row.body);
        (self.trim)(&mut row.row.body);
        row.row.ended_at = self.now;
        let bytes = weight(&row.row);
        self.bytes = self.bytes - row.bytes + bytes;
        row.bytes = bytes;
        self.leave_out();
    }

    pub fn interrupted(&mut self) {
        if let Some(span) = self.spans.last_mut() {
            span.interrupted = true;
        }
    }

    fn leave_out(&mut self) {
        while self.rows.len() > 1
            && (self.rows.len() > self.max_rows || self.bytes > self.max_bytes)
        {
            let Some(row) = self.rows.pop_front() else {
                return;
            };
            self.before += 1;
            self.bytes -= row.bytes;
            match row.row.body {
                ItemBody::User { .. } if self.first.is_none() => self.first = Some(row),
                ItemBody::User { .. } | ItemBody::Assistant { .. } => self.unsaid += 1,
                _ => {}
            }
        }
    }

    pub fn finish(mut self) -> Vec<PastTurn> {
        let missing = self.before > usize::from(self.first.is_some());
        let left_out = missing.then(|| self.explain());
        let mut turns: Vec<(usize, PastTurn)> = Vec::new();
        let start = self.first.take().into_iter().chain(left_out);
        for Row { turn, mut row, .. } in start.chain(self.rows) {
            close(&mut row);
            match turns.last_mut() {
                Some((last, open)) if *last == turn => open.rows.push(row),
                _ => {
                    let span = self.spans[turn];
                    turns.push((
                        turn,
                        PastTurn {
                            started_at: span.started_at,
                            ended_at: span.ended_at,
                            interrupted: span.interrupted,
                            rows: vec![row],
                        },
                    ));
                }
            }
        }
        turns.into_iter().map(|(_, turn)| turn).collect()
    }

    /// The first message, and the numbered rows after it that are kept, as they are now. The
    /// message has number 0.
    pub fn rows(mut self) -> (Option<String>, Vec<(i64, PastRow)>) {
        let before = self.before;
        let mut rows: Vec<(i64, PastRow)> = self
            .rows
            .into_iter()
            .enumerate()
            .map(|(at, row)| ((before + at) as i64, row.row))
            .collect();
        let is_first = |row: &PastRow| matches!(row.body, ItemBody::User { .. });
        let first = match self.first.take() {
            Some(first) => Some(first.row),
            None if rows
                .first()
                .is_some_and(|(at, row)| *at == 0 && is_first(row)) =>
            {
                Some(rows.remove(0).1)
            }
            None => None,
        };
        let prompt = first.and_then(|row| match row.body {
            ItemBody::User { text, .. } => Some(text),
            _ => None,
        });
        (prompt, rows)
    }

    /// The row that stands for those left out.
    fn explain(&self) -> Row {
        let what = match self.unsaid {
            0 => "Earlier steps were not imported.".to_owned(),
            1 => "1 earlier message was not imported.".to_owned(),
            count => format!("{count} earlier messages were not imported."),
        };
        let (turn, at) = match (&self.first, self.rows.front()) {
            (Some(first), _) => (first.turn, first.row.at),
            (None, Some(row)) => (row.turn, row.row.at),
            (None, None) => (0, self.now),
        };
        let text = format!(
            "{what} This thread keeps the first message and the most recent history. The original session is unchanged."
        );
        Row {
            turn,
            bytes: 0,
            row: PastRow {
                at,
                ended_at: at,
                body: ItemBody::Notice {
                    level: NoticeLevel::Info,
                    text,
                },
                images: Vec::new(),
            },
        }
    }
}

/// Nothing runs in a conversation of the past.
fn close(row: &mut PastRow) {
    if let ItemBody::Tool(call) = &mut row.body {
        if call.is_running() {
            call.status = if call.background {
                ToolStatus::Completed
            } else {
                ToolStatus::Cancelled
            };
        }
        call.background = false;
        call.ended_at = Some(row.ended_at);
    }
}

/// About what a row takes in memory.
fn weight(row: &PastRow) -> usize {
    let text = match &row.body {
        ItemBody::User { text, .. }
        | ItemBody::Assistant { text, .. }
        | ItemBody::Reasoning { text, .. }
        | ItemBody::Notice { text, .. } => text.len(),
        ItemBody::Plan { markdown } => markdown.len(),
        ItemBody::Tool(call) => {
            let patches = call
                .changes
                .iter()
                .filter_map(|change| change.patch.as_ref());
            call.output.len() + weight_of(&call.input) + patches.map(String::len).sum::<usize>()
        }
        _ => 0,
    };
    let images = row.images.iter().map(|image| image.data.len());
    size_of::<Row>() + text + images.sum::<usize>()
}

fn weight_of(value: &serde_json::Value) -> usize {
    use serde_json::Value;
    size_of::<Value>()
        + match value {
            Value::String(text) => text.len(),
            Value::Array(values) => values.iter().map(weight_of).sum(),
            Value::Object(fields) => fields
                .iter()
                .map(|(name, value)| name.len() + weight_of(value))
                .sum(),
            _ => 0,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str) -> ItemBody {
        ItemBody::Assistant {
            text: text.into(),
            streaming: false,
        }
    }

    fn texts(turns: &[PastTurn]) -> Vec<Vec<String>> {
        let text = |row: &PastRow| match &row.body {
            ItemBody::User { text, .. } => format!("> {text}"),
            ItemBody::Assistant { text, .. } => text.clone(),
            ItemBody::Notice { text, .. } => {
                format!("({})", text.split(" was").next().unwrap_or_default())
            }
            _ => "tool".into(),
        };
        let turns = turns.iter();
        turns
            .map(|turn| turn.rows.iter().map(text).collect())
            .collect()
    }

    /// Two turns of a message and two answers.
    fn told(max_rows: usize) -> Vec<Vec<String>> {
        let mut story = Story::within(&|_| {}, max_rows, usize::MAX);
        for turn in ["a", "b"] {
            story.prompt(turn.into(), Vec::new());
            story.push(said("1"));
            story.push(said("2"));
        }
        texts(&story.finish())
    }

    #[test]
    fn the_first_message_and_the_end_are_kept() {
        assert_eq!(told(6), [["> a", "1", "2"], ["> b", "1", "2"]]);
        // Only the message left its place, and it is the one that is kept.
        assert_eq!(told(5), told(6));
        assert_eq!(told(4)[0], ["> a", "(1 earlier message)", "2"]);
        // The answers of the second turn alone: its own message is among those left out.
        let short = told(1);
        assert_eq!(short.len(), 2);
        assert_eq!(short[1], ["2"]);
        assert!(short[0][1].starts_with("(4 earlier messages"));
    }

    #[test]
    fn bytes_count_too_and_one_row_always_stays() {
        let mut story = Story::within(&|_| {}, 9, 1);
        story.prompt("a".repeat(100), Vec::new());
        assert_eq!(story.rows.len(), 1);
        let place = story.push(said("b"));
        assert_eq!(story.rows.len(), 1);
        story.push(said("c"));
        // Left out meanwhile: there is nothing to change.
        story.complete(place, |_| panic!("the row is gone"));
        assert_eq!(texts(&story.finish())[0].len(), 3);
    }

    #[test]
    fn only_turns_since_a_date_are_kept_and_counted() {
        let told = |since, max_rows| {
            let mut story = Story {
                since,
                ..Story::within(&|_| {}, max_rows, usize::MAX)
            };
            for (at, turn) in [(10, "a"), (20, "b")] {
                story.at(Some(at));
                story.prompt(turn.into(), Vec::new());
                let place = story.push(said("1"));
                story.at(Some(at + 5));
                story.complete(place, |_| assert!(at >= since, "it was passed over"));
            }
            texts(&story.finish())
        };
        let whole = [["> a", "1"], ["> b", "1"]];
        assert_eq!(told(10, 9), whole);
        assert_eq!(told(11, 9), whole[1..]);
        assert_eq!(told(20, 9), whole[1..]);
        // What was passed over leaves its room to the rest, and nothing is said of it.
        assert_eq!(told(20, 2), whole[1..]);
        assert_eq!(told(20, 1)[0], ["> b", "1"]);
        assert!(told(21, 9).is_empty());
    }

    #[test]
    fn an_empty_story_has_no_turns() {
        assert!(Story::new(&|_| {}, 0).finish().is_empty());
    }

    #[test]
    fn dates_and_open_calls() {
        let mut story = Story::new(&|_| {}, 0);
        story.at(Some(10));
        story.prompt("a".into(), Vec::new());
        story.at(Some(20));
        let call = |background| {
            ItemBody::Tool(ToolCall {
                background,
                ..ToolCall::new("Bash", ToolKind::Command, "ls")
            })
        };
        story.push(call(false));
        story.push(call(true));
        story.at(Some(15));
        story.interrupted();
        story.at(Some(90));
        story.prompt("b".into(), Vec::new());
        let turns = story.finish();
        assert_eq!((turns[0].started_at, turns[0].ended_at), (10, 20));
        assert_eq!((turns[1].started_at, turns[1].ended_at), (90, 90));
        assert_eq!([turns[0].interrupted, turns[1].interrupted], [true, false]);
        let status = |row: &PastRow| match &row.body {
            ItemBody::Tool(call) => (call.status, call.background, call.ended_at),
            _ => panic!("not a call"),
        };
        assert_eq!(
            status(&turns[0].rows[1]),
            (ToolStatus::Cancelled, false, Some(20))
        );
        assert_eq!(
            status(&turns[0].rows[2]),
            (ToolStatus::Completed, false, Some(20))
        );
    }
}

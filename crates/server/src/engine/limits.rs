//! Keeps single rows small enough to store, send and render.

use rustycrew_proto::*;
use serde::Serialize;
use serde_json::Value;
use std::io;

/// Most bytes of tool output kept.
pub(super) const OUTPUT: usize = 64 * 1024;
/// Most bytes of one text inside a tool's input.
const INPUT_TEXT: usize = 16 * 1024;
/// Most bytes of one file's patch. A cut patch would be a wrong one, so it goes entirely.
const PATCH: usize = 256 * 1024;
/// Most bytes of the patches of one row together. The last ones go first.
const PATCHES: usize = 1024 * 1024;
/// Most bytes of the rows of one page, as JSON. An encrypted connection carries messages of
/// 8 MiB, and the rest of a [`ThreadView`] needs its share.
const PAGE: usize = 5 * 1024 * 1024;
const CUT: &str = "\n[… cut …]\n";

/// Keeps the beginning and, mostly, the end: that is where commands say what failed.
/// `None` when `text` is short enough.
pub(super) fn cut_middle(text: &str, limit: usize) -> Option<String> {
    if text.len() <= limit {
        return None;
    }
    let head = text.floor_char_boundary(limit / 4);
    let tail = text.ceil_char_boundary(text.len() - limit * 3 / 4);
    Some([&text[..head], CUT, &text[tail..]].concat())
}

/// Shortens what a command printed. Returns whether something was cut.
pub(super) fn output(body: &mut ItemBody) -> bool {
    let printed = match body {
        ItemBody::Tool(call) => &mut call.output,
        ItemBody::Setup { output, .. } => output,
        _ => return false,
    };
    let Some(short) = cut_middle(printed, OUTPUT) else {
        return false;
    };
    *printed = short;
    if let ItemBody::Tool(call) = body {
        call.output_truncated = true;
    }
    true
}

pub(super) fn body(body: &mut ItemBody) {
    output(body);
    if let ItemBody::Tool(call) = body {
        input(&mut call.input);
        for change in &mut call.changes {
            change.patch.take_if(|patch| patch.len() > PATCH);
        }
        let mut room = PATCHES;
        for change in &mut call.changes {
            let size = change.patch.as_ref().map_or(0, String::len);
            match room.checked_sub(size) {
                Some(left) => room = left,
                None => change.patch = None,
            }
        }
    }
}

/// Leaves the newest rows of a page that can be sent at once, and at least one. Returns whether
/// some went.
pub(crate) fn page(items: &mut Vec<Item>) -> bool {
    let mut room = PAGE;
    let fits = |item: &&Item| {
        let left = room.checked_sub(encoded_size(item));
        room = left.unwrap_or(0);
        left.is_some()
    };
    let kept = items.iter().rev().take_while(fits).count();
    let gone = items.len() - kept.max(1).min(items.len());
    items.drain(..gone);
    gone > 0
}

/// Most bytes of the crew of a thread, as JSON: of those with everything, and of all.
const CREW_WHOLE: usize = 1024 * 1024;
const CREW: usize = 3 * CREW_WHOLE / 2;

/// Makes the crew of a thread small enough to be sent with it. Those who worked long ago lose
/// their texts first, then they are left out. Their work can be asked for all the same.
pub(crate) fn crew(crew: &mut Crew) {
    // One more for the comma.
    let mut used: usize = crew.runs.iter().map(|run| encoded_size(run) + 1).sum();
    let mut kept = 0;
    for member in crew.members.iter_mut().rev() {
        let mut size = encoded_size(member) + 1;
        if used + size > CREW_WHOLE && member.state.is_over() {
            member.prompt = None;
            member.result = None;
            member.actions.clear();
            size = encoded_size(member) + 1;
        }
        used += size;
        if used > CREW {
            break;
        }
        kept += 1;
    }
    let gone = crew.members.len() - kept;
    crew.members.drain(..gone);
}

/// How long the JSON of a value is, without making it.
fn encoded_size(value: &impl Serialize) -> usize {
    struct Count(usize);
    impl io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // What cannot be encoded fails where it is sent.
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

fn input(value: &mut Value) {
    match value {
        Value::String(text) => {
            if let Some(short) = cut_middle(text, INPUT_TEXT) {
                *text = short;
            }
        }
        Value::Array(values) => values.iter_mut().for_each(input),
        Value::Object(fields) => fields.values_mut().for_each(input),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_goes_between_characters() {
        assert_eq!(cut_middle("", 8), None);
        assert_eq!(cut_middle("12345678", 8), None);
        assert_eq!(
            cut_middle("123456789", 8),
            Some(format!("12{CUT}456789")),
            "one byte over"
        );
        // Both cuts fall inside a two-byte character.
        let text = "1é345é78";
        assert_eq!(text.len(), 10);
        assert_eq!(cut_middle(text, 8), Some(format!("1{CUT}45é78")));
        let text = "éééééé";
        assert_eq!(cut_middle(text, 4), Some(format!("{CUT}é")));
    }

    #[test]
    fn nested_input_and_large_patches() {
        let long = "x".repeat(INPUT_TEXT + 1);
        let mut value = serde_json::json!({ "a": [long, 1], "b": "short" });
        input(&mut value);
        assert!(value["a"][0].as_str().unwrap().contains(CUT));
        assert_eq!((&value["a"][1], &value["b"]), (&1.into(), &"short".into()));
    }

    fn row(ordinal: i64, text: usize) -> Item {
        Item {
            id: ordinal.to_string().into(),
            turn_id: None,
            parent_id: None,
            ordinal,
            created_at: 0,
            ended_at: None,
            body: ItemBody::Reasoning {
                text: "é".repeat(text / 2),
                streaming: false,
            },
        }
    }

    #[test]
    fn the_patches_of_a_row_have_a_limit_together() {
        let change = |size: usize| FileChange {
            path: "a".into(),
            kind: ChangeKind::Modified,
            patch: Some("x".repeat(size)),
        };
        let sizes = [PATCH, PATCH + 1, PATCH, PATCH, PATCH, 0, 1];
        let mut call = ToolCall::new("Edit", ToolKind::Edit, "a");
        call.changes = sizes.map(change).into();
        let mut call = ItemBody::Tool(call);
        body(&mut call);
        let ItemBody::Tool(call) = call else {
            panic!("{call:?}")
        };
        let kept: Vec<bool> = call.changes.iter().map(|c| c.patch.is_some()).collect();
        assert_eq!(kept, [true, false, true, true, true, true, false]);
    }

    #[test]
    fn a_large_crew_loses_its_oldest_texts_first() {
        let members = |count: u32| {
            let member = |index| {
                let id = CrewId {
                    row: "row".into(),
                    index: Some(index),
                };
                CrewMember {
                    prompt: Some("é".repeat(CREW_PREVIEW_CHARS)),
                    state: CrewState::Done,
                    ..CrewMember::new(id, "Someone", 1)
                }
            };
            Crew::new(Vec::new(), (0..count).map(member).collect())
        };
        let mut few = members(170);
        crew(&mut few);
        assert_eq!(few, members(170));

        let mut many = members(1_500);
        crew(&mut many);
        assert_eq!(many.members.len(), 1_500);
        assert!(many.members[0].prompt.is_none());
        assert!(many.members[1_499].prompt.is_some());

        let mut crowd = members(20_000);
        crew(&mut crowd);
        assert!(crowd.members.len() < 20_000 && encoded_size(&crowd) <= CREW + 1024);
        assert_eq!(crowd.members.last().unwrap().id.index, Some(19_999));
        crew(&mut Crew::default());
    }

    #[test]
    fn a_page_keeps_its_newest_rows() {
        let size = encoded_size(&row(1, 1000));
        assert_eq!(size, serde_json::to_vec(&row(1, 1000)).unwrap().len());

        let mut none = Vec::new();
        assert!(!page(&mut none));
        let mut one = vec![row(1, PAGE + 2)];
        assert!(!page(&mut one), "one row always goes");
        let mut two = vec![row(1, 2), row(2, PAGE + 2)];
        assert!(page(&mut two));
        assert_eq!(two[0].ordinal, 2);

        let half = PAGE / 2 - encoded_size(&row(1, 0));
        let mut full = vec![row(1, 2), row(2, half), row(3, half)];
        assert!(page(&mut full));
        assert_eq!(full.len(), 2, "exactly full");
        full.push(row(4, 2));
        assert!(page(&mut full));
        let left: Vec<i64> = full.iter().map(|item| item.ordinal).collect();
        assert_eq!(left, [3, 4]);
    }
}

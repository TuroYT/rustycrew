//! What the user took back. Going back to an earlier message in Claude Code starts a new
//! branch, and leaves the old one in the file: each record names the one before it.

use crate::history::Lines;
use memchr::memmem;
use serde::Deserialize;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    io::{self, BufRead},
    path::Path,
};
use uuid::Uuid;

/// The fields of a record that say where it belongs. The others are passed over, which is
/// much faster than reading them.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Link<'a> {
    #[serde(default)]
    uuid: Option<Uuid>,
    /// `Some(None)` at the start of a conversation, `None` where nothing is said.
    #[serde(default, deserialize_with = "given")]
    parent_uuid: Option<Option<Uuid>>,
    #[serde(default)]
    logical_parent_uuid: Option<Uuid>,
    #[serde(default, rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(default, borrow)]
    subtype: Option<Cow<'a, str>>,
    #[serde(default)]
    is_sidechain: bool,
    #[serde(default)]
    is_meta: bool,
    #[serde(default)]
    is_compact_summary: bool,
}

fn given<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Option<Uuid>>, D::Error> {
    Option::deserialize(from).map(Some)
}

/// Where a record is in the tree.
#[derive(Clone, Copy)]
struct Knot {
    /// The one before it, by its number.
    before: Option<usize>,
    /// The user wrote it.
    said: bool,
}

/// The records that are no longer part of the conversation, empty for most files.
pub(super) fn taken_back(path: &Path) -> io::Result<HashSet<Uuid>> {
    find(&mut Lines::open(path, 0)?)
}

fn find<R: BufRead>(lines: &mut Lines<R>) -> io::Result<HashSet<Uuid>> {
    // Quotes inside a text are escaped, so this cannot come from one.
    let result = memmem::Finder::new(br#""type":"tool_result""#);
    let mut numbers: HashMap<Uuid, usize> = HashMap::new();
    let mut knots: Vec<Knot> = Vec::new();
    // The newest record of the conversation itself, and its newest message.
    let (mut previous, mut end) = (None, None);
    while let Some(line) = lines.next()? {
        let Ok(link) = serde_json::from_slice::<Link>(line) else {
            continue;
        };
        let Some(id) = link.uuid.filter(|id| !numbers.contains_key(id)) else {
            continue;
        };
        let number = knots.len();
        let is_message = matches!(&*link.kind, "user" | "assistant");
        let starts_over =
            link.subtype.as_deref() == Some("compact_boundary") || link.is_compact_summary;
        let known = |id: Option<Uuid>| numbers.get(&id?).copied();
        let before = known(link.parent_uuid.flatten()).or_else(|| match link.parent_uuid {
            // The first message, or another one in its place.
            Some(None) if !starts_over => None,
            // What is before it is not told: it is what the file has before it.
            _ => known(link.logical_parent_uuid).or(previous),
        });
        let said = link.kind == "user"
            && !link.is_meta
            && !link.is_sidechain
            && !link.is_compact_summary
            && result.find(line).is_none();
        knots.push(Knot { before, said });
        numbers.insert(id, number);
        if !link.is_sidechain {
            previous = Some(number);
            end = if is_message { previous } else { end };
        }
    }
    let gone = off_the_way(&knots, end);
    numbers.retain(|_, number| gone[*number]);
    Ok(numbers.into_keys().collect())
}

/// Which knots hang from a message that is not on the way from the start to `end`. Answers to
/// calls made together, among others, hang beside the way and still count.
fn off_the_way(knots: &[Knot], end: Option<usize>) -> Vec<bool> {
    let mut on_the_way = vec![false; knots.len()];
    let mut at = end;
    // What is before always has a lower number, so this ends.
    while let Some(number) = at {
        on_the_way[number] = true;
        at = knots[number].before;
    }
    let mut gone = vec![false; knots.len()];
    if end.is_none() {
        return gone;
    }
    for (number, knot) in knots.iter().enumerate() {
        gone[number] =
            !on_the_way[number] && (knot.said || knot.before.is_some_and(|before| gone[before]));
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::io::Write;

    fn id(name: char) -> Uuid {
        Uuid::from_u128(name.into())
    }

    /// A record called `name` that comes after `before`: `-` for none.
    fn record(kind: &str, name: char, before: char) -> Value {
        let before = (before != '-').then(|| id(before));
        json!({"type": kind, "uuid": id(name), "parentUuid": before,
            "message": {"content": "the \"type\":\"tool_result\" of it"}})
    }

    fn user(name: char, before: char) -> Value {
        record("user", name, before)
    }

    fn agent(name: char, before: char) -> Value {
        record("assistant", name, before)
    }

    fn with(mut record: Value, fields: Value) -> Value {
        let fields = fields.as_object().unwrap().clone();
        record.as_object_mut().unwrap().extend(fields);
        record
    }

    fn result(name: char, before: char) -> Value {
        let content = json!({"content": [{"type": "tool_result", "content": "x"}]});
        with(user(name, before), json!({ "message": content }))
    }

    /// The names of what was taken back.
    fn gone(records: &[Value]) -> String {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        for record in records {
            writeln!(file, "{record}").unwrap();
        }
        let gone = taken_back(file.path()).unwrap();
        let mut names: Vec<char> = gone
            .into_iter()
            .map(|id| char::from_u32(id.as_u128() as u32).unwrap())
            .collect();
        names.sort_unstable();
        names.into_iter().collect()
    }

    #[test]
    fn a_message_taken_back_goes_with_what_followed_it() {
        let start = [user('a', '-'), agent('b', 'a')];
        let wrong = [user('c', 'b'), agent('d', 'c'), result('x', 'd')];
        let right = [user('e', 'b'), agent('f', 'e')];
        assert_eq!(gone(&start), "");
        assert_eq!(gone(&[&start[..], &wrong].concat()), "");
        assert_eq!(gone(&[&start[..], &wrong, &right].concat()), "cdx");
        // The first message of all.
        let other = [user('g', '-'), agent('h', 'g')];
        assert_eq!(gone(&[&start[..], &wrong, &other].concat()), "abcdx");
        assert_eq!(gone(&[]), "");
    }

    #[test]
    fn answers_to_calls_made_together_stay() {
        let all = [
            user('a', '-'),
            agent('b', 'a'),
            agent('c', 'b'),
            result('d', 'b'),
            result('e', 'c'),
            agent('f', 'e'),
        ];
        assert_eq!(gone(&all), "");
    }

    #[test]
    fn a_compaction_is_crossed() {
        let start = [user('a', '-'), agent('b', 'a')];
        let boundary = |fields: Value| {
            let boundary = with(
                record("system", 'c', '-'),
                json!({"subtype": "compact_boundary"}),
            );
            let summary = with(user('d', 'c'), json!({"isCompactSummary": true}));
            [with(boundary, fields), summary, user('e', 'd')]
        };
        // With the message before it, and without as older versions write it.
        for fields in [json!({"logicalParentUuid": id('b')}), json!({})] {
            assert_eq!(gone(&[&start[..], &boundary(fields)].concat()), "");
        }
    }

    #[test]
    fn records_without_links_keep_the_order_of_the_file() {
        let bare = |kind: &str| json!({"type": kind, "message": {"content": "x"}});
        assert_eq!(gone(&[bare("user"), bare("assistant"), bare("user")]), "");
        // What it hangs from is not in the file.
        let lost = [user('a', '-'), agent('b', 'a'), user('c', 'z')];
        assert_eq!(gone(&lost), "");
        let silent = json!({"type": "user", "uuid": id('c')});
        assert_eq!(gone(&[user('a', '-'), agent('b', 'a'), silent]), "");
        // Written twice, and a subagent at the end.
        let aside = with(user('s', '-'), json!({"isSidechain": true}));
        let twice = [user('a', '-'), agent('b', 'a'), user('a', '-'), aside];
        assert_eq!(gone(&twice), "");
        assert_eq!(gone(&[json!([1]), json!(null), json!({"uuid": "no"})]), "");
    }
}

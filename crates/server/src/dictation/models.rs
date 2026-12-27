//! The models that OpenRouter lists.

use super::scribe;
use rustycrew_connect_api::link::plain;
use rustycrew_proto::DictationModel;
use serde::Deserialize;

const MOST: usize = 500;
const MAX_NAME: usize = 80;
const MAX_ID: usize = 200;

/// The live ones whose protocol this server speaks. The others are left out: choosing one
/// would only fall back to pieces.
pub(super) fn live(json: &[u8]) -> Option<Vec<DictationModel>> {
    let mut models = read(json)?;
    models.retain(|model| scribe::speaks(&model.id));
    Some(models)
}

pub(super) fn pieces(json: &[u8]) -> Option<Vec<DictationModel>> {
    read(json)
}

/// A name such as `openai/gpt-transcribe`.
pub(crate) fn is_id(id: &str) -> bool {
    let known =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':' | '~');
    id.len() <= MAX_ID && id.contains('/') && id.chars().all(known)
}

fn read(json: &[u8]) -> Option<Vec<DictationModel>> {
    #[derive(Deserialize)]
    struct List {
        data: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        id: String,
        #[serde(default)]
        name: Option<String>,
    }
    let list: List = serde_json::from_slice(json).ok()?;
    let mut models: Vec<DictationModel> = list
        .data
        .into_iter()
        .filter(|entry| is_id(&entry.id))
        .take(MOST)
        .map(|entry| {
            let name = plain(entry.name.as_deref().unwrap_or_default(), MAX_NAME);
            DictationModel {
                name: if name.is_empty() {
                    entry.id.clone()
                } else {
                    name
                },
                id: entry.id,
            }
        })
        .collect();
    models.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
    models.dedup_by(|a, b| a.id == b.id);
    Some(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_sorted_and_cleaned() {
        let json = r#"{"data":[
            {"id":"b/two","name":"Two","later":1},
            {"id":"a/one"},
            {"id":"no slash","name":"x"},
            {"id":"elevenlabs/scribe-v3-live","name":"El\u202e"}]}"#;
        let ids = |models: Vec<DictationModel>| -> Vec<String> {
            models
                .into_iter()
                .map(|model| format!("{}={}", model.id, model.name))
                .collect()
        };
        let all = ["a/one=a/one", "elevenlabs/scribe-v3-live=El", "b/two=Two"];
        assert_eq!(ids(pieces(json.as_bytes()).unwrap()), all);
        assert_eq!(ids(live(json.as_bytes()).unwrap()), all[1..2]);
        assert_eq!(pieces(br#"{"data":[]}"#), Some(Vec::new()));
        for bad in ["", "[]", "{}", r#"{"data":[{}]}"#] {
            assert_eq!(pieces(bad.as_bytes()), None, "{bad}");
        }
    }

    #[test]
    fn ids_cannot_carry_anything_else() {
        assert!(is_id("openai/gpt-4o_mini:free"));
        for bad in [
            "",
            "gpt",
            "a/b?x=1",
            "a/b c",
            "é/b",
            &format!("a/{}", "b".repeat(199)),
        ] {
            assert!(!is_id(bad), "{bad}");
        }
    }
}

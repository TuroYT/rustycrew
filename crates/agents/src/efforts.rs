//! Reasoning levels, as the interface shows them.

use rustycrew_proto::EffortInfo;
use serde_json::Value;

/// Weakest first. Levels not known here come last, in the order given.
const ORDER: [&str; 9] = [
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];

/// Reads levels given as names, or as objects with a `reasoningEffort` and a `description`.
pub(crate) fn read(list: &Value, default: &Value) -> Vec<EffortInfo> {
    let text = |value: &Value| {
        let text = value.as_str().map(str::trim);
        text.filter(|text| !text.is_empty()).map(str::to_owned)
    };
    let mut efforts: Vec<EffortInfo> = Vec::new();
    for level in list.as_array().into_iter().flatten() {
        let Some(id) = text(&level["reasoningEffort"]).or_else(|| text(level)) else {
            continue;
        };
        if efforts.iter().any(|known| known.id == id) {
            continue;
        }
        efforts.push(EffortInfo {
            description: text(&level["description"]),
            default: *default == id.as_str(),
            ..EffortInfo::new(id)
        });
    }
    efforts.sort_by_key(|effort| rank(&effort.id));
    efforts
}

fn rank(effort: &str) -> usize {
    let known = ORDER.iter().position(|known| *known == effort);
    known.unwrap_or(ORDER.len())
}

#[cfg(test)]
pub(crate) fn ids(efforts: &[EffortInfo]) -> Vec<&str> {
    efforts.iter().map(|effort| effort.id.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn levels_are_sorted_labelled_and_listed_once() {
        let list = json!([
            { "reasoningEffort": "xhigh", "description": "Thinks longer" },
            "low", { "reasoningEffort": "odd" }, "low", 3, "", "medium",
        ]);
        let efforts = read(&list, &json!("medium"));
        assert_eq!(ids(&efforts), ["low", "medium", "xhigh", "odd"]);
        assert_eq!(efforts[2].label, "Extra High");
        assert_eq!(efforts[2].description.as_deref(), Some("Thinks longer"));
        let default: Vec<bool> = efforts.iter().map(|effort| effort.default).collect();
        assert_eq!(default, [false, true, false, false]);
    }

    #[test]
    fn a_model_without_levels_has_none() {
        for list in [Value::Null, json!([]), json!("high")] {
            assert!(read(&list, &Value::Null).is_empty());
        }
    }
}

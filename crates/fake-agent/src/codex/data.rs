//! What the Codex side of the fake agent says: models, diffs, errors.

use serde_json::{Value, json};

/// Models a page at a time, so that a client has to follow the cursor.
pub fn model_page(cursor: Option<&str>, include_hidden: bool, size: usize) -> Value {
    let all = models(include_hidden);
    let start = cursor.and_then(|cursor| cursor.parse().ok()).unwrap_or(0);
    let page: Vec<Value> = all.iter().skip(start).take(size).cloned().collect();
    let next = (start + size < all.len()).then(|| (start + size).to_string());
    json!({ "data": page, "nextCursor": next })
}

fn models(include_hidden: bool) -> Vec<Value> {
    let model = |name: &str, efforts: &[&str], default: &str, hidden: bool| {
        let supported: Vec<Value> = efforts
            .iter()
            .map(|effort| json!({ "reasoningEffort": effort, "description": "Costs nothing" }))
            .collect();
        json!({
            "id": format!("{name}-id"), "model": name, "displayName": format!("Fake {name}"),
            "description": "Costs nothing", "hidden": hidden,
            "supportedReasoningEfforts": supported, "defaultReasoningEffort": default,
            "isDefault": name == "fake-large", "inputModalities": ["text", "image"],
        })
    };
    let mut models = vec![
        model("fake-large", &["low", "medium", "high"], "medium", false),
        model("fake-small", &["minimal"], "minimal", false),
        // Out of order on purpose.
        model("fake-xl", &["xhigh", "low", "medium"], "low", false),
    ];
    if include_hidden {
        models.insert(1, model("fake-secret", &["low"], "low", true));
    }
    models
}

/// Whether the model takes the effort.
pub fn takes_effort(model: &str, effort: &str) -> bool {
    models(true).iter().any(|entry| {
        entry["model"] == model
            && entry["supportedReasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|supported| supported["reasoningEffort"] == effort)
    })
}

pub fn default_effort(model: &str) -> Option<String> {
    let entry = models(true)
        .into_iter()
        .find(|entry| entry["model"] == model)?;
    entry["defaultReasoningEffort"].as_str().map(str::to_owned)
}

pub fn knows(model: &str) -> bool {
    models(true).iter().any(|entry| entry["model"] == model)
}

/// An error object the way a turn reports it.
pub fn error(message: &str, info: &Value) -> Value {
    json!({ "message": message, "codexErrorInfo": info, "additionalDetails": null })
}

/// A unified diff without file headers, the way Codex writes an update: lines in common
/// at both ends become context, the rest is removed and added.
pub fn unified(old: &str, new: &str) -> String {
    const CONTEXT: usize = 3;
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let shorter = old.len().min(new.len()) - start;
    let end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(shorter)
        .take_while(|(a, b)| a == b)
        .count();
    let before = start.min(CONTEXT);
    let after = end.min(CONTEXT);
    let removed = &old[start..old.len() - end];
    let added = &new[start..new.len() - end];
    let (from, to) = (start - before, old.len() - end + after);
    let mut text = format!(
        "@@ -{},{} +{},{} @@\n",
        from + 1,
        to - from,
        from + 1,
        to - from - removed.len() + added.len(),
    );
    let line = |sign: &str, text: &str| format!("{sign}{text}\n");
    for context in &old[from..start] {
        text.push_str(&line(" ", context));
    }
    for gone in removed {
        text.push_str(&line("-", gone));
    }
    for new in added {
        text.push_str(&line("+", new));
    }
    for context in &old[old.len() - end..to] {
        text.push_str(&line(" ", context));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_follow_the_cursor() {
        let first = model_page(None, false, 2);
        assert_eq!(first["data"].as_array().map(Vec::len), Some(2));
        assert_eq!(first["nextCursor"], "2");
        let last = model_page(Some("2"), false, 2);
        assert_eq!(last["data"][0]["model"], "fake-xl");
        assert!(last["nextCursor"].is_null());
        assert_eq!(
            model_page(None, true, 10)["data"].as_array().map(Vec::len),
            Some(4)
        );
        assert_eq!(model_page(Some("99"), false, 2)["data"], json!([]));
    }

    #[test]
    fn efforts_belong_to_models() {
        assert!(takes_effort("fake-large", "high"));
        assert!(!takes_effort("fake-small", "high"));
        assert!(!takes_effort("nope", "low"));
        assert_eq!(default_effort("fake-small").as_deref(), Some("minimal"));
        assert!(knows("fake-xl") && !knows("gpt"));
    }

    #[test]
    fn diffs() {
        assert_eq!(
            unified("a\nb\n", "a\nb\nc\n"),
            "@@ -1,2 +1,3 @@\n a\n b\n+c\n"
        );
        assert_eq!(
            unified("a\nb\nc\n", "a\nX\nc\n"),
            "@@ -1,3 +1,3 @@\n a\n-b\n+X\n c\n"
        );
        let long: String = (1..=10).map(|n| format!("{n}\n")).collect();
        let more = format!("{long}11\n");
        assert_eq!(unified(&long, &more), "@@ -8,3 +8,4 @@\n 8\n 9\n 10\n+11\n");
        assert_eq!(unified("", "x\n"), "@@ -1,0 +1,1 @@\n+x\n");
    }
}

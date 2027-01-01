//! What goes through without asking the user.
//!
//! Codex remembers what was allowed for the whole conversation, and keeps to it in plan mode too.
//! So it is only ever told "yes, once", and the rest is remembered here, where a plan comes first.

use super::*;
use crate::acp::Folder;

/// Folders that decide on what other programs run, or on the rights of Codex. Its own sandbox
/// keeps them closed too.
const GUARDED: [&str; 3] = [".git", ".codex", ".agents"];

impl Machine {
    /// Keeps the files of a patch for when Codex asks about it. They are kept as Codex wrote them:
    /// what the user is shown has the new name of a moved file only.
    pub(super) fn note_patch(&mut self, key: &str, item: &Value) {
        if item["type"] == "fileChange" || item["type"].is_null() {
            self.patches.insert(key.to_owned(), files(&item["changes"]));
        }
    }

    fn files_of(&self, params: &Value) -> &[String] {
        Self::row_key(params)
            .and_then(|key| self.patches.get(&key))
            .map_or(&[], Vec::as_slice)
    }

    /// What allowing this patch for the whole conversation covers: its files, and only those.
    pub(super) fn patch_grants(&self, params: &Value) -> Vec<String> {
        if !params["grantRoot"].is_null() {
            return Vec::new();
        }
        let files = self.files_of(params).iter();
        files.map(|file| format!("file:{file}")).collect()
    }

    /// Whether the mode lets this patch through: every file is known and in the folder.
    pub(super) fn accepts_patch(&self, params: &Value) -> bool {
        if self.config.mode != PermissionMode::AcceptEdits
            || self.is_planning()
            || !params["grantRoot"].is_null()
        {
            return false;
        }
        let files = self.files_of(params);
        let folder = Folder::new(Path::new(&self.cwd));
        let is_open = |file: &String| {
            let guarded = |part: &str| GUARDED.iter().any(|name| part.eq_ignore_ascii_case(name));
            let inside = folder.inside(file);
            inside.is_some_and(|parts| !parts.iter().any(|part| guarded(part)))
                && !file.split(['/', '\\']).any(guarded)
        };
        !files.is_empty() && files.iter().all(is_open)
    }

    /// Whether the user allowed all of this before.
    pub(super) fn is_granted(&self, grants: &[String]) -> bool {
        !grants.is_empty()
            && !self.is_planning()
            && grants.iter().all(|grant| self.granted.contains(grant))
    }

    /// The answer to send for a decision of the user. What is remembered here is not told to Codex.
    pub(super) fn remember(&mut self, grants: Vec<String>, answer: RequestAnswer) -> RequestAnswer {
        match answer {
            RequestAnswer::Allow { scope } if scope != AllowScope::Once && !grants.is_empty() => {
                if !self.is_planning() {
                    self.granted.extend(grants);
                }
                RequestAnswer::Allow {
                    scope: AllowScope::Once,
                }
            }
            // An answer that was on its way when the thread went into plan mode.
            RequestAnswer::Allow { .. } if self.is_planning() => RequestAnswer::Allow {
                scope: AllowScope::Once,
            },
            answer => answer,
        }
    }
}

/// Every file that a list of changes touches, old and new names alike. None at all when one of
/// them cannot be told.
fn files(changes: &Value) -> Vec<String> {
    let mut files = Vec::new();
    for change in changes.as_array().into_iter().flatten() {
        let kind = &change["kind"];
        let known = matches!(kind["type"].as_str(), Some("add" | "delete" | "update"));
        let moved = match (&kind["movePath"], &kind["move_path"]) {
            (Value::Null, other) | (other, Value::Null) => other,
            _ => return Vec::new(),
        };
        let Some(path) = change["path"]
            .as_str()
            .filter(|path| known && !path.is_empty())
        else {
            return Vec::new();
        };
        files.push(path.to_owned());
        match moved {
            Value::Null => {}
            Value::String(moved) => files.push(moved.clone()),
            _ => return Vec::new(),
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_with_anything_unknown_names_no_file() {
        let update = |kind: Value| json!({ "path": "a", "kind": kind });
        let plain = update(json!({ "type": "update", "movePath": null }));
        assert_eq!(files(&json!([plain])), ["a"]);
        for moved in ["movePath", "move_path"] {
            let moved = update(json!({ "type": "update", moved: "b" }));
            assert_eq!(files(&json!([moved])), ["a", "b"]);
        }
        for odd in [
            update(json!({ "type": "link" })),
            update(json!({ "type": "update", "movePath": 1 })),
            update(json!({ "type": "update", "movePath": "b", "move_path": "c" })),
            update(Value::Null),
            json!({ "path": "", "kind": { "type": "add" } }),
            json!({ "kind": { "type": "add" } }),
        ] {
            assert!(files(&json!([plain, odd])).is_empty(), "{odd}");
        }
        assert!(files(&Value::Null).is_empty() && files(&json!([])).is_empty());
    }
}

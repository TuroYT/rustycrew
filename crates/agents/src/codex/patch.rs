//! What Codex reports for file changes, as unified diffs a client can draw.

use rustycrew_proto::*;
use serde_json::Value;
use similar::TextDiff;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Patches past this size are left out: the change itself is still listed.
const MAX_PATCH: usize = 512 * 1024;
const DIFF_TIME: Duration = Duration::from_millis(200);
/// Codex appends the destination of a move to its diff.
const MOVED_TO: &str = "\n\nMoved to: ";

/// The working folder, used to shorten paths.
#[derive(Clone, Debug)]
pub(super) struct Root {
    path: PathBuf,
    /// Agents report paths with symbolic links resolved.
    real: Option<PathBuf>,
}

impl Root {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            real: path.canonicalize().ok().filter(|real| real != path),
        }
    }

    /// Relative inside the working folder, untouched outside.
    pub fn shorten(&self, path: &str) -> String {
        let inside = std::iter::once(&self.path)
            .chain(&self.real)
            .find_map(|root| Path::new(path).strip_prefix(root).ok());
        match inside {
            Some(inside) if inside.as_os_str().is_empty() => ".".to_owned(),
            Some(inside) => inside.to_string_lossy().into_owned(),
            None => path.to_owned(),
        }
    }
}

/// The changes of a `fileChange` item.
pub(super) fn changes(list: &Value, root: &Root) -> Vec<FileChange> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|change| one(change, root)).collect()
}

fn one(change: &Value, root: &Root) -> Option<FileChange> {
    let path = root.shorten(change["path"].as_str().filter(|path| !path.is_empty())?);
    let diff = change["diff"].as_str().unwrap_or_default();
    let kind = &change["kind"];
    Some(match kind["type"].as_str().unwrap_or_default() {
        // The diff of an added or deleted file is its content.
        "add" => FileChange {
            patch: whole(&path, diff, true),
            path,
            kind: ChangeKind::Added,
        },
        "delete" => FileChange {
            patch: whole(&path, diff, false),
            path,
            kind: ChangeKind::Deleted,
        },
        _ => {
            let moved = kind["movePath"].as_str().filter(|moved| !moved.is_empty());
            let target = moved.map_or_else(|| path.clone(), |moved| root.shorten(moved));
            FileChange {
                patch: update(&path, &target, diff, moved),
                kind: if moved.is_some() {
                    ChangeKind::Renamed
                } else {
                    ChangeKind::Modified
                },
                path: target,
            }
        }
    })
}

/// A file that appears or disappears.
fn whole(path: &str, content: &str, added: bool) -> Option<String> {
    let mut text = if added {
        format!("--- /dev/null\n+++ b/{path}\n")
    } else {
        format!("--- a/{path}\n+++ /dev/null\n")
    };
    let (old, new) = if added { ("", content) } else { (content, "") };
    text.push_str(&hunks(old, new));
    (text.len() <= MAX_PATCH).then_some(text)
}

fn update(path: &str, target: &str, diff: &str, moved: Option<&str>) -> Option<String> {
    let diff = moved
        .and_then(|moved| diff.strip_suffix(moved))
        .and_then(|diff| diff.strip_suffix(MOVED_TO))
        .unwrap_or(diff);
    if diff.trim().is_empty() || diff.len() > MAX_PATCH {
        return None;
    }
    let mut text = String::new();
    if !diff.starts_with("--- ") && !diff.starts_with("diff --git") {
        text = format!("--- a/{path}\n+++ b/{target}\n");
    }
    text.push_str(diff);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Some(text)
}

fn hunks(old: &str, new: &str) -> String {
    TextDiff::configure()
        .timeout(DIFF_TIME)
        .diff_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .to_string()
}

/// One line for the row: the file, or the first one and how many more.
pub(super) fn title(changes: &[FileChange]) -> String {
    match changes {
        [] => "File changes".to_owned(),
        [one] => one.path.clone(),
        [first, rest @ ..] => format!("{} and {} more", first.path, rest.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn root() -> Root {
        Root::new(Path::new("/work"))
    }

    fn patch_of(change: &Value) -> (FileChange, String) {
        let found = one(change, &root()).unwrap();
        let patch = found.patch.clone().unwrap();
        (found, patch)
    }

    #[test]
    fn added_and_deleted_files_get_real_patches() {
        let added = json!({"path": "/work/a.txt", "kind": {"type": "add"}, "diff": "hi\né\n"});
        let (change, patch) = patch_of(&added);
        assert_eq!(
            (change.path.as_str(), change.kind),
            ("a.txt", ChangeKind::Added)
        );
        assert_eq!(
            patch,
            "--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1,2 @@\n+hi\n+é\n"
        );

        let deleted = json!({"path": "b", "kind": {"type": "delete"}, "diff": "x\n"});
        let (change, patch) = patch_of(&deleted);
        assert_eq!(change.kind, ChangeKind::Deleted);
        assert_eq!(patch, "--- a/b\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n");

        let empty = json!({"path": "c", "kind": {"type": "add"}, "diff": ""});
        assert_eq!(patch_of(&empty).1, "--- /dev/null\n+++ b/c\n");
    }

    #[test]
    fn updates_get_headers_when_they_lack_them() {
        let bare = json!({"path": "/work/a", "kind": {"type": "update", "movePath": null},
            "diff": "@@ -1 +1 @@\n-a\n+b"});
        let (change, patch) = patch_of(&bare);
        assert_eq!(change.kind, ChangeKind::Modified);
        assert_eq!(patch, "--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+b\n");

        let headed = json!({"path": "a", "kind": {"type": "update"},
            "diff": "--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+b\n"});
        assert_eq!(
            patch_of(&headed).1,
            "--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+b\n"
        );
    }

    #[test]
    fn a_move_is_a_rename_without_codexs_suffix() {
        let moved = json!({"path": "/work/old.rs", "kind": {"type": "update", "movePath": "/work/new.rs"},
            "diff": "@@ -1 +1 @@\n-a\n+b\n\n\nMoved to: /work/new.rs"});
        let (change, patch) = patch_of(&moved);
        assert_eq!(
            (change.path.as_str(), change.kind),
            ("new.rs", ChangeKind::Renamed)
        );
        assert_eq!(patch, "--- a/old.rs\n+++ b/new.rs\n@@ -1 +1 @@\n-a\n+b\n");

        // A suffix that is not the destination is the user's own text.
        let odd = json!({"path": "a", "kind": {"type": "update", "movePath": "z"},
            "diff": "@@ -1 +1 @@\n-a\n+b\n\n\nMoved to: elsewhere"});
        assert!(patch_of(&odd).1.ends_with("Moved to: elsewhere\n"));
    }

    #[test]
    fn nothing_to_show_is_no_patch() {
        let blank = json!({"path": "a", "kind": {"type": "update"}, "diff": " \n"});
        assert_eq!(one(&blank, &root()).unwrap().patch, None);
        assert_eq!(one(&json!({"kind": {"type": "add"}}), &root()), None);
        assert_eq!(
            one(&json!({"path": "", "kind": {"type": "add"}}), &root()),
            None
        );
        assert!(changes(&Value::Null, &root()).is_empty());
        assert!(changes(&json!({}), &root()).is_empty());
    }

    #[test]
    fn huge_patches_are_left_out() {
        let content = "é".repeat(MAX_PATCH / 2);
        let added = json!({"path": "a", "kind": {"type": "add"}, "diff": content});
        let change = one(&added, &root()).unwrap();
        assert_eq!((change.kind, change.patch), (ChangeKind::Added, None));
        let update =
            json!({"path": "a", "kind": {"type": "update"}, "diff": "x".repeat(MAX_PATCH + 1)});
        assert_eq!(one(&update, &root()).unwrap().patch, None);
    }

    #[test]
    fn titles() {
        let change = |path: &str| FileChange {
            path: path.to_owned(),
            kind: ChangeKind::Modified,
            patch: None,
        };
        assert_eq!(title(&[]), "File changes");
        assert_eq!(title(&[change("a")]), "a");
        assert_eq!(
            title(&[change("a"), change("b"), change("c")]),
            "a and 2 more"
        );
    }

    #[test]
    fn paths_are_shortened_inside_the_folder_only() {
        let root = root();
        assert_eq!(root.shorten("/work/src/a.rs"), "src/a.rs");
        assert_eq!(root.shorten("/work"), ".");
        assert_eq!(root.shorten("/workshop/a"), "/workshop/a");
        assert_eq!(root.shorten("/etc/hosts"), "/etc/hosts");
        assert_eq!(root.shorten("rel/a"), "rel/a");
    }
}

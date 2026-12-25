//! Lines of a file on the newer side of a diff, for what hides between two hunks.

use crate::Compare;
use crate::exec::blocking;
use crate::files::{Tree, path_of};
use crate::{Repo, Result, invalid};
use rustycrew_platform::path::is_plain_name;
use rustycrew_proto::FileLines;
use std::io::Read;

/// Most lines one request returns.
pub const MAX_LINES: u32 = 2000;
/// Largest file read for it.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Where a NUL byte makes a file binary, as git decides it.
const BINARY_SNIFF: usize = 8000;

impl Repo {
    /// Lines `from..=to` (counted from 1, at most [`MAX_LINES`] of them) of `path` as the
    /// diff shows it on the newer side. `path` is relative to this folder and may not leave it.
    pub async fn file_lines(
        &self,
        compare: &Compare,
        path: &str,
        from: u32,
        to: u32,
    ) -> Result<FileLines> {
        check_range(from, to)?;
        check_path(path)?;
        let bytes = match compare {
            Compare::Uncommitted | Compare::Since { .. } => self.working_file(path).await?,
            Compare::Commit { sha } => match self.commit_id(sha).await? {
                Some(commit) => self.blob(&commit, path).await?,
                None => return invalid(format!("The commit `{sha}` does not exist.")),
            },
            Compare::Checkpoints { thread, to, .. } => {
                let checkpoint = self.checkpoint_id(thread, to).await?;
                self.blob(&checkpoint, path).await?
            }
        };
        slice(&bytes, from, to)
    }

    async fn working_file(&self, path: &str) -> Result<Vec<u8>> {
        let (root, relative) = (self.root.clone(), path.to_owned());
        blocking(move || {
            let mut tree = Tree::new(&root);
            let raw = relative.as_bytes();
            // A symlink is not the file it points to, and could point out of the folder.
            let found = tree.look(raw).filter(|found| found.is_file());
            let Some(found) = found else {
                return invalid(format!("`{relative}` is not a file of this folder."));
            };
            if found.len() > MAX_FILE_BYTES {
                return invalid(format!("`{relative}` is too large to show lines of."));
            }
            let mut bytes = Vec::new();
            std::fs::File::open(root.join(path_of(raw)))?
                .take(MAX_FILE_BYTES + 1)
                .read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .await
    }

    async fn blob(&self, revision: &str, path: &str) -> Result<Vec<u8>> {
        let output = self
            .git()
            .args(["cat-file", "blob"])
            .arg(format!("{revision}:./{path}"))
            .limit(usize::try_from(MAX_FILE_BYTES).unwrap_or(usize::MAX) + 1)
            .output()
            .await?;
        if output.ok() {
            return Ok(output.stdout);
        }
        invalid(format!("`{path}` does not exist in that version."))
    }
}

fn check_range(from: u32, to: u32) -> Result<()> {
    if from == 0 || to < from {
        return invalid("Lines are counted from 1, and the last one cannot come before the first.");
    }
    Ok(())
}

/// A path inside the folder: relative, without empty, `.` or `..` parts, and without NUL.
fn check_path(path: &str) -> Result<()> {
    let bad = path.is_empty()
        || path.contains('\0')
        || path.starts_with('/')
        || path
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || (cfg!(windows) && !is_plain_name(part)));
    if bad {
        return invalid(format!(
            "`{}` is not a path inside this folder.",
            path.escape_debug()
        ));
    }
    Ok(())
}

fn slice(bytes: &[u8], from: u32, to: u32) -> Result<FileLines> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return invalid("This file is too large to show lines of.");
    }
    if bytes[..bytes.len().min(BINARY_SNIFF)].contains(&0) {
        return invalid("This file is not text.");
    }
    let text = String::from_utf8_lossy(bytes);
    // The break ending the last line does not start another one.
    let mut all: Vec<&str> = text.split('\n').collect();
    if all.last() == Some(&"") {
        all.pop();
    }
    let total = u32::try_from(all.len()).unwrap_or(u32::MAX);
    let last = to.min(from.saturating_add(MAX_LINES - 1)).min(total);
    let lines = if from > last {
        Vec::new()
    } else {
        all[from as usize - 1..last as usize]
            .iter()
            .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
            .collect()
    };
    Ok(FileLines { from, lines, total })
}

#[cfg(test)]
mod unit {
    use super::*;

    fn lines(text: &str, from: u32, to: u32) -> (Vec<String>, u32) {
        let found = slice(text.as_bytes(), from, to).unwrap();
        (found.lines, found.total)
    }

    #[test]
    fn a_range_is_inclusive_and_counted_from_one() {
        assert_eq!(lines("a\nb\nc\n", 1, 1), (vec!["a".into()], 3));
        assert_eq!(lines("a\nb\nc\n", 2, 3), (vec!["b".into(), "c".into()], 3));
        assert_eq!(lines("a\nb\nc", 3, 3), (vec!["c".into()], 3));
    }

    #[test]
    fn the_end_of_the_file_cuts_the_range() {
        assert_eq!(lines("a\nb\n", 2, 99).0, ["b"]);
        assert_eq!(lines("a\nb\n", 3, 9), (vec![], 2));
        assert_eq!(lines("a\nb\n", 99, 100), (vec![], 2));
    }

    #[test]
    fn an_empty_file_has_no_lines_and_a_blank_line_is_one() {
        assert_eq!(lines("", 1, 5), (vec![], 0));
        assert_eq!(lines("\n", 1, 5), (vec!["".into()], 1));
        assert_eq!(lines("a\n\n", 1, 5), (vec!["a".into(), "".into()], 2));
    }

    #[test]
    fn line_breaks_of_windows_and_characters_of_any_width_survive() {
        assert_eq!(lines("a\r\nb\r\n", 1, 2).0, ["a", "b"]);
        assert_eq!(lines("été 🦀\n日本\n", 1, 2).0, ["été 🦀", "日本"]);
        // A byte that is not UTF-8 is replaced, not refused.
        let found = slice(b"a\xFF\nb\n", 1, 1).unwrap();
        assert_eq!(found.lines, ["a\u{FFFD}"]);
    }

    #[test]
    fn one_request_never_returns_more_than_the_limit() {
        let text = "x\n".repeat(MAX_LINES as usize + 10);
        let found = slice(text.as_bytes(), 1, u32::MAX).unwrap();
        assert_eq!(found.lines.len(), MAX_LINES as usize);
        assert_eq!(found.total, MAX_LINES + 10);
        let found = slice(text.as_bytes(), MAX_LINES, u32::MAX).unwrap();
        assert_eq!(found.lines.len(), 11);
        // The end of the range is not allowed to overflow.
        let found = slice(text.as_bytes(), u32::MAX, u32::MAX).unwrap();
        assert!(found.lines.is_empty());
    }

    #[test]
    fn binary_and_oversized_files_are_refused() {
        assert!(slice(b"ab\0cd", 1, 1).is_err());
        assert!(slice(&vec![b'a'; MAX_FILE_BYTES as usize + 1], 1, 1).is_err());
        let at_the_limit = vec![b'a'; MAX_FILE_BYTES as usize];
        assert_eq!(slice(&at_the_limit, 1, 1).unwrap().total, 1);
        // A NUL after the first bytes git looks at does not make a file binary.
        let mut late = vec![b'a'; BINARY_SNIFF];
        late.push(0);
        assert!(slice(&late, 1, 1).is_ok());
    }

    #[test]
    fn ranges_must_make_sense() {
        assert!(check_range(0, 1).is_err());
        assert!(check_range(2, 1).is_err());
        assert!(check_range(1, 1).is_ok());
    }

    #[test]
    fn paths_stay_inside_the_folder() {
        for good in ["a", "dir/b.txt", "é/日本.rs", ".hidden", "a b/c"] {
            assert!(check_path(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a//b",
            "./a",
            "a/",
            "a\0b",
            "..",
        ] {
            assert!(check_path(bad).is_err(), "{bad:?}");
        }
    }
}

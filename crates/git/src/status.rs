//! `git status`, first as raw entries with exact paths, then as the client sees it.

use crate::files::{RawPath, lossy};
use crate::{Repo, Result, invalid};
use rustycrew_proto::*;
use std::collections::BTreeMap;

/// A changed path. Keeps what is needed to undo or commit exactly this change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub path: RawPath,
    /// Where a renamed file was in HEAD.
    pub old: Option<RawPath>,
    pub kind: ChangeKind,
    /// `path` itself exists in HEAD.
    pub in_head: bool,
    /// A deletion or rename is staged: the index no longer has the path HEAD has.
    pub staged_out: bool,
    pub untracked: bool,
    pub conflicted: bool,
    pub submodule: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Sorted by path, one entry per path.
    pub entries: Vec<Entry>,
}

impl Repo {
    pub async fn status(&self) -> Result<GitStatus> {
        let (snapshot, remotes) = tokio::try_join!(self.changes(), self.remotes())?;
        let (can_open_pr, host) = match snapshot.branch.as_deref() {
            Some(branch) if !remotes.is_empty() => {
                let can_open_pr = self.can_open_pr(branch, &remotes).await?;
                (
                    can_open_pr,
                    self.hosting(branch, &remotes, can_open_pr).await?,
                )
            }
            _ => (false, GitHost::Other),
        };
        let default_branch = self.default_branch().await?;
        let ahead_of_default = match (&snapshot.branch, &default_branch) {
            (Some(branch), Some(default)) if branch != default => {
                self.commits_ahead_of(default).await?
            }
            _ => 0,
        };
        let pr = snapshot
            .branch
            .as_deref()
            .and_then(|branch| self.remembered_pull_request(branch));
        Ok(GitStatus {
            files: snapshot.entries.iter().map(Entry::to_proto).collect(),
            branch: snapshot.branch,
            upstream: snapshot.upstream,
            ahead: snapshot.ahead,
            behind: snapshot.behind,
            has_remote: !remotes.is_empty(),
            can_open_pr,
            default_branch,
            ahead_of_default,
            host,
            pr,
        })
    }

    /// Nested repositories are left out, and submodules only count when they point to
    /// another commit: neither can be committed or discarded from here.
    pub(crate) async fn changes(&self) -> Result<Snapshot> {
        let output = self
            .git()
            .args(["status", "--porcelain=v2", "-z", "--branch"])
            .args(["--untracked-files=all", "--ignored=no", "--find-renames"])
            .args(["--ignore-submodules=dirty", "--", "."])
            .stdout()
            .await?;
        Ok(parse(&output, &self.prefix))
    }
}

impl Entry {
    /// The path HEAD has and the index does not. When it still is on disk, as after
    /// `git rm --cached .env`, that file is the user's own and no longer git's business.
    pub fn out_of_index(&self) -> Option<&RawPath> {
        self.staged_out
            .then(|| self.old.as_ref().unwrap_or(&self.path))
    }

    fn to_proto(&self) -> FileStatus {
        FileStatus {
            path: lossy(&self.path),
            old_path: self.old.as_deref().map(lossy),
            kind: self.kind,
            untracked: self.untracked,
            conflicted: self.conflicted,
        }
    }
}

/// Finds the entry the client named, by its path or by the path it had before a rename.
/// Paths that are not UTF-8 reach the client with replacement characters, so a name
/// matching two files is refused rather than guessed.
pub(crate) fn select<'a>(entries: &'a [Entry], path: &str) -> Result<Option<&'a Entry>> {
    let mut found = entries.iter().filter(|entry| lossy(&entry.path) == path);
    match (found.next(), found.next()) {
        (Some(_), Some(_)) => invalid(format!(
            "Two changed files are shown as `{path}` because their names are not valid UTF-8. Use a terminal for these."
        )),
        (Some(entry), None) => Ok(Some(entry)),
        (None, _) => Ok(entries
            .iter()
            .find(|entry| entry.old.as_deref().is_some_and(|old| lossy(old) == path))),
    }
}

pub(crate) fn parse(output: &[u8], prefix: &[u8]) -> Snapshot {
    let mut snapshot = Snapshot::default();
    let mut entries: BTreeMap<RawPath, Entry> = BTreeMap::new();
    let mut records = output.split(|byte| *byte == 0);
    while let Some(record) = records.next() {
        if let Some(header) = record.strip_prefix(b"# ") {
            snapshot.header(&String::from_utf8_lossy(header));
            continue;
        }
        let old = record
            .starts_with(b"2 ")
            .then(|| records.next())
            .flatten()
            .and_then(|old| old.strip_prefix(prefix));
        let Some(entry) = entry(record, old, prefix) else {
            continue;
        };
        entries
            .entry(entry.path.clone())
            // Removed from the index but still on disk: git lists the path twice.
            .and_modify(|known| {
                known.kind = ChangeKind::Modified;
                known.in_head |= entry.in_head;
                known.untracked = false;
                known.staged_out = false;
            })
            .or_insert(entry);
    }
    snapshot.entries = entries.into_values().collect();
    snapshot
}

impl Snapshot {
    fn header(&mut self, header: &str) {
        let Some((key, value)) = header.split_once(' ') else {
            return;
        };
        match key {
            "branch.head" if value != "(detached)" => self.branch = Some(value.into()),
            "branch.upstream" => self.upstream = Some(value.into()),
            "branch.ab" => {
                let mut counts = value
                    .split(' ')
                    .map(|count| count.trim_start_matches(['+', '-']).parse().unwrap_or(0));
                self.ahead = counts.next().unwrap_or(0);
                self.behind = counts.next().unwrap_or(0);
            }
            _ => {}
        }
    }
}

/// One record of porcelain v2: fields separated by single spaces, the path last.
fn entry(record: &[u8], old: Option<&[u8]>, prefix: &[u8]) -> Option<Entry> {
    let fields = match record.first()? {
        b'1' => 9,
        b'2' => 10,
        b'u' => 11,
        b'?' => 2,
        _ => return None,
    };
    let mut parts = record.splitn(fields, |byte| *byte == b' ');
    let tag = parts.next()?;
    let mut state: &[u8] = b"..";
    let mut modes: Vec<&[u8]> = Vec::new();
    if tag != b"?" {
        state = parts.next()?;
        let _submodule = parts.next()?;
        for _ in 3..fields - 1 {
            modes.push(parts.next()?);
        }
    }
    let path = parts.next()?.strip_prefix(prefix)?;
    // `folder/` is a repository of its own.
    if path.is_empty() || path.ends_with(b"/") {
        return None;
    }
    let exists = |mode: &&[u8]| **mode != b"000000"[..];
    let (x, y) = (*state.first()?, *state.get(1)?);
    let conflicted = tag == b"u";
    let old = old.filter(|_| x == b'R' || y == b'R').map(<[u8]>::to_vec);
    let kind = match kind(x, y, tag == b"?") {
        // It came from outside of our folder.
        ChangeKind::Renamed if old.is_none() => ChangeKind::Added,
        kind => kind,
    };
    Some(Entry {
        path: path.to_vec(),
        old,
        kind,
        in_head: match tag {
            b"1" => modes.first().is_some_and(exists),
            // Stage 2 is our side of the conflict, which is HEAD.
            b"u" => modes.get(1).is_some_and(exists),
            _ => false,
        },
        staged_out: !conflicted && (x == b'D' || (x == b'R' && kind == ChangeKind::Renamed)),
        untracked: tag == b"?",
        conflicted,
        submodule: modes
            .iter()
            .take(if conflicted { 4 } else { 3 })
            .any(|mode| *mode == b"160000"),
    })
}

/// From the index and working tree letters to the change since HEAD.
fn kind(index: u8, tree: u8, untracked: bool) -> ChangeKind {
    match (index, tree) {
        _ if untracked => ChangeKind::Added,
        (_, b'D') | (b'D', _) => ChangeKind::Deleted,
        (b'R', _) | (_, b'R') => ChangeKind::Renamed,
        (b'A' | b'C', _) | (_, b'A' | b'C') => ChangeKind::Added,
        _ => ChangeKind::Modified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASHES: &str = "1111 2222";

    fn parse_text(text: &str, prefix: &str) -> Snapshot {
        parse(text.as_bytes(), prefix.as_bytes())
    }

    #[test]
    fn empty_output_is_a_clean_detached_tree() {
        assert_eq!(parse(b"", b""), Snapshot::default());
        assert_eq!(
            parse_text("# branch.oid 12\0# branch.head (detached)\0", "").branch,
            None
        );
    }

    #[test]
    fn headers() {
        let snapshot = parse_text(
            "# branch.head a b\0# branch.upstream origin/x\0# branch.ab +2 -13\0# odd\0",
            "",
        );
        assert_eq!(snapshot.branch.as_deref(), Some("a b"));
        assert_eq!(snapshot.upstream.as_deref(), Some("origin/x"));
        assert_eq!((snapshot.ahead, snapshot.behind), (2, 13));
    }

    #[test]
    fn records_keep_odd_paths_and_drop_other_folders() {
        let text = format!(
            "1 .M N... 100644 100644 100644 {HASHES} sub/a b\n\"c\0\
             1 .M N... 100644 100644 100644 {HASHES} other/x\0\
             2 R. N... 100644 100644 100644 {HASHES} R100 sub/new\0sub/old\0\
             2 R. N... 100644 100644 100644 {HASHES} R100 sub/in\0other/out\0\
             ? sub/nested/\0? sub/-x\0\
             u UU N... 100644 100644 100644 100644 {HASHES} 3333 sub/z\0"
        );
        let entries = parse_text(&text, "sub/").entries;
        let names: Vec<_> = entries.iter().map(|entry| lossy(&entry.path)).collect();
        assert_eq!(names, ["-x", "a b\n\"c", "in", "new", "z"]);
        assert!(entries[0].untracked);
        assert_eq!(entries[2].old, None);
        assert_eq!(entries[3].old.as_deref(), Some(&b"old"[..]));
        assert!(entries[4].conflicted && entries[4].in_head);
    }

    #[test]
    fn a_path_listed_twice_is_one_modified_file() {
        let text = format!("1 D. N... 100644 000000 000000 {HASHES} f\0? f\0");
        let entries = parse_text(&text, "").entries;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].kind, ChangeKind::Modified);
        assert!(entries[0].in_head && !entries[0].untracked);
    }

    #[test]
    fn names_that_look_alike_are_refused() {
        let entries = parse(b"? a\xff\0? a\xfe\0? b\xff\0", b"").entries;
        assert!(select(&entries, "a\u{fffd}").is_err());
        assert_eq!(
            select(&entries, "b\u{fffd}").unwrap().unwrap().path,
            b"b\xff"
        );
        assert!(select(&entries, "c").unwrap().is_none());
    }

    #[test]
    fn a_record_cut_in_the_middle_is_ignored() {
        assert!(parse(b"1 .M N... 1006", b"").entries.is_empty());
        assert!(parse(b"u", b"").entries.is_empty());
    }
}

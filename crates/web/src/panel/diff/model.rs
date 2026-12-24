//! A file's changes, laid out in rows.

use crate::prefs::DiffLayout;
use rustycrew_proto::*;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Where a hunk begins among the lines of its file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HunkStart {
    /// Index of its first line.
    pub at: usize,
    pub len: usize,
    pub header: String,
    pub old_start: u32,
    pub new_start: u32,
}

/// One row on screen. Numbers are indices into [`FileModel::lines`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// Index into [`FileModel::hunks`].
    Hunk(usize),
    Line(usize),
    /// Old and new side by side.
    Pair(Option<usize>, Option<usize>),
}

#[derive(Debug)]
pub struct FileModel {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub binary: bool,
    pub truncated: bool,
    pub additions: u32,
    pub deletions: u32,
    pub lines: Vec<DiffLine>,
    pub hunks: Vec<HunkStart>,
    /// For a removed line, the added line that replaces it, and the reverse.
    pub partner: Vec<Option<usize>>,
    /// Characters of the longest line.
    pub longest: usize,
    /// Changes whenever anything above does.
    pub print: u64,
}

fn print_of(file: &FileDiff) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&file.path, &file.old_path, file.kind, file.binary).hash(&mut hasher);
    (file.additions, file.deletions, file.truncated).hash(&mut hasher);
    for hunk in &file.hunks {
        (&hunk.header, hunk.old_start, hunk.new_start).hash(&mut hasher);
        for line in &hunk.lines {
            (line.kind as u8, line.old, line.new, &line.text).hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// Pairs the removed lines of a run with the added lines that follow it, in order.
fn partners(lines: &[DiffLine]) -> Vec<Option<usize>> {
    let mut partner = vec![None; lines.len()];
    let mut at = 0;
    while at < lines.len() {
        let run =
            |from: usize, kind| from + lines[from..].iter().take_while(|l| l.kind == kind).count();
        let added = run(at, LineKind::Removed);
        let end = run(added, LineKind::Added);
        for (old, new) in (at..added).zip(added..end) {
            partner[old] = Some(new);
            partner[new] = Some(old);
        }
        at = end.max(at + 1);
    }
    partner
}

impl FileModel {
    pub fn new(file: FileDiff) -> Self {
        let print = print_of(&file);
        let mut lines = Vec::new();
        let mut hunks = Vec::with_capacity(file.hunks.len());
        let mut partner = Vec::new();
        for hunk in file.hunks {
            let at = lines.len();
            hunks.push(HunkStart {
                at,
                len: hunk.lines.len(),
                header: hunk.header,
                old_start: hunk.old_start,
                new_start: hunk.new_start,
            });
            let pairs = partners(&hunk.lines);
            partner.extend(pairs.into_iter().map(|other| other.map(|n| at + n)));
            lines.extend(hunk.lines);
        }
        let longest = lines.iter().map(|line| columns(&line.text)).max();
        Self {
            path: file.path,
            old_path: file.old_path,
            kind: file.kind,
            binary: file.binary,
            truncated: file.truncated,
            additions: file.additions,
            deletions: file.deletions,
            lines,
            hunks,
            partner,
            longest: longest.unwrap_or(0),
            print,
        }
    }

    pub fn rows(&self, layout: DiffLayout) -> Vec<Row> {
        let mut rows = Vec::with_capacity(self.lines.len() + self.hunks.len());
        for (at, hunk) in self.hunks.iter().enumerate() {
            rows.push(Row::Hunk(at));
            let lines = hunk.at..hunk.at + hunk.len;
            match layout {
                DiffLayout::Unified => rows.extend(lines.map(Row::Line)),
                DiffLayout::Split => rows.extend(lines.filter_map(|at| self.pair(at))),
            }
        }
        rows
    }

    /// The side by side row a line starts. An added line with a partner is already in
    /// the row of that partner.
    fn pair(&self, at: usize) -> Option<Row> {
        match (self.lines[at].kind, self.partner[at]) {
            (LineKind::Context, _) => Some(Row::Pair(Some(at), Some(at))),
            (LineKind::Removed, new) => Some(Row::Pair(Some(at), new)),
            (LineKind::Added, None) => Some(Row::Pair(None, Some(at))),
            (LineKind::Added, Some(_)) => None,
        }
    }

    /// Line to show when the file is opened from here.
    pub fn first_line(&self) -> Option<u32> {
        let changed = self.lines.iter().find(|l| l.kind == LineKind::Added);
        changed
            .and_then(|line| line.new)
            .or_else(|| self.hunks.first().map(|hunk| hunk.new_start.max(1)))
    }
}

/// Width in a fixed-width font: tabs count for four.
pub fn columns(text: &str) -> usize {
    text.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `-`, `+` and space, one line each.
    fn file(hunks: &[&str]) -> FileDiff {
        let mut number = 0;
        let mut line = |mark: char| {
            number += 1;
            let (kind, old, new) = match mark {
                '-' => (LineKind::Removed, Some(number), None),
                '+' => (LineKind::Added, None, Some(number)),
                _ => (LineKind::Context, Some(number), Some(number)),
            };
            DiffLine {
                kind,
                old,
                new,
                text: format!("l{number}"),
            }
        };
        FileDiff {
            path: "src/a.rs".into(),
            old_path: None,
            kind: ChangeKind::Modified,
            binary: false,
            additions: 0,
            deletions: 0,
            hunks: hunks
                .iter()
                .map(|marks| Hunk {
                    header: String::new(),
                    old_start: 1,
                    new_start: 1,
                    lines: marks.chars().map(&mut line).collect(),
                })
                .collect(),
            truncated: false,
        }
    }

    #[test]
    fn replaced_lines_are_paired_in_order() {
        let model = FileModel::new(file(&[" --+", "+-++"]));
        let expected = [None, Some(3), None, Some(1), None, Some(6), Some(5), None];
        assert_eq!(model.partner, expected);
    }

    #[test]
    fn unified_rows_keep_every_line_under_its_hunk() {
        let model = FileModel::new(file(&["-+", " "]));
        let rows = model.rows(DiffLayout::Unified);
        let expected = [
            Row::Hunk(0),
            Row::Line(0),
            Row::Line(1),
            Row::Hunk(1),
            Row::Line(2),
        ];
        assert_eq!(rows, expected);
    }

    #[test]
    fn split_rows_show_each_line_once() {
        let model = FileModel::new(file(&[" --+", "-++"]));
        assert_eq!(
            model.rows(DiffLayout::Split),
            [
                Row::Hunk(0),
                Row::Pair(Some(0), Some(0)),
                Row::Pair(Some(1), Some(3)),
                Row::Pair(Some(2), None),
                Row::Hunk(1),
                Row::Pair(Some(4), Some(5)),
                Row::Pair(None, Some(6)),
            ]
        );
    }

    #[test]
    fn files_without_lines_have_no_rows() {
        let model = FileModel::new(file(&[]));
        assert!(model.rows(DiffLayout::Split).is_empty());
        assert_eq!((model.longest, model.first_line()), (0, None));
    }

    #[test]
    fn the_print_follows_the_content() {
        let print = |edit: fn(&mut FileDiff)| {
            let mut file = file(&["-+"]);
            edit(&mut file);
            FileModel::new(file).print
        };
        assert_eq!(print(|_| {}), print(|_| {}));
        assert_ne!(print(|_| {}), print(|f| f.hunks[0].lines[1].text.push('é')));
        assert_ne!(print(|_| {}), print(|f| f.truncated = true));
    }

    #[test]
    fn opening_goes_to_the_first_added_line() {
        assert_eq!(FileModel::new(file(&["  -+"])).first_line(), Some(4));
        assert_eq!(FileModel::new(file(&["-"])).first_line(), Some(1));
    }

    #[test]
    fn columns_count_characters_and_widen_tabs() {
        assert_eq!(columns("\té🦀"), 6);
    }
}

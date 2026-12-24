//! A file's changes, laid out in rows.

use crate::prefs::DiffLayout;
use rustycrew_proto::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

/// Unchanged lines git puts around a change.
const CONTEXT: usize = 3;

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

/// Unchanged lines that are left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    /// Numbers in the newer version. The end of the last gap is not known at first.
    pub from: u32,
    pub end: Option<u32>,
}

impl Gap {
    pub fn hidden(&self) -> Option<u32> {
        self.end.map(|end| end.saturating_sub(self.from))
    }
}

/// One row on screen. Numbers are indices into [`FileModel::lines`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// Index into [`FileModel::gaps`].
    Gap(usize),
    Line(usize),
    /// Old and new side by side.
    Pair(Option<usize>, Option<usize>),
}

#[derive(Clone, Debug)]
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
    /// What is hidden before each hunk, then after the last one.
    pub gaps: Vec<Option<Gap>>,
    /// For a removed line, the added line that replaces it, and the reverse.
    partner: Vec<Option<usize>>,
    /// Characters of the longest line.
    pub longest: usize,
    /// Changes whenever the diff of the file does.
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

/// The numbers of the first line of a hunk and of the line after its last, on one side.
/// Without lines on that side, git gives the number of the line before.
fn span(lines: &[DiffLine], start: u32, number: fn(&DiffLine) -> Option<u32>) -> Range<u32> {
    let first = lines.iter().find_map(number).unwrap_or(start + 1);
    let last = lines.iter().rev().find_map(number);
    first..last.map_or(first, |last| last + 1)
}

/// What the hunks leave out, in the newer version.
fn gaps(kind: ChangeKind, hunks: &[Hunk]) -> Vec<Option<Gap>> {
    let mut from = 1;
    let mut gaps: Vec<_> = hunks
        .iter()
        .map(|hunk| {
            let new = span(&hunk.lines, hunk.new_start, |line| line.new);
            let gap = Gap {
                from,
                end: Some(new.start),
            };
            from = new.end;
            gap.hidden().filter(|hidden| *hidden > 0).map(|_| gap)
        })
        .collect();
    // Git shows fewer lines after a change only where the file ends.
    let more = hunks.last().is_some_and(|hunk| {
        let after = hunk.lines.iter().rev();
        after
            .take_while(|line| line.kind == LineKind::Context)
            .count()
            >= CONTEXT
    });
    let whole = matches!(kind, ChangeKind::Added | ChangeKind::Deleted);
    gaps.push((more && !whole).then_some(Gap { from, end: None }));
    gaps
}

impl FileModel {
    pub fn new(file: FileDiff) -> Self {
        let print = print_of(&file);
        let mut model = Self {
            path: file.path,
            old_path: file.old_path,
            kind: file.kind,
            binary: file.binary,
            truncated: file.truncated,
            additions: file.additions,
            deletions: file.deletions,
            lines: Vec::new(),
            hunks: Vec::new(),
            gaps: Vec::new(),
            partner: Vec::new(),
            longest: 0,
            print,
        };
        model.gaps = gaps(model.kind, &file.hunks);
        model.lay_out(file.hunks);
        model
    }

    fn lay_out(&mut self, hunks: Vec<Hunk>) {
        let mut lines = Vec::new();
        self.hunks = Vec::with_capacity(hunks.len());
        self.partner = Vec::new();
        for hunk in hunks {
            let at = lines.len();
            self.hunks.push(HunkStart {
                at,
                len: hunk.lines.len(),
                header: hunk.header,
                old_start: hunk.old_start,
                new_start: hunk.new_start,
            });
            let pairs = partners(&hunk.lines);
            let pairs = pairs.into_iter().map(|other| other.map(|n| at + n));
            self.partner.extend(pairs);
            lines.extend(hunk.lines);
        }
        let longest = lines.iter().map(|line| columns(&line.text)).max();
        self.longest = longest.unwrap_or(0);
        self.lines = lines;
    }

    fn unpack(&self) -> Vec<Hunk> {
        let hunk = |hunk: &HunkStart| Hunk {
            header: hunk.header.clone(),
            old_start: hunk.old_start,
            new_start: hunk.new_start,
            lines: self.lines[hunk.at..hunk.at + hunk.len].to_vec(),
        };
        self.hunks.iter().map(hunk).collect()
    }

    /// The file with some hidden lines shown, and where they went among the lines.
    /// `None` when they are not at an end of that gap: it changed since they were asked.
    pub fn reveal(&self, at: usize, found: &FileLines) -> Option<(Self, Range<usize>)> {
        let gap = self.gaps.get(at)?.as_ref()?;
        let count = u32::try_from(found.lines.len()).ok()?;
        let end = gap.end.unwrap_or(found.total + 1);
        // The first gap has no hunk above to go on from.
        let below = found.from == gap.from && at > 0;
        let above = found.from + count == end;
        if !below && !above {
            return None;
        }
        let mut hunks = self.unpack();
        let mut gaps = self.gaps.clone();
        // Counted from the hunk before when there is one, else from the one after.
        let behind = at.checked_sub(1).and_then(|before| hunks.get(before));
        let shift = match (behind, hunks.get(at)) {
            (Some(hunk), _) => {
                let old = span(&hunk.lines, hunk.old_start, |line| line.old).end;
                i64::from(old) - i64::from(span(&hunk.lines, hunk.new_start, |line| line.new).end)
            }
            (None, Some(hunk)) => {
                let old = span(&hunk.lines, hunk.old_start, |line| line.old).start;
                i64::from(old) - i64::from(span(&hunk.lines, hunk.new_start, |line| line.new).start)
            }
            (None, None) => return None,
        };
        let shown = found
            .lines
            .iter()
            .zip(found.from..)
            .map(|(text, new)| DiffLine {
                kind: LineKind::Context,
                old: u32::try_from(i64::from(new) + shift).ok(),
                new: Some(new),
                text: text.clone(),
            });
        let place = if below {
            let before = &self.hunks[at - 1];
            hunks[at - 1].lines.extend(shown);
            before.at + before.len
        } else {
            let after = hunks.get_mut(at)?;
            after.lines.splice(0..0, shown);
            self.hunks[at].at
        };
        let left = if below {
            Gap {
                from: found.from + count,
                end: Some(end),
            }
        } else {
            Gap {
                from: gap.from,
                end: Some(found.from),
            }
        };
        gaps[at] = left.hidden().filter(|hidden| *hidden > 0).map(|_| left);
        // Lines that follow each other share their colours: a comment can go on.
        if gaps[at].is_none() && at > 0 && at < hunks.len() {
            let after = hunks.remove(at);
            hunks[at - 1].lines.extend(after.lines);
            gaps.remove(at);
        }
        let mut model = self.clone();
        model.gaps = gaps;
        model.lay_out(hunks);
        Some((model, place..place + found.lines.len()))
    }

    pub fn rows(&self, layout: DiffLayout) -> Vec<Row> {
        let mut rows = Vec::with_capacity(self.lines.len() + self.gaps.len());
        for at in 0..self.gaps.len() {
            if self.gaps[at].is_some() {
                rows.push(Row::Gap(at));
            }
            let Some(hunk) = self.hunks.get(at) else {
                continue;
            };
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

    /// Index of the first line that changed.
    pub fn first_change(&self) -> Option<usize> {
        self.lines
            .iter()
            .position(|line| line.kind != LineKind::Context)
    }

    /// Line to show when the file is opened from here.
    pub fn first_line(&self) -> Option<u32> {
        let changed = self.lines.iter().find(|l| l.kind == LineKind::Added);
        changed
            .and_then(|line| line.new)
            .or_else(|| self.hunks.first().map(|hunk| hunk.new_start.max(1)))
    }

    /// The largest line number.
    pub fn last_number(&self) -> u32 {
        let numbers = self.lines.iter().flat_map(|line| [line.old, line.new]);
        numbers.flatten().max().unwrap_or(0)
    }
}

/// Width in a fixed-width font: tabs count for four.
pub fn columns(text: &str) -> usize {
    text.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `-`, `+` and space, one line each. Each hunk starts at a line of the old file.
    fn file(hunks: &[(u32, &str)]) -> FileDiff {
        let mut shift = 0;
        let hunk = |(start, marks): &(u32, &str)| {
            let (mut old, mut new) = (*start, start.saturating_add_signed(shift));
            let first = (old, new);
            let lines = marks.chars().map(|mark| {
                let line = DiffLine {
                    kind: match mark {
                        '-' => LineKind::Removed,
                        '+' => LineKind::Added,
                        _ => LineKind::Context,
                    },
                    old: (mark != '+').then_some(old),
                    new: (mark != '-').then_some(new),
                    text: format!("{mark}{old}"),
                };
                old += u32::from(mark != '+');
                new += u32::from(mark != '-');
                line
            });
            let lines = lines.collect();
            shift = i32::try_from(new).unwrap() - i32::try_from(old).unwrap();
            Hunk {
                header: String::new(),
                old_start: first.0,
                new_start: first.1,
                lines,
            }
        };
        FileDiff {
            path: "src/a.rs".into(),
            old_path: None,
            kind: ChangeKind::Modified,
            binary: false,
            additions: 0,
            deletions: 0,
            hunks: hunks.iter().map(hunk).collect(),
            truncated: false,
        }
    }

    fn found(from: u32, count: usize, total: u32) -> FileLines {
        FileLines {
            from,
            lines: vec![String::from("x"); count],
            total,
        }
    }

    fn numbers(model: &FileModel) -> Vec<(Option<u32>, Option<u32>)> {
        model
            .lines
            .iter()
            .map(|line| (line.old, line.new))
            .collect()
    }

    #[test]
    fn replaced_lines_are_paired_in_order() {
        let model = FileModel::new(file(&[(1, " --+"), (5, "+-++")]));
        let expected = [None, Some(3), None, Some(1), None, Some(6), Some(5), None];
        assert_eq!(model.partner, expected);
    }

    #[test]
    fn hidden_lines_are_counted_in_the_newer_version() {
        let model = FileModel::new(file(&[(10, " +++ "), (20, "- "), (22, "+   ")]));
        let gap = |from, end| Some(Gap { from, end });
        let expected = [
            gap(1, Some(10)),
            gap(15, Some(23)),
            // The third hunk follows the second one: nothing is hidden.
            None,
            gap(28, None),
        ];
        assert_eq!(model.gaps, expected);
        // Two lines after the change: the file ends there.
        assert_eq!(FileModel::new(file(&[(1, "+  ")])).gaps, [None, None]);
        let mut new = file(&[(1, "+   ")]);
        new.kind = ChangeKind::Added;
        assert_eq!(FileModel::new(new).gaps, [None, None]);
    }

    #[test]
    fn unified_rows_keep_every_line_under_its_gap() {
        let model = FileModel::new(file(&[(1, "-+"), (9, " ")]));
        let rows = model.rows(DiffLayout::Unified);
        let expected = [Row::Line(0), Row::Line(1), Row::Gap(1), Row::Line(2)];
        assert_eq!(rows, expected);
    }

    #[test]
    fn split_rows_show_each_line_once() {
        let model = FileModel::new(file(&[(1, " --+"), (9, "-++")]));
        assert_eq!(
            model.rows(DiffLayout::Split),
            [
                Row::Pair(Some(0), Some(0)),
                Row::Pair(Some(1), Some(3)),
                Row::Pair(Some(2), None),
                Row::Gap(1),
                Row::Pair(Some(4), Some(5)),
                Row::Pair(None, Some(6)),
            ]
        );
    }

    #[test]
    fn a_whole_gap_joins_the_hunks_around_it() {
        // New lines 1-3, then 4-6 hidden, then 7-9.
        let model = FileModel::new(file(&[(1, " + "), (6, "   ")]));
        assert_eq!(
            model.gaps[1],
            Some(Gap {
                from: 4,
                end: Some(7)
            })
        );
        let (model, place) = model.reveal(1, &found(4, 3, 40)).unwrap();
        assert_eq!(place, 3..6);
        assert_eq!((model.hunks.len(), model.gaps.len()), (1, 2));
        let new: Vec<_> = model.lines.iter().map(|line| line.new.unwrap()).collect();
        assert_eq!(new, (1..=9).collect::<Vec<_>>());
        assert_eq!(numbers(&model)[3], (Some(3), Some(4)));
        assert_eq!(numbers(&model)[8], (Some(8), Some(9)));
    }

    #[test]
    fn gaps_open_from_either_end() {
        let model = FileModel::new(file(&[(1, " "), (100, " ")]));
        let (down, place) = model.reveal(1, &found(2, 10, 200)).unwrap();
        assert_eq!((place, down.hunks[0].len), (1..11, 11));
        assert_eq!(
            down.gaps[1],
            Some(Gap {
                from: 12,
                end: Some(100)
            })
        );
        let (up, place) = model.reveal(1, &found(90, 10, 200)).unwrap();
        assert_eq!((place, up.hunks[1].len), (1..11, 11));
        assert_eq!(
            up.gaps[1],
            Some(Gap {
                from: 2,
                end: Some(90)
            })
        );
        assert_eq!(numbers(&up)[1], (Some(90), Some(90)));
        // An answer for a gap that has moved.
        assert!(model.reveal(1, &found(5, 10, 200)).is_none());
        assert!(model.reveal(7, &found(2, 1, 200)).is_none());
    }

    #[test]
    fn the_start_and_the_end_of_a_file_open_too() {
        let model = FileModel::new(file(&[(4, "+   ")]));
        let (top, place) = model.reveal(0, &found(1, 3, 9)).unwrap();
        assert_eq!((place, top.gaps[0].clone()), (0..3, None));
        assert_eq!(numbers(&top)[0], (Some(1), Some(1)));
        let (end, place) = model.reveal(1, &found(8, 2, 9)).unwrap();
        assert_eq!((place, end.gaps[1].clone()), (4..6, None));
        assert_eq!(numbers(&end)[5], (Some(8), Some(9)));
        // Nothing after the last hunk after all.
        let (same, place) = model.reveal(1, &found(8, 0, 7)).unwrap();
        assert_eq!((place, same.gaps[1].clone()), (4..4, None));
        // More than one answer holds: the count is known now.
        let (part, _) = model.reveal(1, &found(8, 2, 90)).unwrap();
        assert_eq!(part.gaps[1].as_ref().and_then(Gap::hidden), Some(81));
    }

    #[test]
    fn files_without_lines_have_no_rows() {
        let model = FileModel::new(file(&[]));
        assert!(model.rows(DiffLayout::Split).is_empty());
        assert_eq!((model.longest, model.first_line()), (0, None));
        assert_eq!((model.first_change(), model.last_number()), (None, 0));
    }

    #[test]
    fn the_print_follows_the_content() {
        let print = |edit: fn(&mut FileDiff)| {
            let mut file = file(&[(1, "-+")]);
            edit(&mut file);
            FileModel::new(file).print
        };
        assert_eq!(print(|_| {}), print(|_| {}));
        assert_ne!(print(|_| {}), print(|f| f.hunks[0].lines[1].text.push('é')));
        assert_ne!(print(|_| {}), print(|f| f.truncated = true));
    }

    #[test]
    fn opening_goes_to_the_first_added_line() {
        assert_eq!(FileModel::new(file(&[(1, "  -+")])).first_line(), Some(3));
        assert_eq!(FileModel::new(file(&[(1, "-")])).first_line(), Some(1));
    }

    #[test]
    fn columns_count_characters_and_widen_tabs() {
        assert_eq!(columns("\té🦀"), 6);
    }
}

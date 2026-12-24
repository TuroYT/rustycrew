//! The difference between two texts, line by line.

use rustycrew_proto::{ChangeKind, DiffLine, FileDiff, Hunk, LineKind};
use std::ops::Range;

/// Largest table compared, in cells. Beyond it, everything between the common start and
/// the common end counts as changed.
const MAX_LINE_CELLS: usize = 4_000_000;
/// Unchanged lines kept around a change.
const CONTEXT: usize = 3;

/// Index pairs of a longest common subsequence, ascending.
fn common<T: PartialEq>(a: &[T], b: &[T], max_cells: usize) -> Vec<(usize, usize)> {
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (rest_a, rest_b) = (&a[start..], &b[start..]);
    let end = rest_a
        .iter()
        .rev()
        .zip(rest_b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (mid_a, mid_b) = (&rest_a[..rest_a.len() - end], &rest_b[..rest_b.len() - end]);
    let mut pairs: Vec<_> = (0..start).map(|at| (at, at)).collect();
    pairs.extend(
        middle(mid_a, mid_b, max_cells)
            .into_iter()
            .map(|(x, y)| (start + x, start + y)),
    );
    let (tail_a, tail_b) = (a.len() - end, b.len() - end);
    pairs.extend((0..end).map(|at| (tail_a + at, tail_b + at)));
    pairs
}

fn middle<T: PartialEq>(a: &[T], b: &[T], max_cells: usize) -> Vec<(usize, usize)> {
    let width = b.len() + 1;
    if a.is_empty() || b.is_empty() || (a.len() + 1).saturating_mul(width) > max_cells {
        return Vec::new();
    }
    // `table[x][y]` is the length of the best match of `a[x..]` with `b[y..]`.
    let mut table = vec![0u32; (a.len() + 1) * width];
    for x in (0..a.len()).rev() {
        for y in (0..b.len()).rev() {
            table[x * width + y] = if a[x] == b[y] {
                table[(x + 1) * width + y + 1] + 1
            } else {
                table[(x + 1) * width + y].max(table[x * width + y + 1])
            };
        }
    }
    let (mut x, mut y) = (0, 0);
    let mut pairs = Vec::new();
    while x < a.len() && y < b.len() {
        if a[x] == b[y] {
            pairs.push((x, y));
            (x, y) = (x + 1, y + 1);
        } else if table[(x + 1) * width + y] >= table[x * width + y + 1] {
            x += 1;
        } else {
            y += 1;
        }
    }
    pairs
}

/// The difference between two versions of a file, as git would show it.
pub fn compare(path: &str, old: &str, new: &str) -> FileDiff {
    let split = |text: &str| -> Vec<String> { text.lines().map(str::to_owned).collect() };
    let (old, new) = (split(old), split(new));
    let mut lines = Vec::with_capacity(old.len().max(new.len()));
    let (mut x, mut y) = (0, 0);
    let end = (old.len(), new.len());
    for (to_x, to_y) in common(&old, &new, MAX_LINE_CELLS).into_iter().chain([end]) {
        lines.extend((x..to_x).map(|at| line(LineKind::Removed, Some(at), None, &old[at])));
        lines.extend((y..to_y).map(|at| line(LineKind::Added, None, Some(at), &new[at])));
        if (to_x, to_y) != end {
            lines.push(line(LineKind::Context, Some(to_x), Some(to_y), &old[to_x]));
        }
        (x, y) = (to_x + 1, to_y + 1);
    }
    let count = |kind| lines.iter().filter(|line| line.kind == kind).count() as u32;
    FileDiff {
        path: path.to_owned(),
        old_path: None,
        kind: ChangeKind::Modified,
        binary: false,
        additions: count(LineKind::Added),
        deletions: count(LineKind::Removed),
        hunks: hunks(&lines),
        truncated: false,
    }
}

fn line(kind: LineKind, old: Option<usize>, new: Option<usize>, text: &str) -> DiffLine {
    let number = |at: usize| at as u32 + 1;
    DiffLine {
        kind,
        old: old.map(number),
        new: new.map(number),
        text: text.to_owned(),
    }
}

/// Keeps the changes and a few lines around them.
fn hunks(lines: &[DiffLine]) -> Vec<Hunk> {
    let mut spans: Vec<Range<usize>> = Vec::new();
    for (at, _) in lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.kind != LineKind::Context)
    {
        let span = at.saturating_sub(CONTEXT)..(at + CONTEXT + 1).min(lines.len());
        match spans.last_mut() {
            Some(last) if span.start <= last.end => last.end = span.end,
            _ => spans.push(span),
        }
    }
    let first = |lines: &[DiffLine], number: fn(&DiffLine) -> Option<u32>| {
        lines.iter().find_map(number).unwrap_or(0)
    };
    spans
        .into_iter()
        .map(|span| {
            let lines = lines[span].to_vec();
            Hunk {
                header: String::new(),
                old_start: first(&lines, |line| line.old),
                new_start: first(&lines, |line| line.new),
                lines,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_texts_only_share_their_ends() {
        assert!(common(&[1, 2, 3], &[9, 2, 8], 4).is_empty());
        assert_eq!(common(&[1, 2, 3], &[9, 2, 8], 16), [(1, 1)]);
        assert_eq!(common(&[1, 2, 3], &[1, 9, 3], 0), [(0, 0), (2, 2)]);
    }

    #[test]
    fn comparing_texts_gives_numbered_hunks_with_context() {
        let old: String = (1..=20).map(|n| format!("{n}\n")).collect();
        let new = old.replace("10\n", "ten\n").replace("\n20\n", "\n20\n21\n");
        let diff = compare("a", &old, &new);
        assert_eq!((diff.additions, diff.deletions), (2, 1));
        assert_eq!(diff.hunks.len(), 2);
        let first = &diff.hunks[0];
        assert_eq!(
            (first.old_start, first.new_start, first.lines.len()),
            (7, 7, 8)
        );
        assert_eq!(first.lines[3].text, "10");
        assert_eq!((first.lines[4].old, first.lines[4].new), (None, Some(10)));
        let last = diff.hunks[1].lines.last().unwrap();
        assert_eq!((last.text.as_str(), last.new), ("21", Some(21)));
    }

    #[test]
    fn comparing_edges() {
        assert!(compare("a", "", "").hunks.is_empty());
        assert!(compare("a", "x\n", "x\n").hunks.is_empty());
        let created = compare("a", "", "x\ny");
        assert_eq!((created.additions, created.deletions), (2, 0));
        let emptied = compare("a", "x\ny", "");
        assert_eq!((emptied.additions, emptied.deletions), (0, 2));
        assert_eq!(emptied.hunks[0].new_start, 0);
    }

    #[test]
    fn close_changes_share_a_hunk() {
        let lines = |edit: &[usize]| -> String {
            (0..30)
                .map(|n| format!("{}\n", if edit.contains(&n) { n + 100 } else { n }))
                .collect()
        };
        assert_eq!(compare("a", &lines(&[]), &lines(&[5, 12])).hunks.len(), 1);
        assert_eq!(compare("a", &lines(&[]), &lines(&[5, 13])).hunks.len(), 2);
    }
}

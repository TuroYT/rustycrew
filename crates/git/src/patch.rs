//! Reads the output of `git diff --raw --numstat --patch -z`.
//!
//! The first two parts give exact paths, kinds and counts; the patches only add content.
//! Nothing is guessed from patch headers, whose paths are quoted and ambiguous.

use crate::files::lossy;
use rustycrew_proto::*;
use std::collections::HashMap;

pub(crate) struct Limits {
    pub file: usize,
    pub total: usize,
}

impl Limits {
    pub const DEFAULT: Self = Self {
        file: 400 * 1024,
        total: 4 * 1024 * 1024,
    };
}

/// What a line weighs on the wire besides its text.
const LINE_COST: usize = 40;

struct Counts {
    additions: u32,
    deletions: u32,
    binary: bool,
}

/// `cut` tells that git was stopped before the end.
pub(crate) fn parse(output: &[u8], cut: bool, limits: &Limits) -> Vec<FileDiff> {
    let mut rest = output;
    let mut changes = Vec::new();
    while rest.first() == Some(&b':') {
        let Some(change) = raw(&mut rest) else {
            break;
        };
        changes.push(change);
    }
    let mut counts = HashMap::new();
    while rest
        .first()
        .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'-')
    {
        let Some((path, count)) = numstat(&mut rest) else {
            break;
        };
        counts.insert(path, count);
    }
    let patches = rest.strip_prefix(b"\0").unwrap_or(rest);

    let mut headers = Vec::new();
    let mut files = Vec::new();
    for change in changes {
        // Without counts nothing is left to show, once white space is ignored.
        let Some(count) = counts.get(change.path) else {
            continue;
        };
        headers.push(header(change.old.unwrap_or(change.path), change.path));
        files.push(FileDiff {
            path: lossy(change.path),
            old_path: (change.kind == ChangeKind::Renamed)
                .then(|| change.old.map(lossy))
                .flatten(),
            kind: change.kind,
            binary: count.binary,
            additions: count.additions,
            deletions: count.deletions,
            hunks: Vec::new(),
            truncated: false,
        });
    }
    Patches {
        headers,
        files,
        limits,
        current: 0,
        inside: false,
        in_hunk: false,
        file_size: 0,
        total_size: 0,
        old: 0,
        new: 0,
    }
    .read(patches, cut)
}

/// Files, added lines and deleted lines of `git diff --numstat -z`. A binary file counts
/// as a file and adds no line.
pub(crate) fn totals(output: &[u8]) -> (u32, u32, u32) {
    let mut rest = output;
    let (mut files, mut additions, mut deletions) = (0u32, 0u32, 0u32);
    while !rest.is_empty() {
        let Some((_, counts)) = numstat(&mut rest) else {
            break;
        };
        files = files.saturating_add(1);
        additions = additions.saturating_add(counts.additions);
        deletions = deletions.saturating_add(counts.deletions);
    }
    (files, additions, deletions)
}

struct Change<'a> {
    kind: ChangeKind,
    old: Option<&'a [u8]>,
    path: &'a [u8],
}

/// Takes the bytes before the next NUL.
fn field<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let end = rest.iter().position(|byte| *byte == 0)?;
    let field = &rest[..end];
    *rest = &rest[end + 1..];
    Some(field)
}

/// `:<modes and hashes> <letter><score>`, the path, and the new path of a rename or copy.
fn raw<'a>(rest: &mut &'a [u8]) -> Option<Change<'a>> {
    let letter = *field(rest)?.rsplit(|byte| *byte == b' ').next()?.first()?;
    let path = field(rest)?;
    let (kind, old, path) = match letter {
        b'R' => (ChangeKind::Renamed, Some(path), field(rest)?),
        b'C' => (ChangeKind::Added, Some(path), field(rest)?),
        b'A' => (ChangeKind::Added, None, path),
        b'D' => (ChangeKind::Deleted, None, path),
        _ => (ChangeKind::Modified, None, path),
    };
    Some(Change { kind, old, path })
}

/// `<added>\t<deleted>\t<path>`, or an empty path followed by both sides of a rename.
fn numstat<'a>(rest: &mut &'a [u8]) -> Option<(&'a [u8], Counts)> {
    let record = field(rest)?;
    let mut parts = record.splitn(3, |byte| *byte == b'\t');
    let (added, deleted, mut path) = (parts.next()?, parts.next()?, parts.next()?);
    if path.is_empty() {
        field(rest)?;
        path = field(rest)?;
    }
    let number = |text: &[u8]| {
        std::str::from_utf8(text)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    };
    let counts = Counts {
        additions: number(added),
        deletions: number(deleted),
        binary: added == b"-",
    };
    Some((path, counts))
}

/// The line that starts a patch.
fn header(old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut line = b"diff --git ".to_vec();
    quote(&[b"a/", old].concat(), &mut line);
    line.push(b' ');
    quote(&[b"b/", new].concat(), &mut line);
    line
}

/// Git's C style quoting with `core.quotePath=false`.
fn quote(path: &[u8], line: &mut Vec<u8>) {
    let special = |byte: &u8| byte.is_ascii_control() || matches!(byte, b'"' | b'\\');
    if !path.iter().any(special) {
        line.extend_from_slice(path);
        return;
    }
    line.push(b'"');
    for byte in path {
        match byte {
            b'"' | b'\\' => line.extend([b'\\', *byte]),
            7 => line.extend(b"\\a"),
            8 => line.extend(b"\\b"),
            b'\t' => line.extend(b"\\t"),
            b'\n' => line.extend(b"\\n"),
            11 => line.extend(b"\\v"),
            12 => line.extend(b"\\f"),
            b'\r' => line.extend(b"\\r"),
            byte if byte.is_ascii_control() => line.extend(format!("\\{byte:03o}").bytes()),
            byte => line.push(*byte),
        }
    }
    line.push(b'"');
}

struct Patches<'a> {
    headers: Vec<Vec<u8>>,
    files: Vec<FileDiff>,
    limits: &'a Limits,
    /// The file being read, valid while `inside`.
    current: usize,
    inside: bool,
    /// `--- a/x` is a header before the first hunk, and a removed line after.
    in_hunk: bool,
    file_size: usize,
    total_size: usize,
    old: u32,
    new: u32,
}

impl Patches<'_> {
    fn read(mut self, patches: &[u8], cut: bool) -> Vec<FileDiff> {
        for line in patches.split_inclusive(|byte| *byte == b'\n') {
            let Some(line) = line.strip_suffix(b"\n") else {
                // Git ends every line, so this one is not whole.
                break;
            };
            if line.starts_with(b"diff --git ") {
                self.open(line);
            } else if self.inside {
                self.line(line);
            }
        }
        if cut {
            let unread = if self.inside { self.current } else { 0 };
            for file in &mut self.files[unread..] {
                file.truncated = true;
            }
        }
        self.files
    }

    /// Patches come in the order of the files. A file that became a symlink has two.
    fn open(&mut self, line: &[u8]) {
        self.in_hunk = false;
        let from = if self.inside { self.current } else { 0 };
        let found = self.headers[from..].iter().position(|known| known == line);
        if let Some(step) = found {
            if step > 0 {
                self.file_size = 0;
            }
            self.current = from + step;
            self.inside = true;
        }
    }

    fn line(&mut self, line: &[u8]) {
        if line.starts_with(b"@@ ") {
            self.hunk(line);
            self.in_hunk = true;
            return;
        }
        if !self.in_hunk {
            return;
        }
        let (Some((marker, text)), Some(file)) =
            (line.split_first(), self.files.get_mut(self.current))
        else {
            return;
        };
        let Some(hunk) = file.hunks.last_mut().filter(|_| !file.truncated) else {
            return;
        };
        let kind = match marker {
            b' ' => LineKind::Context,
            b'+' => LineKind::Added,
            b'-' => LineKind::Removed,
            // "\ No newline at end of file"
            _ => return,
        };
        let text = String::from_utf8_lossy(text);
        let size = text.len() + LINE_COST;
        if self.file_size + size > self.limits.file || self.total_size + size > self.limits.total {
            file.truncated = true;
            if hunk.lines.is_empty() {
                file.hunks.pop();
            }
            return;
        }
        self.file_size += size;
        self.total_size += size;
        let (old, new) = (self.old, self.new);
        if kind != LineKind::Added {
            self.old += 1;
        }
        if kind != LineKind::Removed {
            self.new += 1;
        }
        hunk.lines.push(DiffLine {
            kind,
            old: (kind != LineKind::Added).then_some(old),
            new: (kind != LineKind::Removed).then_some(new),
            text: text.into_owned(),
        });
    }

    /// `@@ -1,2 +3,4 @@ fn name()`
    fn hunk(&mut self, line: &[u8]) {
        let line = String::from_utf8_lossy(line);
        let mut parts = line.splitn(5, ' ');
        let start = |part: Option<&str>| {
            part.and_then(|part| part.get(1..)?.split(',').next()?.parse().ok())
                .unwrap_or(0)
        };
        parts.next();
        self.old = start(parts.next());
        self.new = start(parts.next());
        parts.next();
        if let Some(file) = self.files.get_mut(self.current)
            && !file.truncated
        {
            file.hunks.push(Hunk {
                header: parts.next().unwrap_or_default().to_owned(),
                old_start: self.old,
                new_start: self.new,
                lines: Vec::new(),
            });
        }
    }
}

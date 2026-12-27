//! Lines of a file that may hold anything, one in memory at a time.

use serde_json::Value;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

/// Longer lines are passed over. The largest real ones hold a few images.
const MAX_LINE: usize = 32 * 1024 * 1024;

pub(crate) struct Lines<R> {
    reader: R,
    line: Vec<u8>,
    max: usize,
    /// Bytes up to the end of the last whole line.
    read: u64,
}

impl Lines<BufReader<File>> {
    /// From this byte on, which has to begin a line.
    pub fn open(path: &Path, from: u64) -> io::Result<Self> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(from))?;
        let mut lines = Self::new(BufReader::with_capacity(256 * 1024, file), MAX_LINE);
        lines.read = from;
        Ok(lines)
    }
}

impl Lines<io::Cursor<Vec<u8>>> {
    /// The first `limit` bytes. Also tells whether that is all of the file.
    pub fn head(path: &Path, limit: u64) -> io::Result<(Self, bool)> {
        let mut bytes = Vec::new();
        File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
        let whole = bytes.len() as u64 <= limit;
        bytes.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        Ok((Self::new(io::Cursor::new(bytes), MAX_LINE), whole))
    }

    /// The lines that begin in the last `limit` bytes.
    pub fn tail(path: &Path, limit: u64) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let start = file.metadata()?.len().saturating_sub(limit);
        // One byte earlier, to know whether a line begins right there.
        file.seek(SeekFrom::Start(start.saturating_sub(1)))?;
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        let mut reader = io::Cursor::new(bytes);
        if start > 0 {
            reader.skip_until(b'\n')?;
        }
        Ok(Self::new(reader, MAX_LINE))
    }
}

impl<R: BufRead> Lines<R> {
    /// The lines of anything, with the same limit as those of a file.
    pub fn of(reader: R) -> Self {
        Self::new(reader, MAX_LINE)
    }

    fn new(reader: R, max: usize) -> Self {
        Self {
            reader,
            line: Vec::new(),
            max,
            read: 0,
        }
    }

    pub fn read(&self) -> u64 {
        self.read
    }

    /// The next line that is not too long. The last one may be half written.
    pub fn next(&mut self) -> io::Result<Option<&[u8]>> {
        loop {
            self.line.clear();
            let mut start = (&mut self.reader).take(self.max as u64 + 1);
            let mut length = start.read_until(b'\n', &mut self.line)? as u64;
            if length == 0 {
                return Ok(None);
            }
            let whole = self.line.last() == Some(&b'\n');
            let too_long = !whole && self.line.len() > self.max;
            if too_long {
                length += self.reader.skip_until(b'\n')? as u64;
            }
            if whole || too_long {
                self.read += length;
            }
            if !too_long {
                return Ok(Some(&self.line));
            }
        }
    }

    /// The next line that is JSON and that `wanted` accepts.
    pub fn record(&mut self, wanted: impl Fn(&[u8]) -> bool) -> io::Result<Option<Value>> {
        while let Some(line) = self.next()? {
            if wanted(line)
                && let Ok(record) = serde_json::from_slice(line)
            {
                return Ok(Some(record));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &[u8], max: usize) -> (Vec<String>, u64) {
        let mut lines = Lines::new(text, max);
        let mut found = Vec::new();
        while let Some(line) = lines.next().unwrap() {
            found.push(String::from_utf8_lossy(line).trim_end().to_owned());
        }
        (found, lines.read())
    }

    #[test]
    fn long_lines_are_passed_over() {
        assert_eq!(all(b"", 4), (vec![], 0));
        assert_eq!(all(b"\n", 4), (vec!["".into()], 1));
        // Four bytes with the end of line fit, and four without.
        assert_eq!(all(b"abcd\nef\n", 4), (vec!["abcd".into(), "ef".into()], 8));
        assert_eq!(all(b"abcde\nef\n", 4), (vec!["ef".into()], 9));
        assert_eq!(all(b"ab\nabcdefghi", 4), (vec!["ab".into()], 12));
    }

    #[test]
    fn a_half_written_line_is_not_counted_as_read() {
        assert_eq!(all(b"ab\ncd", 9), (vec!["ab".into(), "cd".into()], 3));
    }

    #[test]
    fn head_and_tail_keep_whole_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        std::fs::write(&path, "1\n\"\u{e9}\"\n3\n").unwrap();
        let tail = |limit| {
            let mut lines = Lines::tail(&path, limit).unwrap();
            let mut found = Vec::new();
            while let Some(value) = lines.record(|_| true).unwrap() {
                found.push(value);
            }
            found.len()
        };
        // 2 + 5 + 2 bytes.
        assert_eq!(
            [0, 1, 2, 3, 6, 7, 8, 9, 99].map(tail),
            [0, 0, 1, 1, 1, 2, 2, 3, 3]
        );
        let head = |limit| {
            let (mut lines, whole) = Lines::head(&path, limit).unwrap();
            let mut found = 0;
            while lines.record(|_| true).unwrap().is_some() {
                found += 1;
            }
            (found, whole)
        };
        // The fourth byte is the middle of a character.
        assert_eq!(head(4), (1, false));
        assert_eq!(head(8), (3, false));
        assert_eq!(head(9), (3, true));
    }
}

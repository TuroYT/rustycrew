//! Finding text in every file of a diff.

use super::model::FileModel;
use leptos::prelude::*;
use std::ops::Range;
use std::sync::Arc;

/// Matches counted at most, so that a single letter does not hold the page.
const MAX_HITS: usize = 5_000;

/// Text to look for, whatever the case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Needle(Vec<char>);

impl Needle {
    pub fn new(text: &str) -> Self {
        Self(text.chars().flat_map(char::to_lowercase).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Byte ranges of the matches in a line, which do not overlap.
    pub fn find(&self, text: &str) -> Vec<Range<usize>> {
        if self.is_empty() || text.len() < self.0.len() {
            return Vec::new();
        }
        let letters: Vec<(char, usize, usize)> = text
            .char_indices()
            .flat_map(|(at, letter)| {
                let end = at + letter.len_utf8();
                letter.to_lowercase().map(move |lower| (lower, at, end))
            })
            .collect();
        let mut found = Vec::new();
        let mut at = 0;
        while at + self.0.len() <= letters.len() {
            let here = &letters[at..at + self.0.len()];
            if here
                .iter()
                .map(|letter| letter.0)
                .eq(self.0.iter().copied())
            {
                found.push(here[0].1..here[here.len() - 1].2);
                at += self.0.len();
            } else {
                at += 1;
            }
        }
        found
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    /// Index among the lines of the file.
    pub line: usize,
    pub range: Range<usize>,
}

/// The matches of all files, in the order of the page.
pub fn hits(files: &[Arc<FileModel>], needle: &Needle) -> Vec<Hit> {
    if needle.is_empty() {
        return Vec::new();
    }
    let of_file = |file: &Arc<FileModel>| {
        let file = file.clone();
        (0..file.lines.len()).flat_map(move |line| {
            let path = file.path.clone();
            let found = needle.find(&file.lines[line].text);
            found.into_iter().map(move |range| Hit {
                path: path.clone(),
                line,
                range,
            })
        })
    };
    files.iter().flat_map(of_file).take(MAX_HITS).collect()
}

/// The search of the panel.
#[derive(Clone, Copy)]
pub struct Find {
    pub open: RwSignal<bool>,
    /// Changes each time the shortcut is pressed.
    pub asked: RwSignal<u32>,
    pub query: RwSignal<String>,
    /// Empty while the search is closed.
    pub needle: Memo<Needle>,
    pub at: RwSignal<Option<usize>>,
    /// The match gone to last.
    pub now: RwSignal<Option<Hit>>,
}

impl Default for Find {
    fn default() -> Self {
        let (open, query) = (RwSignal::new(false), RwSignal::new(String::new()));
        Self {
            open,
            asked: RwSignal::new(0),
            query,
            needle: Memo::new(move |_| {
                let shown = open.get();
                query.with(|query| Needle::new(if shown { query } else { "" }))
            }),
            at: RwSignal::new(None),
            now: RwSignal::new(None),
        }
    }
}

impl Find {
    pub fn ask(&self) {
        self.open.set(true);
        self.asked.update(|times| *times += 1);
    }

    pub fn close(&self) {
        self.open.set(false);
        self.at.set(None);
        self.now.set(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::diff::align::compare;

    #[test]
    fn matches_ignore_case_and_keep_letters_whole() {
        let find = |needle: &str, text: &str| -> Vec<(usize, usize)> {
            let found = Needle::new(needle).find(text);
            found.iter().map(|range| (range.start, range.end)).collect()
        };
        assert_eq!(find("é", "É été"), [(0, 2), (3, 5), (6, 8)]);
        assert_eq!(find("aa", "aaa"), [(0, 2)]);
        assert_eq!(find("🦀b", "a🦀B"), [(1, 6)]);
        // One letter that becomes two in lower case.
        assert_eq!(find("i", "İ"), [(0, 2)]);
        for (needle, text) in [("", "a"), ("a", ""), ("ab", "a"), ("x", "abc")] {
            assert!(find(needle, text).is_empty(), "{needle} {text}");
        }
    }

    #[test]
    fn hits_follow_files_then_lines() {
        let file = |path, new| Arc::new(FileModel::new(compare(path, "", new)));
        let files = [file("a", "x\ny x"), file("b", "x")];
        let places: Vec<_> = hits(&files, &Needle::new("X"))
            .into_iter()
            .map(|hit| (hit.path, hit.line, hit.range.start))
            .collect();
        let at = |path: &str, line, start| (path.to_owned(), line, start);
        assert_eq!(places, [at("a", 0, 0), at("a", 1, 2), at("b", 0, 0)]);
        assert!(hits(&files, &Needle::default()).is_empty());
        let long = file("c", &"x".repeat(MAX_HITS + 1));
        assert_eq!(hits(&[long], &Needle::new("x")).len(), MAX_HITS);
    }
}

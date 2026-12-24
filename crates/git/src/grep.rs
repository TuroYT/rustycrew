//! Text search through the files git would list: tracked ones and untracked ones that
//! `.gitignore` does not hide.
//!
//! Patterns run through the `regex` crate, whose search time grows with the text and never
//! faster, so no pattern can hang the server. Time, matches, file sizes and the size of the
//! compiled pattern are bounded anyway.

use crate::exec::blocking;
use crate::files::{RawPath, Tree, lossy, path_of};
use crate::{Result, invalid};
use regex::{Regex, RegexBuilder};
use rustycrew_proto::{GrepMatch, GrepResult, MAX_GREP_LINE_CHARS};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

/// Matches returned when the caller does not say.
pub const DEFAULT_MATCHES: u32 = 100;
/// The most matches one search returns.
pub const MAX_MATCHES: u32 = 500;
/// Longest query, in characters.
pub const MAX_QUERY_CHARS: usize = 500;
/// Time a search may take before it returns what it has.
const TIME_LIMIT: Duration = Duration::from_secs(5);
/// Files above this size are skipped: they are logs, dumps and bundles.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FILES: usize = 100_000;
/// Only this much of a line is searched, so that a minified bundle costs little.
const MAX_SEARCHED_CHARS: usize = 4000;
const BINARY_SNIFF: usize = 8000;
/// Compiled size above which a pattern is refused.
const PATTERN_BYTES: usize = 1 << 20;

#[derive(Clone, Debug)]
pub struct GrepSpec {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// `query` is a regular expression, not text.
    pub regex: bool,
    pub limit: u32,
}

/// Searches `paths` (relative to `root`, as git or a walk lists them) in their order. An
/// empty query finds nothing. A file behind a symlink is not read: it could be anywhere.
pub async fn grep(root: &Path, paths: Vec<String>, spec: &GrepSpec) -> Result<GrepResult> {
    let Some(pattern) = compile(spec)? else {
        return Ok(GrepResult::default());
    };
    let limit = match spec.limit {
        0 => DEFAULT_MATCHES,
        limit => limit.min(MAX_MATCHES),
    } as usize;
    let root = root.to_owned();
    blocking(move || {
        let paths = paths.into_iter().map(String::into_bytes).collect();
        Ok(search(&root, paths, &pattern, limit, TIME_LIMIT))
    })
    .await
}

/// `None` for an empty query.
fn compile(spec: &GrepSpec) -> Result<Option<Regex>> {
    if spec.query.is_empty() {
        return Ok(None);
    }
    if spec.query.chars().count() > MAX_QUERY_CHARS {
        return invalid(format!(
            "The search text can have {MAX_QUERY_CHARS} characters at most."
        ));
    }
    let body = if spec.regex {
        spec.query.clone()
    } else {
        regex::escape(&spec.query)
    };
    let body = if spec.whole_word {
        // A text that starts or ends with a symbol has no word edge to hold on to there.
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let before = if !spec.regex && !word(spec.query.chars().next()) {
            ""
        } else {
            r"\b"
        };
        let after = if !spec.regex && !word(spec.query.chars().next_back()) {
            ""
        } else {
            r"\b"
        };
        format!("{before}(?:{body}){after}")
    } else {
        body
    };
    RegexBuilder::new(&body)
        .case_insensitive(!spec.case_sensitive)
        .size_limit(PATTERN_BYTES)
        .dfa_size_limit(PATTERN_BYTES * 8)
        .build()
        .map(Some)
        .map_err(|error| {
            let first = error.to_string();
            let reason = first.lines().last().unwrap_or("it cannot be read");
            crate::GitError::Invalid(format!("This is not a valid pattern: {}", reason.trim()))
        })
}

fn search(
    root: &Path,
    paths: Vec<RawPath>,
    pattern: &Regex,
    limit: usize,
    time: Duration,
) -> GrepResult {
    let started = Instant::now();
    let mut tree = Tree::new(root);
    let mut result = GrepResult::default();
    for (visited, path) in paths.into_iter().enumerate() {
        if started.elapsed() > time || visited >= MAX_FILES {
            result.truncated = true;
            break;
        }
        let Some(found) = tree.look(&path).filter(|found| found.is_file()) else {
            continue;
        };
        if found.len() > MAX_FILE_BYTES {
            continue;
        }
        let Some(bytes) = read(&root.join(path_of(&path))) else {
            continue;
        };
        if bytes[..bytes.len().min(BINARY_SNIFF)].contains(&0) {
            continue;
        }
        result.files += 1;
        let name = lossy(&path);
        if !find_in(&name, &bytes, pattern, limit, &mut result.matches) {
            result.truncated = true;
            break;
        }
    }
    result
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// Adds the matching lines of one file. `false` once `limit` matches are reached and more exist.
fn find_in(
    path: &str,
    bytes: &[u8],
    pattern: &Regex,
    limit: usize,
    matches: &mut Vec<GrepMatch>,
) -> bool {
    let text = String::from_utf8_lossy(bytes);
    for (index, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let searched = &line[..line.floor_char_boundary(
            line.char_indices()
                .nth(MAX_SEARCHED_CHARS)
                .map_or(line.len(), |(at, _)| at),
        )];
        let found: Vec<_> = pattern
            .find_iter(searched)
            .filter(|found| !found.is_empty())
            .collect();
        if found.is_empty() {
            continue;
        }
        if matches.len() >= limit {
            return false;
        }
        let shown: String = line.chars().take(MAX_GREP_LINE_CHARS).collect();
        let shown_chars = shown.chars().count();
        let ranges = found
            .iter()
            .filter_map(|found| {
                let start = line[..found.start()].chars().count();
                let end = line[..found.end()].chars().count();
                (start < shown_chars).then(|| (offset(start), offset(end.min(shown_chars))))
            })
            .collect();
        matches.push(GrepMatch {
            path: path.to_owned(),
            line: u32::try_from(index + 1).unwrap_or(u32::MAX),
            text: shown,
            ranges,
        });
    }
    true
}

fn offset(chars: usize) -> u32 {
    u32::try_from(chars).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod unit {
    use super::*;

    fn spec(query: &str) -> GrepSpec {
        GrepSpec {
            query: query.into(),
            case_sensitive: false,
            whole_word: false,
            regex: false,
            limit: 100,
        }
    }

    type Found = (u32, String, Vec<(u32, u32)>);

    fn lines(spec: &GrepSpec, text: &str) -> Vec<Found> {
        let pattern = compile(spec).unwrap().unwrap();
        let mut found = Vec::new();
        assert!(find_in("f", text.as_bytes(), &pattern, 100, &mut found));
        found
            .into_iter()
            .map(|m| (m.line, m.text, m.ranges))
            .collect()
    }

    #[test]
    fn text_is_found_ignoring_case_unless_asked() {
        let found = lines(&spec("fn"), "Fn a\nlet x\nfn b fn\n");
        assert_eq!(found[0], (1, "Fn a".into(), vec![(0, 2)]));
        assert_eq!(found[1], (3, "fn b fn".into(), vec![(0, 2), (5, 7)]));
        let sensitive = GrepSpec {
            case_sensitive: true,
            ..spec("fn")
        };
        assert_eq!(lines(&sensitive, "Fn a\nfn b\n").len(), 1);
    }

    #[test]
    fn a_plain_query_is_not_a_pattern() {
        let found = lines(&spec("a.c(1)"), "abc\na.c(1)\n");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, 2);
    }

    #[test]
    fn a_pattern_is_a_pattern_and_a_broken_one_is_explained() {
        let pattern = GrepSpec {
            regex: true,
            ..spec(r"a\dc")
        };
        assert_eq!(lines(&pattern, "a1c\nabc\n").len(), 1);
        let broken = GrepSpec {
            regex: true,
            ..spec("(")
        };
        let error = compile(&broken).unwrap_err().to_string();
        assert!(error.starts_with("This is not a valid pattern"), "{error}");
    }

    #[test]
    fn whole_words_stop_at_word_edges() {
        let word = GrepSpec {
            whole_word: true,
            ..spec("cat")
        };
        let found = lines(&word, "cat\ncatalog\nthe cat.\nbobcat\ncat_x\n");
        assert_eq!(
            found.iter().map(|f| f.0).collect::<Vec<_>>(),
            [1, 3],
            "{found:?}"
        );
        // A symbol has no word edge: it matches where it is.
        let symbol = GrepSpec {
            whole_word: true,
            ..spec("->")
        };
        assert_eq!(lines(&symbol, "a->b\n").len(), 1);
        let edge = GrepSpec {
            whole_word: true,
            ..spec("(cat")
        };
        assert_eq!(lines(&edge, "x(cat\n").len(), 1);
    }

    #[test]
    fn ranges_count_characters_not_bytes() {
        let found = lines(&spec("🦀"), "été 🦀 🦀\n");
        assert_eq!(found[0].2, [(4, 5), (6, 7)]);
    }

    #[test]
    fn long_lines_are_cut_and_matches_past_the_cut_have_no_range() {
        let long = format!("{}needle", "é".repeat(MAX_GREP_LINE_CHARS));
        let found = lines(&spec("needle"), &long);
        assert_eq!(found[0].1.chars().count(), MAX_GREP_LINE_CHARS);
        assert!(found[0].2.is_empty());
        let edge = format!("{}needle", "é".repeat(MAX_GREP_LINE_CHARS - 3));
        let found = lines(&spec("needle"), &edge);
        assert_eq!(
            found[0].2,
            [(MAX_GREP_LINE_CHARS as u32 - 3, MAX_GREP_LINE_CHARS as u32)]
        );
    }

    #[test]
    fn empty_matches_and_empty_queries_find_nothing() {
        let star = GrepSpec {
            regex: true,
            ..spec("x*")
        };
        assert_eq!(lines(&star, "abc\nxx\n"), [(2, "xx".into(), vec![(0, 2)])]);
        assert!(compile(&spec("")).unwrap().is_none());
    }

    #[test]
    fn the_limit_counts_matching_lines_and_tells_about_more() {
        let pattern = compile(&spec("a")).unwrap().unwrap();
        let mut found = Vec::new();
        assert!(find_in("f", b"a\na\n", &pattern, 2, &mut found));
        assert_eq!(found.len(), 2);
        let mut found = Vec::new();
        assert!(!find_in("f", b"a\na\na\n", &pattern, 2, &mut found));
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn a_huge_or_catastrophic_pattern_is_refused_or_harmless() {
        let long = GrepSpec {
            regex: true,
            ..spec(&"a".repeat(MAX_QUERY_CHARS + 1))
        };
        assert!(compile(&long).is_err());
        let big = GrepSpec {
            regex: true,
            ..spec(r"\w{100}{100}{100}")
        };
        assert!(compile(&big).is_err());
        // Nested repetitions that make a backtracking engine hang run in linear time.
        let nasty = GrepSpec {
            regex: true,
            ..spec("(a+)+$")
        };
        let text = format!("{}b\n", "a".repeat(3000));
        let started = Instant::now();
        assert!(lines(&nasty, &text).is_empty());
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}

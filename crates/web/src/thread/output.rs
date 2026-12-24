//! Reads what tools print: numbered lines of a file, matches of a search.

/// Matches marked on one line.
const MARKS: usize = 20;

/// The lines of a file that a tool read, with their numbers. Agents print them as
/// `  12→text` or `12<tab>text`; other text is numbered from `start`.
pub fn numbered(text: &str, start: u32) -> Vec<(u32, String)> {
    let text = text.trim_end_matches('\n');
    if text.is_empty() {
        return Vec::new();
    }
    let own: Option<Vec<(u32, String)>> = text
        .lines()
        .take_while(|line| !line.starts_with("<system-reminder>"))
        .filter(|line| !line.trim().is_empty())
        .map(|line| own_number(line).map(|(number, text)| (number, text.to_owned())))
        .collect();
    match own {
        Some(lines) if !lines.is_empty() => lines,
        _ => (start..).zip(text.lines().map(str::to_owned)).collect(),
    }
}

fn own_number(line: &str) -> Option<(u32, &str)> {
    let line = line.trim_start();
    let end = line.find(|c: char| !c.is_ascii_digit())?;
    let rest = &line[end..];
    let text = rest.strip_prefix('→').or(rest.strip_prefix('\t'))?;
    Some((line[..end].parse().ok()?, text))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub line: Option<u32>,
    pub text: String,
}

/// What a search found in one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// Empty for lines that name no file.
    pub path: String,
    pub hits: Vec<Hit>,
}

/// Matches as `path:12:text`, or one path per line.
pub fn sections(text: &str) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    for line in text
        .lines()
        .filter(|line| !line.trim().is_empty() && *line != "--")
    {
        let (path, hit) = match located(line) {
            Some((path, number, text)) => {
                let hit = Hit {
                    line: Some(number),
                    text: text.to_owned(),
                };
                (path, Some(hit))
            }
            None if is_path(line) => (line.trim(), None),
            None => {
                let hit = Hit {
                    line: None,
                    text: line.to_owned(),
                };
                ("", Some(hit))
            }
        };
        match out.last_mut() {
            Some(last) if last.path == path && hit.is_some() => last.hits.extend(hit),
            _ => out.push(Section {
                path: path.to_owned(),
                hits: hit.into_iter().collect(),
            }),
        }
    }
    out
}

/// `src/a.rs:12:text`, or `src/a.rs-11-text` for a line around a match.
fn located(line: &str) -> Option<(&str, u32, &str)> {
    let split = |mark: char| {
        line.match_indices(mark).find_map(|(at, _)| {
            let (number, text) = line[at + 1..].split_once(mark)?;
            let number: u32 = number.parse().ok()?;
            (is_path(&line[..at])).then_some((&line[..at], number, text))
        })
    };
    split(':').or_else(|| split('-'))
}

fn is_path(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty() && !text.contains(char::is_whitespace) && text.contains(['/', '.'])
}

/// The texts a pattern looks for, when it is simple enough to tell without running it.
pub fn needles(pattern: &str) -> Vec<String> {
    let words = pattern.split('|').map(|word| {
        let word = word.trim_matches(['(', ')', '^', '$']);
        let word = word.strip_prefix("\\b").unwrap_or(word);
        let word = word.strip_suffix("\\b").unwrap_or(word);
        let mut plain = String::new();
        let mut chars = word.chars();
        while let Some(c) = chars.next() {
            match c {
                // `\.` is a point, `\w` is not a letter.
                '\\' => match chars.next() {
                    Some(c) if !c.is_alphanumeric() => plain.push(c),
                    _ => return None,
                },
                '.' | '*' | '+' | '?' | '[' | ']' | '{' | '}' | '(' | ')' | '^' | '$' => {
                    return None;
                }
                c => plain.push(c),
            }
        }
        (!plain.is_empty()).then_some(plain)
    });
    words.collect::<Option<Vec<_>>>().unwrap_or_default()
}

/// The line in pieces, those that match first told apart. Case does not matter.
pub fn marked<'a>(line: &'a str, needles: &[String]) -> Vec<(bool, &'a str)> {
    let mut out = Vec::new();
    let mut rest = line;
    for _ in 0..MARKS {
        let next = needles
            .iter()
            .filter_map(|needle| find(rest, needle))
            .min_by_key(|(start, _)| *start);
        let Some((start, end)) = next else { break };
        if start > 0 {
            out.push((false, &rest[..start]));
        }
        out.push((true, &rest[start..end]));
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        out.push((false, rest));
    }
    out
}

/// Where `needle` is, whatever the case. Letters may take more or fewer bytes in lower case.
pub fn find(text: &str, needle: &str) -> Option<(usize, usize)> {
    let mut lower = needle.chars().flat_map(char::to_lowercase).peekable();
    lower.peek()?;
    text.char_indices().find_map(|(start, _)| {
        let mut wanted = lower.clone();
        for (at, c) in text[start..].char_indices() {
            for c in c.to_lowercase() {
                if wanted.next()? != c {
                    return None;
                }
            }
            if wanted.peek().is_none() {
                return Some((start, start + at + c.len_utf8()));
            }
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_keep_the_numbers_they_came_with() {
        let own = numbered("    9→é\n   10→\n   11\tfn\n\n<system-reminder>\nx", 1);
        assert_eq!(
            own,
            [(9, "é".into()), (10, String::new()), (11, "fn".into())]
        );
        assert_eq!(
            numbered("a\n\nb\n", 5),
            [(5, "a".into()), (6, String::new()), (7, "b".into())]
        );
        // Starts like a number, but is text.
        assert_eq!(numbered("2 pommes", 1), [(1, "2 pommes".into())]);
        assert_eq!(numbered("", 1), []);
        assert_eq!(numbered("99999999999→a", 3), [(3, "99999999999→a".into())]);
    }

    #[test]
    fn matches_are_put_together_by_file() {
        let found =
            sections("src/a.rs:3:let é: u8\nsrc/a.rs-4-}\n--\nsrc/b.rs:1:x\nsrc/a.rs:9:y\n");
        let shape: Vec<(&str, Vec<Option<u32>>)> = found
            .iter()
            .map(|section| {
                let lines = section.hits.iter().map(|hit| hit.line).collect();
                (section.path.as_str(), lines)
            })
            .collect();
        assert_eq!(
            shape,
            [
                ("src/a.rs", vec![Some(3), Some(4)]),
                ("src/b.rs", vec![Some(1)]),
                ("src/a.rs", vec![Some(9)]),
            ]
        );
        assert_eq!(found[0].hits[0].text, "let é: u8");

        let files = sections("a.rs\nsrc/b.rs\n");
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|file| file.hits.is_empty()));

        let other = sections("No files found\n12:text");
        assert_eq!((other.len(), other[0].path.as_str()), (1, ""));
        assert_eq!(other[0].hits.len(), 2);
        assert_eq!(sections("\n \n"), []);
    }

    #[test]
    fn simple_patterns_can_be_marked() {
        assert_eq!(needles("fn main"), ["fn main"]);
        assert_eq!(needles("a|é"), ["a", "é"]);
        assert_eq!(needles(r"\bnew\(\b"), ["new("]);
        assert_eq!(needles(r"(TODO|FIXME)"), ["TODO", "FIXME"]);
        for pattern in ["", "a.*b", r"\w", "a|", "[a]", r"a\"] {
            assert!(needles(pattern).is_empty(), "{pattern}");
        }
    }

    #[test]
    fn marks_ignore_case_and_stop_somewhere() {
        let e = ["é".to_owned()];
        assert_eq!(marked("aÉb", &e), [(false, "a"), (true, "É"), (false, "b")]);
        assert_eq!(marked("", &e), []);
        assert_eq!(marked("abc", &[]), [(false, "abc")]);
        let two = ["b".to_owned(), "ab".to_owned()];
        assert_eq!(marked("cab", &two), [(false, "c"), (true, "ab")]);
        let many = marked(&"é".repeat(30), &e).len();
        assert_eq!(many, MARKS + 1);
        // One letter becomes two in lower case.
        assert_eq!(find("İx", "x"), Some((2, 3)));
        assert_eq!(find("a", ""), None);
        assert_eq!(find("ab", "abc"), None);
    }
}

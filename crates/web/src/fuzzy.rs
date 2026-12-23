//! Fuzzy matching for the palette, pickers and filters.

/// How well a text answers a query, and which of its characters matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Higher is better. Only comparable between matches of the same query.
    pub score: i32,
    /// Indices of the matching `char`s, ascending, without duplicates.
    pub chars: Vec<usize>,
}

const SUBSTRING: i32 = 100;
const WORD_START: i32 = 20;
const TEXT_START: i32 = 20;
const ADJACENT: i32 = 6;

/// Every whitespace-separated word of `query` must be found in `text`, as a
/// substring or failing that as a subsequence. Case is ignored. An empty query
/// matches everything with a score of 0.
pub fn find(query: &str, text: &str) -> Option<Match> {
    let text: Vec<char> = text.chars().collect();
    let mut total = Match {
        score: 0,
        chars: Vec::new(),
    };
    for word in query.split_whitespace() {
        let word: Vec<char> = word.chars().collect();
        let found = substring(&word, &text).or_else(|| subsequence(&word, &text))?;
        total.score += found.score;
        total.chars.extend(found.chars);
    }
    if !total.chars.is_empty() {
        // Among equal matches, the shorter text is the closer one.
        total.score -= i32::try_from(text.len() / 8).unwrap_or(i32::MAX / 2);
    }
    total.chars.sort_unstable();
    total.chars.dedup();
    Some(total)
}

/// Keeps the items matching `query`, best first. Equal scores keep their order.
pub fn rank<T>(
    query: &str,
    items: impl IntoIterator<Item = T>,
    text: impl Fn(&T) -> String,
) -> Vec<(T, Match)> {
    let mut found: Vec<(T, Match)> = items
        .into_iter()
        .filter_map(|item| {
            let found = find(query, &text(&item))?;
            Some((item, found))
        })
        .collect();
    found.sort_by_key(|(_, found)| std::cmp::Reverse(found.score));
    found
}

fn same(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn starts_word(text: &[char], at: usize) -> bool {
    at == 0
        || !text[at - 1].is_alphanumeric()
        || (text[at].is_uppercase() && text[at - 1].is_lowercase())
}

fn bonus(text: &[char], at: usize) -> i32 {
    let word = if starts_word(text, at) { WORD_START } else { 0 };
    word + if at == 0 { TEXT_START } else { 0 }
}

fn substring(word: &[char], text: &[char]) -> Option<Match> {
    if word.len() > text.len() {
        return None;
    }
    (0..=text.len() - word.len())
        .filter(|&at| word.iter().zip(&text[at..]).all(|(a, b)| same(*a, *b)))
        // The first of the best positions, hence the reversed index.
        .max_by_key(|&at| (bonus(text, at), std::cmp::Reverse(at)))
        .map(|at| Match {
            score: SUBSTRING + bonus(text, at),
            chars: (at..at + word.len()).collect(),
        })
}

fn subsequence(word: &[char], text: &[char]) -> Option<Match> {
    let mut chars: Vec<usize> = Vec::with_capacity(word.len());
    let mut score = 0;
    let mut from = 0;
    for (done, wanted) in word.iter().enumerate() {
        let candidates = || (from..text.len()).filter(|&at| same(text[at], *wanted));
        let first = candidates().next()?;
        let adjacent = chars.last().is_some_and(|last| last + 1 == first);
        // Prefer a word start, unless jumping there would lose the rest of the word.
        let at = if adjacent || starts_word(text, first) {
            first
        } else {
            candidates()
                .find(|&at| {
                    starts_word(text, at) && is_subsequence(&word[done + 1..], &text[at + 1..])
                })
                .unwrap_or(first)
        };
        score += bonus(text, at) / 2 + if adjacent { ADJACENT } else { 0 };
        chars.push(at);
        from = at + 1;
    }
    Some(Match { score, chars })
}

fn is_subsequence(word: &[char], text: &[char]) -> bool {
    let mut rest = text.iter();
    word.iter()
        .all(|wanted| rest.any(|found| same(*wanted, *found)))
}

/// Splits `text` into runs, marked or not, to highlight the matched characters.
pub fn runs(text: &str, chars: &[usize]) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for (index, c) in text.chars().enumerate() {
        let hit = chars.binary_search(&index).is_ok();
        match out.last_mut() {
            Some((run, marked)) if *marked == hit => run.push(c),
            _ => out.push((c.to_string(), hit)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(query: &str, items: &[&str]) -> Vec<String> {
        rank(query, items.iter().map(|s| (*s).to_owned()), String::clone)
            .into_iter()
            .map(|(item, _)| item)
            .collect()
    }

    #[test]
    fn empty_queries_match_everything() {
        assert_eq!(find("", "abc").unwrap().score, 0);
        assert_eq!(find("  ", "").unwrap().chars, Vec::<usize>::new());
        assert_eq!(order("", &["b", "a"]), ["b", "a"]);
    }

    #[test]
    fn missing_characters_do_not_match() {
        assert_eq!(find("abc", "ab"), None);
        assert_eq!(find("a", ""), None);
        assert_eq!(find("ba", "ab"), None);
        assert_eq!(find("fix zebra", "fix login"), None);
    }

    #[test]
    fn substrings_beat_scattered_letters_and_word_starts_beat_middles() {
        assert_eq!(
            order("log", &["lazy old goose", "catalog", "fix login"]),
            ["fix login", "catalog", "lazy old goose"]
        );
        assert_eq!(find("log", "catalog login").unwrap().chars, [8, 9, 10]);
    }

    #[test]
    fn initials_match_word_starts() {
        assert_eq!(find("nt", "any New Thread").unwrap().chars, [4, 8]);
        assert_eq!(find("ntd", "New Thread").unwrap().chars, [0, 4, 9]);
        // The word start must leave room for the rest of the query.
        assert_eq!(find("aab", "xaab a").unwrap().chars, [1, 2, 3]);
        assert_eq!(find("ac", "xabc a").unwrap().chars, [1, 3]);
    }

    #[test]
    fn words_match_in_any_order_without_duplicate_indices() {
        let found = find("login fix", "fix login").unwrap();
        assert_eq!(found.chars, [0, 1, 2, 4, 5, 6, 7, 8]);
        assert_eq!(find("fix fi", "fix").unwrap().chars, [0, 1, 2]);
    }

    #[test]
    fn indices_count_characters_not_bytes() {
        let found = find("ÉTÉ", "l'été 🦀 été").unwrap();
        assert_eq!(found.chars, [2, 3, 4]);
        assert_eq!(
            runs("l'été 🦀", &found.chars),
            [
                ("l'".to_owned(), false),
                ("été".to_owned(), true),
                (" 🦀".to_owned(), false)
            ]
        );
        assert!(runs("", &[0]).is_empty());
    }
}

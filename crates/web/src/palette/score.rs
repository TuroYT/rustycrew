//! How well a name answers what was typed in the palette.
//!
//! Every word must be found, at the start of a word of the name if possible. Words in quotes
//! must be there as they are. Slips are forgiven only when nothing else is found.

use rustycrew_proto::Millis;

const WHOLE_NAME: f32 = 1.5;
const WHOLE_WORD: f32 = 1.0;
/// Typed as one word, written as several: `newthread`.
const JOINED: f32 = 0.6;
const TYPO: f32 = 0.45;
const MIDDLE: f32 = 0.3;
/// Words that describe an entry count less than its name.
const KEYWORD: f32 = 0.6;
/// From here on, an entry is what the user meant.
pub const STRONG: f32 = 0.5;
/// Letters from which the middle of a word is worth a look.
const LEAST_MIDDLE: usize = 4;
const LEAST_TYPO: usize = 3;
/// Up to here, a slip can only be two letters in the wrong order.
const SHORT: usize = 4;

/// One letter without its case and accent, so that positions stay those of the text.
fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    let c = match (lower.next(), lower.next()) {
        (Some(one), None) => one,
        _ => c,
    };
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ð' | 'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì'..='ï' | 'ī' | 'ı' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'ş' | 'š' | 'ș' => 's',
        'ť' | 'ț' => 't',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        '’' | '‘' => '\'',
        c => c,
    }
}

/// What was typed, ready to be compared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    words: Vec<Vec<char>>,
    /// Quoted: the words follow each other as they are.
    exact: bool,
}

impl Query {
    pub fn new(text: &str) -> Self {
        let text = text.trim();
        let is_quote = |c: char| matches!(c, '"' | '“' | '”');
        let quoted = text
            .strip_prefix(is_quote)
            .and_then(|rest| rest.strip_suffix(is_quote))
            .filter(|inside| !inside.trim().is_empty());
        let words = quoted
            .unwrap_or(text)
            .split(|c: char| c.is_whitespace() || is_quote(c));
        Self {
            words: words
                .filter(|word| !word.is_empty())
                .map(|word| word.chars().map(fold).collect())
                .collect(),
            exact: quoted.is_some(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    fn joined(&self) -> Vec<char> {
        self.words.join(&' ')
    }
}

/// A text cut into words.
struct Field {
    letters: Vec<char>,
    starts: Vec<bool>,
}

impl Field {
    fn new(text: &str) -> Self {
        let written: Vec<char> = text.chars().collect();
        let starts = (0..written.len())
            .map(|at| starts_word(&written, at))
            .collect();
        Self {
            letters: written.into_iter().map(fold).collect(),
            starts,
        }
    }

    /// Where the word that goes on at `at` stops.
    fn word_end(&self, at: usize) -> usize {
        let goes_on = |at: &usize| !self.starts[*at] && self.letters[*at].is_alphanumeric();
        let rest = at + 1..self.letters.len();
        at + 1 + rest.take_while(goes_on).count()
    }

    fn has(&self, word: &[char], at: usize) -> bool {
        self.letters[at..].starts_with(word)
    }
}

/// `fix`, `Login`, `2` in `fixLogin2`.
fn starts_word(text: &[char], at: usize) -> bool {
    let c = text[at];
    if !c.is_alphanumeric() {
        return false;
    }
    let Some(before) = at.checked_sub(1).map(|at| text[at]) else {
        return true;
    };
    !before.is_alphanumeric()
        || before.is_lowercase() && c.is_uppercase()
        || before.is_numeric() != c.is_numeric()
}

/// A word of the query found in a text: how well, and where.
type Hit = (f32, std::ops::Range<usize>);

fn better(best: Option<Hit>, other: Hit) -> Option<Hit> {
    match best {
        Some(best) if best.0 >= other.0 => Some(best),
        _ => Some(other),
    }
}

fn as_written(word: &[char], field: &Field) -> Option<Hit> {
    // `#42` and `--force` start where they are.
    let own_start = !word[0].is_alphanumeric();
    let mut best = None;
    for at in 0..field.letters.len() {
        if !field.has(word, at) {
            continue;
        }
        let end = at + word.len();
        if field.starts[at] || own_start {
            let last = field.word_end(end - 1);
            let quality = if last == end {
                WHOLE_WORD
            } else {
                0.7 + 0.2 * word.len() as f32 / (last - at) as f32
            };
            best = better(best, (quality, at..end));
        } else if word.len() >= LEAST_MIDDLE {
            best = better(best, (MIDDLE, at..end));
        }
    }
    best
}

/// `newthread` for `New thread`: whole words, the last one maybe not finished.
fn joined(word: &[char], field: &Field) -> Option<Hit> {
    let starts = (0..field.letters.len()).filter(|&at| field.starts[at]);
    for start in starts {
        let (mut at, mut rest) = (start, word);
        loop {
            let end = field.word_end(at);
            let part = &field.letters[at..end];
            if part.starts_with(rest) {
                if at == start {
                    break;
                }
                return Some((JOINED, start..at + rest.len()));
            }
            let Some(left) = rest.strip_prefix(part) else {
                break;
            };
            rest = left;
            let Some(next) = (end..field.letters.len()).find(|&at| field.starts[at]) else {
                break;
            };
            at = next;
        }
    }
    None
}

/// Whether one letter was added, forgotten, replaced, or swapped with the next.
fn one_slip(typed: &[char], meant: &[char]) -> bool {
    let same = typed.iter().zip(meant).take_while(|(a, b)| a == b).count();
    let (a, b) = (&typed[same..], &meant[same..]);
    let swapped =
        matches!((a, b), ([a1, a2, a @ ..], [b1, b2, b @ ..]) if a1 == b2 && a2 == b1 && a == b);
    if swapped || typed.len() <= SHORT {
        return swapped;
    }
    match (a, b) {
        ([], []) => false,
        ([_, a @ ..], [_, b2 @ ..]) if typed.len() == meant.len() => a == b2,
        ([_, a @ ..], b) if typed.len() == meant.len() + 1 => a == b,
        (a, [_, b @ ..]) if typed.len() + 1 == meant.len() => a == b,
        _ => false,
    }
}

fn with_a_slip(word: &[char], field: &Field) -> Option<Hit> {
    if word.len() < LEAST_TYPO || !word.iter().any(|c| c.is_alphabetic()) {
        return None;
    }
    let starts = (0..field.letters.len()).filter(|&at| field.starts[at]);
    for at in starts {
        let whole = &field.letters[at..field.word_end(at)];
        // The first letter is right, or comes second.
        if whole[0] != word[0] && whole.get(1) != Some(&word[0]) {
            continue;
        }
        let lengths = [word.len(), word.len() - 1, word.len() + 1];
        let found = lengths.into_iter().find(|&length| {
            whole
                .get(..length)
                .is_some_and(|meant| one_slip(word, meant))
        });
        if let Some(length) = found {
            return Some((TYPO, at..at + length));
        }
    }
    None
}

fn word_in(word: &[char], field: &Field, typos: bool) -> Option<Hit> {
    let found = as_written(word, field);
    if found.as_ref().is_some_and(|(quality, _)| *quality > MIDDLE) {
        return found;
    }
    joined(word, field)
        .or_else(|| with_a_slip(word, field).filter(|_| typos))
        .or(found)
}

/// An entry that answers a query.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    /// Up to 1.5, for the whole name.
    pub quality: f32,
    /// Characters of the name that matched, in order.
    pub chars: Vec<usize>,
}

/// Compares a query with a name, and with other words about it.
pub fn find(query: &Query, name: &str, keywords: &[String], typos: bool) -> Option<Match> {
    let name = Field::new(name);
    let whole = query.joined();
    if name.letters == whole {
        return Some(Match {
            quality: WHOLE_NAME,
            chars: (0..whole.len()).collect(),
        });
    }
    let phrase = [whole];
    let words: &[Vec<char>] = if query.exact { &phrase } else { &query.words };
    if words.iter().any(Vec::is_empty) {
        return None;
    }
    let others: Vec<Field> = keywords.iter().map(|text| Field::new(text)).collect();
    let mut total = 0.0;
    let mut chars = Vec::new();
    for word in words {
        let look = |field: &Field| {
            if query.exact {
                as_written(word, field)
            } else {
                word_in(word, field, typos)
            }
        };
        let in_name = look(&name);
        let elsewhere = others
            .iter()
            .filter_map(look)
            .map(|(quality, _)| quality * KEYWORD);
        let elsewhere = elsewhere.max_by(f32::total_cmp);
        match (in_name, elsewhere) {
            (Some((quality, _)), Some(other)) if other > quality => total += other,
            (Some((quality, place)), _) => {
                total += quality;
                chars.extend(place);
            }
            (None, Some(other)) => total += other,
            (None, None) => return None,
        }
    }
    chars.sort_unstable();
    chars.dedup();
    Some(Match {
        quality: total / words.len().max(1) as f32,
        chars,
    })
}

const FORTNIGHT: f32 = 14.0 * 86_400_000.0;
const MOST: f32 = 2.5;

/// What the use of a thread adds to its quality, as a factor from 0.85 to 2.5.
pub fn use_factor(age: Millis, opens: u32, pinned: bool, settled: bool) -> f32 {
    let recent = (-(age.max(0) as f32) / FORTNIGHT).exp2();
    let often = 0.5 * (1.0 + opens as f32).log2();
    let pinned = if pinned { 0.15 } else { 0.0 };
    let settled = if settled { 0.15 } else { 0.0 };
    (1.0 + recent + often + pinned - settled).min(MOST)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quality(query: &str, name: &str) -> Option<f32> {
        find(&Query::new(query), name, &[], false).map(|found| found.quality)
    }

    fn slip(query: &str, name: &str) -> Option<f32> {
        find(&Query::new(query), name, &[], true).map(|found| found.quality)
    }

    #[test]
    fn the_closer_the_name_the_higher_the_quality() {
        assert_eq!(quality("new thread", "New Thread"), Some(WHOLE_NAME));
        assert_eq!(quality("thread", "New thread"), Some(WHOLE_WORD));
        assert_eq!(quality("newthread", "New thread in Shop"), Some(JOINED));
        assert_eq!(quality("hread", "New thread"), Some(MIDDLE));
        assert_eq!(quality("rea", "New thread"), None, "too short for a middle");
        let start = quality("thr", "New thread").unwrap();
        assert!(MIDDLE < start && start < WHOLE_WORD);
        assert!(start < quality("threa", "New thread").unwrap());
    }

    #[test]
    fn every_word_must_match_in_any_order() {
        assert_eq!(quality("login fix", "Fix the login"), Some(WHOLE_WORD));
        assert_eq!(quality("login zebra", "Fix the login"), None);
        assert_eq!(quality("x", ""), None);
        assert!(Query::new("  ").is_empty());
        assert!(Query::new("\"\"").is_empty());
    }

    #[test]
    fn quoted_words_are_taken_as_they_are() {
        assert_eq!(quality("\"the login\"", "Fix the login"), Some(WHOLE_WORD));
        assert_eq!(quality("\"login the\"", "Fix the login"), None);
        assert_eq!(slip("\"lgoin\"", "Fix the login"), None);
        assert_eq!(quality("“the login”", "Fix the login"), Some(WHOLE_WORD));
        // A quote being typed is not one yet.
        assert_eq!(quality("\"login", "Fix the login"), Some(WHOLE_WORD));
    }

    #[test]
    fn slips_are_forgiven_only_when_asked() {
        for typed in ["lgoin", "logn", "loginn", "lagin"] {
            assert_eq!(quality(typed, "Fix the login"), None, "{typed}");
        }
        assert_eq!(slip("lgoin", "Fix the login"), Some(TYPO));
        assert_eq!(slip("settigns", "Open settings"), Some(TYPO));
        assert_eq!(slip("setings", "Open settings"), Some(TYPO));
        assert_eq!(slip("settxngs", "Open settings"), Some(TYPO));
        // In a short word, only two letters swapped.
        assert_eq!(slip("fxi", "Fix the login"), Some(TYPO));
        assert_eq!(slip("fax", "Fix the login"), None);
        assert_eq!(slip("fx", "Fix the login"), None);
        assert_eq!(slip("123", "132"), None, "numbers are never close");
    }

    #[test]
    fn case_and_accents_do_not_matter_and_positions_count_characters() {
        let found = find(&Query::new("ete"), "🦀 l'Été", &[], false).unwrap();
        assert_eq!(found.chars, [4, 5, 6]);
        assert_eq!(quality("straße", "Straße"), Some(WHOLE_NAME));
        let found = find(&Query::new("thread new"), "New Thread", &[], false).unwrap();
        assert_eq!(found.chars, [0, 1, 2, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn words_split_at_capitals_and_numbers() {
        assert_eq!(quality("login", "fixLogin2"), Some(WHOLE_WORD));
        assert_eq!(quality("2", "fixLogin2"), Some(WHOLE_WORD));
        assert_eq!(quality("#42", "Pull request #42"), Some(WHOLE_WORD));
    }

    #[test]
    fn keywords_count_less_than_the_name() {
        let shop = ["shop".to_owned()];
        let found = find(&Query::new("shop"), "Invoices", &shop, false).unwrap();
        assert!((found.quality - KEYWORD).abs() < 1e-6);
        assert!(found.chars.is_empty());
        let both = find(&Query::new("shop"), "Shop window", &shop, false).unwrap();
        assert_eq!((both.quality, both.chars.len()), (WHOLE_WORD, 4));
    }

    #[test]
    fn use_counts_within_limits() {
        let day = 86_400_000;
        assert!((use_factor(0, 0, false, false) - 2.0).abs() < 1e-6);
        assert!((use_factor(14 * day, 0, false, false) - 1.5).abs() < 1e-6);
        assert!(
            use_factor(-day, 0, false, false) <= 2.0,
            "a clock that is ahead"
        );
        assert!(use_factor(Millis::MAX, 0, false, true) >= 0.84);
        assert!((use_factor(0, u32::MAX, true, false) - MOST).abs() < 1e-6);
    }
}

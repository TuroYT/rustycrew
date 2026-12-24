//! Keys that keep the order a user gave to rows, one write per move.
//!
//! A key is a string of digits `a` to `z`, read as a fraction between 0 and 1 and compared
//! as plain text: a smaller key sorts higher. Between two keys there is always room for
//! another one. Keys starting with [`LEADING_TIER`] sort before every plain key.

use crate::Millis;

/// Prefix of the keys [`implied_key`] gives to threads nobody arranged.
const LEADING_TIER: &str = "0";
const BASE: u64 = 26;
/// Digits of an implied key: enough for every date until the year 6400.
const IMPLIED_WIDTH: usize = 10;
const IMPLIED_MAX: i64 = BASE.pow(IMPLIED_WIDTH as u32) as i64 - 1;

/// A key that sorts strictly between two neighbours. `None` stands for the top or the end
/// of the list. Returns `None` when a key is damaged or the two are out of order: the
/// caller then writes the whole list again with [`spread_keys`].
pub fn key_between(above: Option<&str>, below: Option<&str>) -> Option<String> {
    if [above, below]
        .into_iter()
        .flatten()
        .any(|key| !is_valid(key))
    {
        return None;
    }
    if let (Some(above), Some(below)) = (above, below)
        && above >= below
    {
        return None;
    }
    let above = above.unwrap_or_default();
    let below = below.unwrap_or_default();
    if let Some(below) = below.strip_prefix(LEADING_TIER) {
        let above = above.strip_prefix(LEADING_TIER).unwrap_or_default();
        return Some(format!("{LEADING_TIER}{}", midpoint(above, below)));
    }
    if let Some(above) = above.strip_prefix(LEADING_TIER) {
        return Some(format!("{LEADING_TIER}{}", midpoint(above, "")));
    }
    Some(midpoint(above, below))
}

/// `count` keys in order, spread evenly so that later moves stay short.
pub fn spread_keys(count: usize) -> Vec<String> {
    let slots = count as u64 + 1;
    let mut width = 2;
    while BASE.pow(width) <= slots * 2 {
        width += 1;
    }
    let space = BASE.pow(width);
    (1..slots)
        .map(|slot| {
            let value = (space as u128 * slot as u128 / slots as u128) as u64;
            // A key ending in `a` leaves no room right above it.
            digits(
                if value.is_multiple_of(BASE) {
                    value + 1
                } else {
                    value
                },
                width as usize,
            )
        })
        .collect()
}

/// The key of a row placed only by date, newest first, ahead of every plain key.
pub fn implied_key(at: Millis) -> String {
    let rest = IMPLIED_MAX - at.clamp(0, IMPLIED_MAX);
    // The final digit leaves room on both sides for a row dropped next to this one.
    format!(
        "{LEADING_TIER}{}n",
        digits(rest.unsigned_abs(), IMPLIED_WIDTH)
    )
}

fn is_valid(key: &str) -> bool {
    let key = key.strip_prefix(LEADING_TIER).unwrap_or(key);
    !key.is_empty() && key.bytes().all(|c| c.is_ascii_lowercase()) && !key.ends_with('a')
}

fn digits(mut value: u64, width: usize) -> String {
    let mut out = vec!['a'; width];
    for digit in out.iter_mut().rev() {
        *digit = letter(value % BASE);
        value /= BASE;
    }
    out.into_iter().collect()
}

fn letter(digit: u64) -> char {
    char::from(b'a' + (digit % BASE) as u8)
}

/// The middle of two fractions. An empty string is the open bound on its side, and `a < b`.
fn midpoint(a: &str, b: &str) -> String {
    let mut out = String::new();
    let mut a = a.bytes().map(|c| u64::from(c - b'a'));
    let mut b = (!b.is_empty()).then(|| b.bytes().map(|c| u64::from(c - b'a')).peekable());
    loop {
        let low = a.next().unwrap_or(0);
        let Some(upper) = b.as_mut() else {
            if BASE - low > 1 {
                out.push(letter((low + BASE).div_ceil(2)));
                return out;
            }
            out.push(letter(low));
            continue;
        };
        // Valid bounds differ before `b` ends, so the default only guards the loop.
        let high = upper.next().unwrap_or(BASE);
        if low == high {
            out.push(letter(low));
        } else if high - low > 1 {
            out.push(letter((low + high).div_ceil(2)));
            return out;
        } else if upper.peek().is_some() {
            out.push(letter(high));
            return out;
        } else {
            out.push(letter(low));
            b = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn between(above: Option<&str>, below: Option<&str>) -> String {
        let key = key_between(above, below).unwrap();
        assert!(is_valid(&key), "{key}");
        assert!(above.is_none_or(|above| above < key.as_str()), "{key}");
        assert!(below.is_none_or(|below| key.as_str() < below), "{key}");
        key
    }

    #[test]
    fn a_key_fits_between_any_two_neighbours() {
        assert_eq!(between(None, None), "n");
        between(None, Some("b"));
        between(None, Some("ab"));
        between(None, Some("aab"));
        between(Some("z"), None);
        between(Some("zzz"), None);
        between(Some("b"), Some("c"));
        between(Some("b"), Some("bb"));
        between(Some("bz"), Some("c"));
        between(Some("azz"), Some("b"));
        between(Some("bc"), Some("bcab"));
    }

    #[test]
    fn a_hundred_drops_at_the_same_place_still_sort() {
        let (top, end) = ("b".to_owned(), "c".to_owned());
        let mut below = end.clone();
        for _ in 0..100 {
            below = between(Some(&top), Some(&below));
        }
        let mut above = top;
        for _ in 0..100 {
            above = between(Some(&above), Some(&end));
        }
    }

    #[test]
    fn damaged_or_crossed_keys_are_refused() {
        for (above, below) in [
            (Some("c"), Some("b")),
            (Some("b"), Some("b")),
            (Some(""), None),
            (Some("ba"), None),
            (Some("B"), None),
            (None, Some("é")),
            (None, Some("0")),
        ] {
            assert_eq!(key_between(above, below), None, "{above:?} {below:?}");
        }
    }

    #[test]
    fn spread_keys_are_valid_and_in_order() {
        assert!(spread_keys(0).is_empty());
        // 336 is the last count that fits two digits.
        for count in [1, 2, 25, 336, 337, 338, 2_000] {
            let keys = spread_keys(count);
            assert_eq!(keys.len(), count);
            assert!(keys.iter().all(|key| is_valid(key)), "{count}");
            assert!(keys.is_sorted_by(|a, b| a < b), "{count}");
            between(None, keys.first().map(String::as_str));
            between(keys.last().map(String::as_str), None);
        }
    }

    #[test]
    fn dates_sort_newest_first_and_ahead_of_plain_keys() {
        let old = implied_key(1_000);
        let new = implied_key(1_001);
        assert!(new < old && old < spread_keys(500)[0]);
        between(Some(&new), Some(&old));
        between(None, Some(&new));
        between(Some(&old), None);
        // Between the two tiers the new key stays in the first one.
        assert!(between(Some(&old), Some("b")).starts_with(LEADING_TIER));
        assert!(implied_key(i64::MAX) <= implied_key(0) && is_valid(&implied_key(-5)));
    }
}

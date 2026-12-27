//! Where dictated words go in what is already written.

/// Signs that stick to the word before them, also when a model gives them alone.
const CLOSING: [char; 9] = ['.', ',', ';', ':', '!', '?', ')', ']', '…'];

/// What to insert so that `words` do not run into the text around them. Empty when there is
/// nothing to say.
pub fn spaced(before: &str, words: &str, after: &str) -> String {
    let words = words.trim();
    let Some(first) = words.chars().next() else {
        return String::new();
    };
    let left = before.chars().next_back();
    let glued = left.is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '['));
    let lead = if glued || CLOSING.contains(&first) {
        ""
    } else {
        " "
    };
    let right = after.chars().next();
    let tail = match right {
        Some(c) if !c.is_whitespace() && !CLOSING.contains(&c) => " ",
        _ => "",
    };
    format!("{lead}{words}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_set_apart_from_the_text_around_them() {
        for (before, words, after, expected) in [
            ("", "Hello.", "", "Hello."),
            ("", "  Hello. ", "", "Hello."),
            ("Fix", "the bug", "", " the bug"),
            ("Fix ", "the bug", "", "the bug"),
            ("Fix\n", "the bug", "", "the bug"),
            ("see (", "this", ")", "this"),
            ("a", "b", "c", " b "),
            ("a", "b", " c", " b"),
            ("Well", ", then", "", ", then"),
            ("Où est-il", "?", "", "?"),
            ("é", "à côté", "ü", " à côté "),
            ("x", "", "y", ""),
            ("x", "   \n ", "y", ""),
        ] {
            assert_eq!(
                spaced(before, words, after),
                expected,
                "{before:?} {words:?} {after:?}"
            );
        }
    }
}

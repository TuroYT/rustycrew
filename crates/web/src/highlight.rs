//! Syntax highlighting, shared by code blocks, diffs and files.

/// What a run of code is. The class of each kind is `syntax-` followed by its name in
/// lowercase, defined in `styles/tokens.css`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Plain,
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Type,
}

/// Splits one line into runs. `language` is a file extension or the name after a code
/// fence; unknown ones give one plain run.
pub fn line(_language: &str, text: &str) -> Vec<(Token, String)> {
    if text.is_empty() {
        return Vec::new();
    }
    vec![(Token::Plain, text.to_owned())]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_add_up_to_the_line() {
        for text in ["", "let é = 1;"] {
            let joined: String = line("rs", text).into_iter().map(|(_, run)| run).collect();
            assert_eq!(joined, text);
        }
    }
}

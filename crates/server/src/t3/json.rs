//! JSON as T3 Code reads it: with comments and commas before a closing bracket.

use serde_json::Value;

pub fn parse(text: &str) -> Result<Value, serde_json::Error> {
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).or_else(|_| serde_json::from_str(&plain(&without_comments(text))))
}

/// Puts a space where a comment was, so that nothing around it is joined.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        if first == '"' {
            let (string, after) = rest.split_at(string_end(rest));
            out.push_str(string);
            rest = after;
        } else if rest.starts_with("//") {
            rest = rest.find('\n').map_or("", |end| &rest[end..]);
        } else if let Some(comment) = rest.strip_prefix("/*") {
            rest = comment.split_once("*/").map_or("", |(_, after)| after);
            out.push(' ');
        } else {
            out.push(first);
            rest = &rest[first.len_utf8()..];
        }
    }
    out
}

/// Drops the last comma of a list or an object.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        if first == '"' {
            let (string, after) = rest.split_at(string_end(rest));
            out.push_str(string);
            rest = after;
            continue;
        }
        rest = &rest[first.len_utf8()..];
        let closes = rest.trim_start().starts_with(['}', ']']);
        let after_value = !out.trim_end().ends_with(['[', '{', ',', ':']);
        if !(first == ',' && closes && after_value) {
            out.push(first);
        }
    }
    out
}

/// Where the string that `text` starts with ends, its quotes included.
fn string_end(text: &str) -> usize {
    let mut escaped = false;
    for (at, byte) in text.bytes().enumerate().skip(1) {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return at + 1,
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn comments_and_last_commas_are_ignored() {
        for (text, value) in [
            ("{}", json!({})),
            ("\u{feff}{\"a\": 1}", json!({"a": 1})),
            (
                "{ // été\r\n \"a\": [1, 2,], /* } */ }",
                json!({"a": [1, 2]}),
            ),
            (
                r#"{"url": "http://x/*y*/", "b": "\",}//",}"#,
                json!({"url": "http://x/*y*/", "b": "\",}//"}),
            ),
            ("[1/**/,/**/]", json!([1])),
            ("1 // end", json!(1)),
        ] {
            assert_eq!(parse(text).unwrap(), value, "{text}");
        }
    }

    #[test]
    fn what_is_broken_stays_broken() {
        for text in [
            "",
            "{",
            "[,]",
            "{,}",
            "[1,,]",
            "{\"a\":,}",
            "\"open",
            "/* open",
            "\"\\",
            "[1 2]",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }
}

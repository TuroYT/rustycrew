//! Full-text search over thread titles, branches and message text.

use crate::Result;
use rusqlite::{Connection, params};
use rustycrew_proto::rpc::{MessageHit, MessageRole, SearchHit};
use rustycrew_proto::{ItemId, ProjectId, ThreadId};

/// Words or phrases kept from a query. More add cost and no precision.
const MAX_TERMS: usize = 32;
/// Words around a match shown in a snippet.
const SNIPPET_WORDS: u32 = 16;

pub(crate) const TITLE_HITS: &str = "\
    SELECT t.id, t.title, t.project_id FROM threads_fts f JOIN threads t ON t.seq = f.rowid \
    WHERE threads_fts MATCH ?1 AND t.archived = 0 \
    AND json_extract(t.data, '$.origin.kind') IS NOT 'side' \
    ORDER BY f.rank, t.last_activity_at DESC, t.id LIMIT ?2";

/// The best message of each thread. `rank` is only available on the FTS row, so the
/// snippet is computed afterwards for the few rows that are kept.
pub(crate) const MESSAGE_HITS: &str = "\
    SELECT t.id, t.title, t.project_id, i.seq, i.id, i.ordinal, i.kind = 'user', i.created_at, \
           MIN(f.rank) \
    FROM items_fts f JOIN items i ON i.seq = f.rowid JOIN threads t ON t.id = i.thread_id \
    WHERE items_fts MATCH ?1 AND t.archived = 0 \
    AND json_extract(t.data, '$.origin.kind') IS NOT 'side' \
    GROUP BY t.id ORDER BY MIN(f.rank), t.last_activity_at DESC, t.id LIMIT ?2";

const SNIPPET: &str = "\
    SELECT snippet(items_fts, 0, '', '', '…', ?3) FROM items_fts \
    WHERE items_fts MATCH ?1 AND rowid = ?2";

/// Turns what a user typed into an FTS5 query where every word must match and
/// `"quoted words"` are a phrase. Every term is quoted, so FTS5 syntax (`AND`, `NEAR`,
/// `col:`, `*`, `^`, parentheses) in the input is plain text. `None` when nothing
/// searchable is left.
pub(crate) fn match_expression(input: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut flush = |current: &mut String| {
        // A term without a letter or digit has no token and would match nothing.
        if current.chars().any(char::is_alphanumeric) {
            terms.push(format!("\"{}\"", current.trim()));
        }
        current.clear();
    };
    for c in input.chars() {
        // A NUL ends the string for FTS5, leaving a quote open. Other control
        // characters separate words like a space does.
        let c = if c.is_control() { ' ' } else { c };
        match c {
            '"' => {
                flush(&mut current);
                quoted = !quoted;
            }
            c if c.is_whitespace() && !quoted => flush(&mut current),
            c => current.push(c),
        }
    }
    flush(&mut current);
    terms.truncate(MAX_TERMS);
    (!terms.is_empty()).then(|| terms.join(" "))
}

/// One hit per thread, titles first, then messages, best first. Side conversations are not
/// found: they open from their thread. Archived threads are left out at query time, so unarchiving brings them back without re-indexing.
pub(crate) fn run(conn: &Connection, expression: &str, limit: u32) -> Result<Vec<SearchHit>> {
    let wanted = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut hits: Vec<SearchHit> = Vec::new();

    let mut titles = conn.prepare_cached(TITLE_HITS)?;
    let rows = titles.query_map(params![expression, i64::from(limit)], |row| {
        Ok(SearchHit {
            thread_id: ThreadId::from(row.get::<_, String>(0)?),
            title: row.get(1)?,
            project_id: ProjectId::from(row.get::<_, String>(2)?),
            snippet: String::new(),
            message: None,
        })
    })?;
    for hit in rows {
        hits.push(hit?);
    }

    // A thread already found by its title may come up again: ask for enough extra rows.
    let extra = i64::try_from(hits.len()).unwrap_or(i64::MAX);
    let mut messages = conn.prepare_cached(MESSAGE_HITS)?;
    let rows = messages.query_map(
        params![expression, i64::from(limit).saturating_add(extra)],
        |row| {
            Ok((
                SearchHit {
                    thread_id: ThreadId::from(row.get::<_, String>(0)?),
                    title: row.get(1)?,
                    project_id: ProjectId::from(row.get::<_, String>(2)?),
                    snippet: String::new(),
                    message: Some(MessageHit {
                        item_id: ItemId::from(row.get::<_, String>(4)?),
                        ordinal: row.get(5)?,
                        role: if row.get(6)? {
                            MessageRole::User
                        } else {
                            MessageRole::Assistant
                        },
                        created_at: row.get(7)?,
                    }),
                },
                row.get::<_, i64>(3)?,
            ))
        },
    )?;
    let mut snippet = conn.prepare_cached(SNIPPET)?;
    for row in rows {
        if hits.len() >= wanted {
            break;
        }
        let (mut hit, item) = row?;
        if hits.iter().any(|known| known.thread_id == hit.thread_id) {
            continue;
        }
        let text: Option<String> =
            snippet.query_row(params![expression, item, SNIPPET_WORDS], |row| row.get(0))?;
        hit.snippet = tidy(&text.unwrap_or_default());
        hits.push(hit);
    }
    hits.truncate(wanted);
    Ok(hits)
}

/// One line: newlines and runs of spaces become a single space.
fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_quoted_one_by_one() {
        assert_eq!(
            match_expression("fix bug").as_deref(),
            Some(r#""fix" "bug""#)
        );
        assert_eq!(
            match_expression("  fix \t bug \n").as_deref(),
            Some(r#""fix" "bug""#)
        );
    }

    #[test]
    fn control_characters_separate_words() {
        assert_eq!(match_expression("a\0b").as_deref(), Some(r#""a" "b""#));
        assert_eq!(match_expression("\"a\0b\"").as_deref(), Some(r#""a b""#));
        assert_eq!(match_expression("\u{0}").as_deref(), None);
    }

    #[test]
    fn quotes_make_phrases() {
        assert_eq!(
            match_expression(r#"say "hello world" now"#).as_deref(),
            Some(r#""say" "hello world" "now""#)
        );
        assert_eq!(match_expression(r#""a b""#).as_deref(), Some(r#""a b""#));
    }

    #[test]
    fn an_unclosed_quote_runs_to_the_end() {
        assert_eq!(
            match_expression(r#"say "hello wor"#).as_deref(),
            Some(r#""say" "hello wor""#)
        );
    }

    #[test]
    fn syntax_is_plain_text() {
        for input in [
            "AND",
            "foo OR",
            "NEAR(a b)",
            "title:x",
            "x*",
            "^x",
            "(x",
            "a AND b",
            "-x",
        ] {
            let expression = match_expression(input).expect(input);
            assert!(
                expression
                    .split(' ')
                    .all(|t| t.starts_with('"') && t.ends_with('"')),
                "{expression}"
            );
        }
    }

    #[test]
    fn nothing_searchable_gives_none() {
        for input in ["", "   ", "\"\"", "\" \"", "-", "***", "()", "\"-\""] {
            assert_eq!(match_expression(input), None, "{input:?}");
        }
    }

    #[test]
    fn terms_are_capped() {
        let input = (0..100)
            .map(|n| format!("w{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            match_expression(&input).expect("terms").split(' ').count(),
            MAX_TERMS
        );
    }
}

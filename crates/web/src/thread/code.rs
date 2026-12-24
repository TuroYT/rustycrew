//! Blocks of code, with colours and a way to copy them.

use crate::app::use_app;
use crate::highlight::{Highlighter, Token};
use crate::ui::{Icon, IconButton, copy};
use leptos::prelude::*;
use std::sync::Arc;

type Runs = Vec<(Token, String)>;

/// Lines beyond this one share a single uncoloured run.
const COLOURED: usize = 3_000;

/// Highlights a text that grows, starting again from the first line that changed.
struct Painter {
    /// Each line, and what it leaves open for the next one.
    lines: Vec<(String, Highlighter)>,
    start: Highlighter,
}

impl Painter {
    fn new(language: &str) -> Self {
        Self {
            lines: Vec::new(),
            start: Highlighter::new(language),
        }
    }

    /// How many lines stay as they were, and the runs of those after them.
    fn update(&mut self, text: &str) -> (usize, Vec<Runs>) {
        let text = text.strip_suffix('\n').unwrap_or(text);
        let mut lines: Vec<&str> = text.splitn(COLOURED + 1, '\n').collect();
        if text.is_empty() {
            lines.clear();
        }
        let same = self
            .lines
            .iter()
            .zip(&lines)
            .take_while(|((known, _), line)| known == *line)
            .count();
        self.lines.truncate(same);
        let mut highlighter = self.lines.last().map_or(self.start, |(_, after)| *after);
        let mut painted = Vec::with_capacity(lines.len() - same);
        for (at, line) in lines.into_iter().enumerate().skip(same) {
            painted.push(if at < COLOURED {
                highlighter.line(line)
            } else {
                vec![(Token::Plain, line.to_owned())]
            });
            self.lines.push((line.to_owned(), highlighter));
        }
        (same, painted)
    }
}

#[derive(Clone)]
struct Line {
    key: u64,
    runs: Arc<Runs>,
}

pub fn runs_view(runs: &[(Token, String)]) -> impl IntoView + use<> {
    runs.iter()
        .map(|(token, text)| match token {
            Token::Plain => text.clone().into_any(),
            token => view! { <span class=token.class()>{text.clone()}</span> }.into_any(),
        })
        .collect_view()
}

/// Code alone. Only the lines that change are drawn again.
#[component]
pub fn Code(
    /// See [`crate::highlight::line`].
    #[prop(into)]
    language: String,
    #[prop(into)] text: Signal<String>,
) -> impl IntoView {
    let wrap = use_app().prefs.memo(|p| p.wrap_code);
    let is_diff = matches!(language.as_str(), "diff" | "patch");
    let painter = StoredValue::new(Painter::new(&language));
    let next_key = StoredValue::new(0_u64);
    let lines = RwSignal::new(Vec::<Line>::new());
    let paint = move |text: &str| {
        let update = painter.try_update_value(|painter| painter.update(text));
        let Some((same, painted)) = update else {
            return;
        };
        let unchanged = painted.is_empty() && lines.with_untracked(Vec::len) == same;
        if unchanged {
            return;
        }
        lines.update(|lines| {
            lines.truncate(same);
            for runs in painted {
                next_key.update_value(|key| *key += 1);
                lines.push(Line {
                    key: next_key.get_value(),
                    runs: Arc::new(runs),
                });
            }
        });
    };
    // Now, so that the block has its size from the first layout on.
    text.with_untracked(|text| paint(text));
    Effect::new(move || text.with(|text| paint(text)));
    view! {
        <pre class="code" class:wrap=move || wrap.get() tabindex="0"><code>
            <For each=move || lines.get() key=|line| line.key let:line>
                <span class=if is_diff { diff_class(&line.runs) } else { "" }>
                    {runs_view(&line.runs)}"\n"
                </span>
            </For>
        </code></pre>
    }
}

/// Diffs in a message get the tints of real ones.
fn diff_class(runs: &Runs) -> &'static str {
    match runs.first() {
        Some((Token::String, _)) => "line-added",
        Some((Token::Number, _)) => "line-removed",
        _ => "",
    }
}

/// The first word of a fence, as shown above the code.
fn label(language: &str) -> String {
    language
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}'))
        .find(|word| !word.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// Code with its language and a button to copy it.
#[component]
pub fn CodeBlock(
    #[prop(into)] language: String,
    #[prop(into)] text: Signal<String>,
) -> impl IntoView {
    let app = use_app();
    let name = label(&language);
    view! {
        <figure class="code-block" dir="ltr">
            <figcaption class="code-head">
                <span>{if name.is_empty() { "text".to_owned() } else { name.clone() }}</span>
                <IconButton
                    icon=Icon::Copy label="Copy code"
                    on:click=move |_| copy(app, text.get_untracked(), "Code")
                />
            </figcaption>
            <Code language=name text/>
        </figure>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(runs: &[Runs]) -> Vec<String> {
        runs.iter()
            .map(|runs| runs.iter().map(|(_, text)| text.as_str()).collect())
            .collect()
    }

    #[test]
    fn only_the_end_is_painted_again() {
        let mut painter = Painter::new("rs");
        assert_eq!(painter.update(""), (0, vec![]));
        let (same, painted) = painter.update("let a = 1;\nlet é");
        assert_eq!(
            (same, joined(&painted)),
            (0, vec!["let a = 1;".into(), "let é".into()])
        );
        let (same, painted) = painter.update("let a = 1;\nlet été = 2;\n");
        assert_eq!((same, joined(&painted)), (1, vec!["let été = 2;".into()]));
        assert_eq!(painter.update("let a = 1;\nlet été = 2;"), (2, vec![]));
        assert_eq!(painter.update("x").0, 0);
        assert_eq!(painter.lines.len(), 1);
    }

    #[test]
    fn an_open_comment_colours_the_lines_added_later() {
        let mut painter = Painter::new("rs");
        painter.update("/* a\n");
        let (_, painted) = painter.update("/* a\nb");
        assert_eq!(painted, [vec![(Token::Comment, "b".to_owned())]]);
        // Closing it earlier repaints what follows.
        let (same, painted) = painter.update("/* a */\nb");
        assert_eq!((same, painted.len()), (0, 2));
        assert_eq!(painted[1], [(Token::Plain, "b".to_owned())]);
    }

    #[test]
    fn long_code_stops_being_coloured() {
        let mut painter = Painter::new("rs");
        let text = "1\n".repeat(COLOURED + 5);
        let (_, painted) = painter.update(&text);
        assert_eq!(painted.len(), COLOURED + 1);
        assert_eq!(painted[COLOURED - 1], [(Token::Number, "1".to_owned())]);
        assert_eq!(
            painted[COLOURED],
            [(Token::Plain, "1\n1\n1\n1\n1".to_owned())]
        );
    }

    #[test]
    fn fences_are_named_by_their_first_word() {
        for (fence, expected) in [
            ("rust,ignore", "rust"),
            ("{.python .x}", ".python"),
            ("", ""),
            ("ts title=é", "ts"),
        ] {
            assert_eq!(label(fence), expected);
        }
    }
}

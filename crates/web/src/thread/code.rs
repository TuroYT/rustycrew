//! Blocks of code, with colours and a way to copy them. Styles: `styles/prose.css`.

use super::copy::CopyButton;
use super::markdown::Markdown;
use crate::app::use_app;
use crate::highlight::{Highlighter, Token};
use crate::panel::FileIcon;
use crate::ui::{Glyph, Icon, IconButton, Kind, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;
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

/// The first word of a fence.
fn label(language: &str) -> String {
    language
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}'))
        .find(|word| !word.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// The file a fence says it is: `title="src/a.rs"`, or a word that looks like a path.
fn file_name(fence: &str) -> Option<String> {
    for key in ["title=", "file=", "filename="] {
        let Some((_, value)) = fence.split_once(key) else {
            continue;
        };
        let name = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next(),
            _ => value.split_whitespace().next(),
        };
        if let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) {
            return Some(name.to_owned());
        }
    }
    let is_path = |word: &&str| {
        let name = word.rsplit('/').next().unwrap_or(word);
        name.rsplit_once('.').is_some_and(|(stem, extension)| {
            !stem.is_empty()
                && (1..=5).contains(&extension.len())
                && extension.chars().all(|c| c.is_ascii_alphanumeric())
        }) && !word.contains(['{', '}', '=', '"'])
    };
    fence
        .split_whitespace()
        .flat_map(|word| word.split(':'))
        .find(is_path)
        .map(str::to_owned)
}

/// A file name whose icon stands for the language. `None` when none does.
fn like(language: &str) -> Option<&'static str> {
    Some(match language.to_ascii_lowercase().as_str() {
        "rust" | "rs" => "a.rs",
        "ts" | "typescript" => "a.ts",
        "tsx" | "jsx" => "a.tsx",
        "js" | "javascript" | "node" => "a.js",
        "py" | "python" | "python3" => "a.py",
        "sh" | "bash" | "zsh" | "fish" | "shell" | "console" | "shellsession" => "a.sh",
        "json" | "jsonc" | "json5" => "a.json",
        "md" | "markdown" | "mdx" => "a.md",
        "html" => "a.html",
        "css" => "a.css",
        "scss" | "sass" | "less" => "a.scss",
        "go" | "golang" => "a.go",
        "rb" | "ruby" => "a.rb",
        "java" => "a.java",
        "kt" | "kotlin" => "a.kt",
        "swift" => "a.swift",
        "c" | "h" => "a.c",
        "cpp" | "c++" | "cc" => "a.cpp",
        "cs" | "csharp" | "c#" => "a.cs",
        "php" => "a.php",
        "lua" => "a.lua",
        "zig" => "a.zig",
        "vue" => "a.vue",
        "svelte" => "a.svelte",
        "yaml" | "yml" => "a.yml",
        "toml" | "ini" => "a.toml",
        "sql" => "a.sql",
        "dockerfile" | "docker" => "Dockerfile", // not translated
        "make" | "makefile" => "Makefile",       // not translated
        "graphql" | "gql" => "a.graphql",
        "csv" => "a.csv",
        _ => return None,
    })
}

fn is_shell(language: &str) -> bool {
    like(language) == Some("a.sh")
}

/// The commands of a session, without its prompts nor what was printed. A script stays as
/// it is.
fn commands(text: &str) -> String {
    let prompted = |line: &str| line.starts_with("$ ") || line.starts_with("% ");
    if !text.lines().any(prompted) {
        return text.trim_end().to_owned();
    }
    let typed: Vec<&str> = text
        .lines()
        .filter(|line| prompted(line))
        .map(|line| &line[2..])
        .collect();
    typed.join("\n")
}

/// Erased, for code blocks can be inside.
fn rendered_view(text: Signal<String>) -> AnyView {
    view! { <div class="code-rendered"><Markdown text streaming=false/></div> }.into_any()
}

/// Code with what it is, and what can be done with it.
#[component]
pub fn CodeBlock(
    /// All that follows the marks of the fence.
    #[prop(into)]
    language: String,
    #[prop(into)] text: Signal<String>,
) -> impl IntoView {
    let app = use_app();
    let name = label(&language);
    let file = file_name(&language);
    let is_diff = matches!(name.as_str(), "diff" | "patch");
    let icon = file.as_deref().or_else(|| like(&name));
    let icon = match icon {
        _ if is_diff => Some(view! { <Glyph icon=Icon::FileDiff/> }.into_any()),
        Some(path) => Some(view! { <FileIcon path/> }.into_any()),
        None => None,
    };
    let title = match (file, icon.is_some()) {
        (Some(file), _) => view! { <span class="truncate">{file}</span> }.into_any(),
        (None, true) => view! { <span class="unseen">{name.clone()}</span> }.into_any(),
        (None, false) if name.is_empty() => view! { <span>{t!("text", "texte")}</span> }.into_any(),
        (None, false) => view! { <span class="truncate">{name.clone()}</span> }.into_any(),
    };
    let wrap = app.prefs.memo(|prefs| prefs.wrap_code);
    let is_shell = is_shell(&name);
    let project = Memo::new(move |_| {
        app.current_project()
            .filter(|_| is_shell && app.shell.full_access())
    });
    let run = move |_| {
        if let Some(project) = project.get_untracked() {
            app.open_terminal(&project, Some(text.with_untracked(|text| commands(text))));
        }
    };
    let is_markdown = like(&name) == Some("a.md");
    let rendered = RwSignal::new(false);
    let small = Size::Xs;
    let quiet = Kind::GhostMuted;
    view! {
        <figure class="code-block" dir="ltr">
            <figcaption class="code-head">
                {icon}
                {title}
                <span class="code-actions">
                    {is_markdown.then(|| view! {
                        <IconButton
                            kind=quiet size=small
                            icon=Signal::derive(move || if rendered.get() { Icon::CodeXml } else { Icon::Eye })
                            label=Signal::derive(move || {
                                if rendered.get() { t!("Show markdown source", "Afficher le source Markdown") } else { t!("Show rendered markdown", "Afficher le rendu Markdown") }.to_owned()
                            })
                            on:click=move |_| rendered.update(|on| *on = !*on)
                        />
                    })}
                    <IconButton
                        kind=quiet size=small icon=Icon::TextWrap
                        label=Signal::derive(move || {
                            if wrap.get() { t!("Disable line wrap", "Sans retour à la ligne") } else { t!("Wrap lines", "Retour à la ligne") }.to_owned()
                        })
                        pressed=wrap
                        on:click=move |_| app.prefs.update(|prefs| prefs.wrap_code = !prefs.wrap_code)
                    />
                    <Show when=move || project.with(Option::is_some)>
                        <IconButton
                            kind=quiet size=small icon=Icon::Play label=t!("Run in terminal", "Exécuter dans le terminal") on:click=run
                        />
                    </Show>
                    <CopyButton label=t!("Copy code", "Copier le code") text=move || text.get_untracked()/>
                </span>
            </figcaption>
            <Show
                when=move || rendered.get()
                fallback=move || view! { <Code language=name.clone() text/> }
            >
                {rendered_view(text)}
            </Show>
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

    #[test]
    fn a_fence_can_name_its_file() {
        for (fence, expected) in [
            ("rust title=\"src/é a.rs\"", Some("src/é a.rs")),
            ("ts file=a.ts x", Some("a.ts")),
            ("ts title=\"\"", None),
            ("ts title=\"open", Some("open")),
            ("ts:src/a.ts", Some("src/a.ts")),
            ("rust src/main.rs", Some("src/main.rs")),
            ("rust,ignore", None),
            ("", None),
            (".python", None),
            ("ts {1.5}", None),
        ] {
            assert_eq!(file_name(fence).as_deref(), expected, "{fence}");
        }
    }

    #[test]
    fn a_session_gives_its_commands() {
        assert_eq!(commands("$ ls é\na b\n$ pwd\n"), "ls é\npwd");
        assert_eq!(commands("ls\npwd\n"), "ls\npwd");
        assert_eq!(commands(""), "");
        assert_eq!(commands("$ "), "");
    }
}

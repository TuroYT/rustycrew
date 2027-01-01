//! What is behind the line of a call: the command and its output, the lines read, the
//! matches, the changes. Styles: `styles/thread.css`.

use super::ansi;
use super::chat::Chat;
use super::code::Code;
use super::copy::CopyButton;
use super::markdown::links::safe_url;
use super::markdown::{Markdown, web_link};
use super::output::{self, Section};
use super::patch::{Patch, counts, read};
use super::words::{bare_command, is_script};
use crate::panel::{FileIcon, Surface};
use crate::paths::{is_absolute, last_slash};
use crate::ui::float::on_resize;
use crate::ui::motion::Rolling;
use crate::ui::{Axis, Button, InlineButton, InlineTone, Kind, Size, Splitter};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::{plural, t, tf};
use rustycrew_proto::*;
use serde_json::Value;

/// Lines of output shown before asking.
const SHOWN_LINES: usize = 200;
/// Outputs beyond this many bytes are not read as JSON.
const LARGEST_JSON: usize = 60_000;
/// Lines and characters of a command shown before asking.
const COMMAND: (usize, usize) = (4, 360);
/// Height of an output, in pixels.
const OUTPUT_HEIGHT: f64 = 320.0;

/// Added and removed lines.
#[component]
pub fn Counts(
    #[prop(into)] added: Signal<u32>,
    #[prop(into)] removed: Signal<u32>,
) -> impl IntoView {
    let label = move || {
        tf!(
            "{} lines added, {} removed",
            "Lignes ajoutées : {}, supprimées : {}",
            added.get(),
            removed.get()
        )
    };
    view! {
        <span class="counts" aria-label=label>
            <span class="added">"+"<Rolling value=added text=short/></span>
            <span class="removed">"-"<Rolling value=removed text=short/></span>
        </span>
    }
}

/// `999`, `1.2k`, `12k`
pub fn short(count: u32) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..10_000 => {
            let tenths = count / 100;
            match tenths % 10 {
                0 => format!("{}k", tenths / 10),
                rest => format!("{}.{rest}k", tenths / 10),
            }
        }
        10_000..1_000_000 => format!("{}k", count / 1_000),
        _ => {
            let tenths = count / 100_000;
            match tenths % 10 {
                0 => format!("{}m", tenths / 10),
                rest => format!("{}.{rest}m", tenths / 10),
            }
        }
    }
}

/// A call that was opened.
pub struct Details {
    pub turn: Option<TurnId>,
    /// Without its output.
    pub call: ToolCall,
    pub output: RwSignal<String>,
}

impl Details {
    pub fn view(self) -> AnyView {
        match self.call.kind {
            _ if is_script(&self.call) => self.script(),
            ToolKind::Command => self.command(),
            ToolKind::Edit if !self.call.changes.is_empty() => self.edit(),
            ToolKind::Read => self.read(),
            ToolKind::Search => self.search(),
            ToolKind::Web => self.web(),
            _ => self.raw(),
        }
    }

    fn input(&self, key: &str) -> Option<&str> {
        self.call
            .input
            .get(key)?
            .as_str()
            .filter(|text| !text.trim().is_empty())
    }

    fn is_done(&self) -> bool {
        !self.call.is_running()
    }

    fn cut(&self) -> impl IntoView + use<> {
        self.call.output_truncated.then(|| {
            view! { <p class="aside">{t!("Output truncated: its middle was left out.", "Sortie tronquée : le milieu a été retiré.")}</p> }
        })
    }

    fn command(self) -> AnyView {
        let command = self.input("command").unwrap_or(&self.call.title).to_owned();
        let done = self.is_done();
        let code = self.call.exit_code.filter(|code| *code != 0);
        view! {
            <div class="command-frame">
                <Command command/>
                <div class="command-output">
                    <Output text=self.output end=true done/>
                    {code.map(|code| view! { <p class="exit-code">{tf!("Exit code {code}", "Code de sortie {code}")}</p> })}
                    {self.cut()}
                </div>
            </div>
        }
        .into_any()
    }

    /// The script as code. The calls it made have lines of their own below.
    fn script(self) -> AnyView {
        let Some(code) = self.input("code").map(str::to_owned) else {
            return self.raw();
        };
        let done = self.is_done();
        let cut = self.cut();
        let copied = StoredValue::new(code.clone());
        view! {
            <div class="command-frame" dir="ltr">
                <div class="script">
                    <Code language="js" text=Signal::stored(code)/>
                    <CopyButton label=t!("Copy script", "Copier le script") text=move || copied.get_value()/>
                </div>
                <div class="command-output">
                    <Output text=self.output end=false done/>
                    {cut}
                </div>
            </div>
        }
        .into_any()
    }

    fn edit(self) -> AnyView {
        let failed = self.call.status == ToolStatus::Failed;
        view! {
            <Changes changes=self.call.changes turn=self.turn/>
            {failed.then(|| view! { <Output text=self.output end=false done=false/> })}
        }
        .into_any()
    }

    fn read(self) -> AnyView {
        let path = self
            .input("file_path")
            .or(self.input("path"))
            .unwrap_or(&self.call.title)
            .to_owned();
        let number = |key: &str| {
            let number = self.call.input.get(key).and_then(Value::as_u64)?;
            u32::try_from(number).ok()
        };
        let start = number("offset").unwrap_or(1).max(1);
        // A title says it better: it is relative to the workspace.
        let shown = if path.ends_with(&self.call.title) {
            self.call.title.clone()
        } else {
            path
        };
        let failed = self.call.status == ToolStatus::Failed;
        if failed {
            return view! { <Output text=self.output end=false done=true/> }.into_any();
        }
        let output = self.output;
        let lines = Memo::new(move |_| output.with(|text| output::numbered(text, start)));
        let range = move || {
            lines.with(|lines| {
                let (first, last) = (lines.first()?.0, lines.last()?.0);
                Some(if first == last {
                    first.to_string()
                } else {
                    format!("{first}–{last}")
                })
            })
        };
        let all = RwSignal::new(false);
        let grid = move || {
            let most = if all.get() { usize::MAX } else { SHOWN_LINES };
            lines.with(|lines| {
                lines
                    .iter()
                    .take(most)
                    .map(|(number, line)| {
                        view! { <span class="line-number">{*number}</span><code>{line.clone()}</code> }
                    })
                    .collect_view()
            })
        };
        let more = move || !all.get() && lines.with(Vec::len) > SHOWN_LINES;
        view! {
            <div class="read-frame" dir="ltr">
                <p class="read-head"><FilePath path=shown/><span class="muted">{range}</span></p>
                <div class="read-lines" tabindex="0">{grid}</div>
                <Show when=more>
                    <InlineButton tone=InlineTone::Muted on:click=move |_| all.set(true)>{t!("Show the other lines", "Afficher les autres lignes")}</InlineButton>
                </Show>
                {self.cut()}
            </div>
        }
        .into_any()
    }

    fn search(self) -> AnyView {
        let done = self.is_done();
        let needles = output::needles(self.input("pattern").or(self.input("query")).unwrap_or(""));
        let output = self.output;
        view! {
            <div class="read-frame" dir="ltr">
                {move || {
                    let sections = output.with(|text| output::sections(text));
                    if sections.is_empty() {
                        return done.then(|| view! { <p class="aside">{t!("Nothing was found.", "Aucun résultat.")}</p> }).into_any();
                    }
                    sections.iter().map(|section| section_view(section, &needles)).collect_view().into_any()
                }}
                {self.cut()}
            </div>
        }
        .into_any()
    }

    fn web(self) -> AnyView {
        let target = self
            .input("url")
            .or(self.input("query"))
            .unwrap_or(&self.call.title);
        let link = match safe_url(target) {
            Some(url) => web_link(target.to_owned().into_any(), url),
            None => target.to_owned().into_any(),
        };
        let prompt = self.input("prompt").map(str::to_owned);
        view! {
            <div class="line-text">
                <p>{link}</p>
                {prompt.map(|prompt| view! { <p class="aside" dir="auto">{prompt}</p> })}
                <Prose text=self.output/>
                {self.cut()}
            </div>
        }
        .into_any()
    }

    /// The input as sent, and the output as it came.
    fn raw(self) -> AnyView {
        let done = self.is_done();
        let output = self.output;
        let laid_out = Memo::new(move |_| {
            let json = done.then(|| output.with(|text| pretty(text))).flatten();
            json.unwrap_or_else(|| output.get())
        });
        let shown = RwSignal::new(String::new());
        Effect::new(move || shown.set(laid_out.get()));
        let cut = self.cut();
        view! {
            <div class="command-frame">
                <Fields input=self.call.input/>
                <div class="command-output">
                    <Output text=shown end=false done/>
                    {cut}
                </div>
            </div>
        }
        .into_any()
    }
}

fn section_view(section: &Section, needles: &[String]) -> impl IntoView + use<> {
    let matches = match section.hits.len() {
        0 => None,
        n => Some(plural!(
            n,
            ["{n} match", "{n} matches"],
            ["{n} résultat", "{n} résultats"]
        )),
    };
    let path = section.path.clone();
    let hits = section
        .hits
        .iter()
        .take(SHOWN_LINES)
        .map(|hit| {
            let text = output::marked(&hit.text, needles)
                .into_iter()
                .map(|(found, text)| match found {
                    true => view! { <mark>{text.to_owned()}</mark> }.into_any(),
                    false => text.to_owned().into_any(),
                })
                .collect_view();
            view! { <span class="line-number">{hit.line}</span><code>{text}</code> }
        })
        .collect_view();
    view! {
        <section class="read-section">
            <p class="read-head">
                {if path.is_empty() {
                    ().into_any()
                } else {
                    view! { <FilePath path/> }.into_any()
                }}
                <span class="muted">{matches}</span>
            </p>
            {(!section.hits.is_empty()).then(|| view! { <div class="read-lines">{hits}</div> })}
        </section>
    }
}

/// A path that opens the file, its folders quieter than its name.
#[component]
fn FilePath(path: String) -> impl IntoView {
    let chat = Chat::expect();
    let (folder, name) = match last_slash(&path) {
        Some(at) => path.split_at(at + 1),
        None => ("", path.as_str()),
    };
    let text = view! {
        <FileIcon path=&path/>
        <span class="truncate"><span class="muted">{folder.to_owned()}</span>{name.to_owned()}</span>
    };
    // Outside of the workspace there is nothing to open.
    if is_absolute(&path) || !untrack(|| chat.app.shell.full_access()) {
        return view! { <span class="read-path">{text}</span> }.into_any();
    }
    view! {
        <button type="button" class="read-path" on:click=move |_| chat.open_file(&path, None)>{text}</button>
    }
    .into_any()
}

/// The input of a tool as readable JSON, unless there is none.
pub fn given(input: &Value) -> Option<String> {
    let empty = match input {
        Value::Null => true,
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    };
    if empty {
        return None;
    }
    serde_json::to_string_pretty(input).ok()
}

/// What was asked of a tool, one line per field.
#[component]
pub fn Fields(input: Value) -> impl IntoView {
    let line = |(key, value): (String, Value)| {
        let value = match value {
            Value::String(text) => text,
            other => other.to_string(),
        };
        view! { <dt>{key}</dt><dd>{value}</dd> }
    };
    match input {
        Value::Object(fields) if !fields.is_empty() => {
            let fields = fields.into_iter().map(line).collect_view();
            view! { <dl class="fields" dir="ltr" tabindex="0">{fields}</dl> }.into_any()
        }
        other => given(&other)
            .map(|text| view! { <pre class="fields">{text}</pre> })
            .into_any(),
    }
}

/// JSON with one value per line. `None` for anything else.
fn pretty(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.starts_with(['{', '[']) || text.len() > LARGEST_JSON {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

/// A command as typed, with a way to copy it.
#[component]
pub fn Command(command: String) -> impl IntoView {
    let shown = bare_command(&command).to_owned();
    let long = shown.lines().count() > COMMAND.0 || shown.chars().count() > COMMAND.1;
    let all = RwSignal::new(!long);
    let copied = StoredValue::new(command);
    view! {
        <div class="command-line" dir="ltr">
            <div class="command-text">
                <pre tabindex="0" class:clamped=move || !all.get()>
                    <span class="prompt" aria-hidden="true">"$ "</span>{shown}
                </pre>
                {long.then(|| view! {
                    <InlineButton tone=InlineTone::Muted on:click=move |_| all.update(|all| *all = !*all)>
                        {move || if all.get() { t!("Show less", "Afficher moins") } else { t!("Show more", "Afficher plus") }}
                    </InlineButton>
                })}
            </div>
            <CopyButton label=t!("Copy command", "Copier la commande") text=move || copied.get_value()/>
        </div>
    }
}

/// What a tool printed. One that still prints stays at its end while the reader is there.
#[component]
fn Output(
    text: RwSignal<String>,
    /// The end matters more than the start.
    end: bool,
    /// Say so when nothing was printed.
    done: bool,
) -> impl IntoView {
    let all = RwSignal::new(false);
    let shown = Memo::new(move |_| {
        let cut = if end { ansi::tail } else { ansi::head };
        let lines = if all.get() { usize::MAX } else { SHOWN_LINES };
        text.with(|text| {
            let (shown, more) = cut(text, lines);
            (shown.to_owned(), more)
        })
    });
    let more = move || shown.with(|(_, more)| *more);
    let nothing = Memo::new(move |_| shown.with(|(shown, _)| shown.is_empty()));
    let view = NodeRef::<html::Pre>::new();
    let inner = NodeRef::<html::Div>::new();
    let following = StoredValue::new(end);
    on_resize(inner, move || {
        if following.try_get_value() == Some(true)
            && let Some(view) = view.try_get_untracked().flatten()
        {
            view.set_scroll_top(view.scroll_height());
        }
    });
    let scrolled = move |_| {
        if let Some(view) = view.get_untracked() {
            let left = view.scroll_height() - view.scroll_top() - view.client_height();
            following.set_value(end && left <= 8);
        }
    };
    let height = RwSignal::new(None::<f64>);
    let most = Signal::derive(|| (crate::ui::float::viewport().1 * 0.6).clamp(120.0, 640.0));
    let earlier = move || {
        view! {
            <InlineButton tone=InlineTone::Muted on:click=move |_| all.set(true)>
                {if end { t!("Show the earlier lines", "Afficher les lignes précédentes") } else { t!("Show the other lines", "Afficher les autres lignes") }}
            </InlineButton>
        }
    };
    view! {
        <Show
            when=move || !nothing.get()
            fallback=move || done.then(|| view! { <p class="aside no-output">{t!("No output.", "Aucune sortie.")}</p> })
        >
            {move || (end && more()).then(earlier)}
            <pre
                class="output" tabindex="0" node_ref=view on:scroll=scrolled
                style:max-height=move || height.get().map(|height| format!("{height}px"))
            >
                <div node_ref=inner>{move || shown.with(|(shown, _)| ansi::view(shown))}</div>
            </pre>
            {move || (!end && more()).then(earlier)}
            <Splitter
                axis=Axis::Vertical label=t!("Output height", "Hauteur de la sortie") min=48.0 max=most default=OUTPUT_HEIGHT
                size=Signal::derive(move || height.get().unwrap_or(OUTPUT_HEIGHT))
                on_resize=move |to| height.set(Some(to)) on_done=|()| ()
            />
        </Show>
    }
}

/// An output written for people: the answer of a subagent, a page.
#[component]
pub fn Prose(text: RwSignal<String>) -> impl IntoView {
    view! {
        <Show when=move || text.with(|text| !text.trim().is_empty())>
            <Markdown text streaming=false media=true/>
        </Show>
    }
}

/// Files touched by a call or by the action to approve, each with its change.
#[component]
pub fn Changes(
    changes: Vec<FileChange>,
    /// The turn whose diff can be opened.
    #[prop(optional_no_strip)]
    turn: Option<TurnId>,
) -> impl IntoView {
    let chat = Chat::expect();
    // The diff tab shows the turns of the thread, not those of a side conversation.
    let turn = StoredValue::new(turn.filter(|_| !chat.app.commands.is_beside()));
    changes
        .into_iter()
        .map(|change| {
            let lines = change.patch.as_deref().map(read).unwrap_or_default();
            let (added, removed) = counts(&lines);
            let kind = match change.kind {
                ChangeKind::Added => Some(t!("New file", "Nouveau fichier")),
                ChangeKind::Deleted => Some(t!("Deleted", "Supprimé")),
                ChangeKind::Renamed => Some(t!("Renamed", "Renommé")),
                ChangeKind::Modified => None,
            };
            let (path, opened) = (change.path.clone(), change.path.clone());
            let open = move |_| {
                let scope = turn.get_value().map(|turn_id| DiffScope::Turn { turn_id });
                let path = Some(opened.clone());
                crate::panel::open(chat.app, Surface::Diff { scope, path });
            };
            view! {
                <figure class="change">
                    <figcaption class="change-head">
                        <FilePath path=change.path/>
                        {kind.map(|kind| view! { <small>{kind}</small> })}
                        {(!lines.is_empty()).then(|| view! { <Counts added removed/> })}
                        {turn.with_value(Option::is_some).then(|| view! {
                            <Button kind=Kind::Outline size=Size::Xs on:click=open>{t!("Open diff", "Ouvrir le diff")}</Button>
                        })}
                    </figcaption>
                    {if lines.is_empty() {
                        view! { <p class="aside">{t!("The change cannot be shown here.", "La modification ne peut pas être affichée ici.")}</p> }.into_any()
                    } else {
                        view! { <Patch lines path/> }.into_any()
                    }}
                </figure>
            }
        })
        .collect_view()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn large_counts_are_shortened() {
        for (count, expected) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1k"),
            (1_299, "1.2k"),
            (9_999, "9.9k"),
            (10_000, "10k"),
            (999_999, "999k"),
            (1_000_000, "1m"),
            (1_250_000, "1.2m"),
        ] {
            assert_eq!(short(count), expected);
        }
    }

    #[test]
    fn json_is_laid_out_and_the_rest_left_alone() {
        assert_eq!(pretty(" {\"é\":1} ").as_deref(), Some("{\n  \"é\": 1\n}"));
        for text in ["", "a", "1", "{", "[1", "[a](b)"] {
            assert_eq!(pretty(text), None, "{text}");
        }
        assert_eq!(pretty(&format!("[{}]", " ".repeat(LARGEST_JSON))), None);
        assert_eq!(given(&Value::Null), None);
        assert_eq!(given(&json!({})), None);
        assert_eq!(given(&json!([])).as_deref(), Some("[]"));
    }
}

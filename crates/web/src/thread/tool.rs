//! Tool calls: groups, one line per call, and the details of each kind.
//! Styles: `styles/thread.css`.

use super::ansi;
use super::chat::{Block, Chat, FoldState};
use super::code::CodeBlock;
use super::groups::{Deed, Kind, summary};
use super::markdown::links::safe_url;
use super::markdown::{Linked, Markdown, web_link};
use super::patch::{Patch, counts, read};
use super::row::{Reasoning, block_view};
use crate::clock::{Elapsed, duration};
use crate::state::thread::Row;
use crate::ui::{Glyph, Icon, IconButton, copy};
use leptos::prelude::*;
use rustycrew_proto::*;
use serde_json::Value;
use std::sync::Arc;

/// Lines of output under a call that runs.
const LIVE_LINES: usize = 5;
/// Lines of output shown before asking.
const SHOWN_LINES: usize = 200;
/// Outputs beyond this many bytes are not read as JSON.
const LARGEST_JSON: usize = 60_000;

/// For [`Elapsed`].
pub const NOT_YET: Option<Millis> = None;

fn call_of<T>(body: &ItemBody, read: impl FnOnce(&ToolCall) -> T) -> Option<T> {
    match body {
        ItemBody::Tool(call) => Some(read(call)),
        _ => None,
    }
}

/// Consecutive calls and the thoughts between them, folded to one line. Calls that run
/// or failed stay in sight.
#[component]
pub fn Work(
    /// Its first row.
    id: ItemId,
    rows: ArcRwSignal<Vec<Arc<Row>>>,
) -> impl IntoView {
    let chat = Chat::expect();
    let rows = RwSignal::from(rows);
    let fold = chat.fold(format!("work {id}"), false);
    let alone = Memo::new(move |_| rows.with(|rows| rows.len() == 1));
    let line = Memo::new(move |_| {
        let deeds: Vec<Deed> = rows.with(|rows| {
            rows.iter()
                .filter_map(|row| row.body.with(|body| call_of(body, Deed::of)))
                .collect()
        });
        summary(&deeds)
    });
    let shown = move || {
        let mut rows = rows.get();
        if !alone.get() && !fold.open.get() {
            rows.retain(|row| {
                let kind = row.body.with(Kind::of);
                matches!(kind, Kind::Tool(ToolStatus::Running | ToolStatus::Failed))
            });
        }
        rows
    };
    view! {
        <div class="item work">
            <Show when=move || !alone.get()>
                <button
                    type="button" class="line"
                    aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
                >
                    <Glyph icon=chevron(fold)/>
                    <span class="line-title">{line}</span>
                </button>
            </Show>
            <div class="work-rows" class:nested=move || !alone.get()>
                <For each=shown key=|row| row.id.clone() let:row>
                    {match row.body.with_untracked(Kind::of) {
                        Kind::Tool(_) => view! { <Tool row/> }.into_any(),
                        _ => view! { <Reasoning row/> }.into_any(),
                    }}
                </For>
            </div>
        </div>
    }
}

fn chevron(fold: FoldState) -> Signal<Icon> {
    Signal::derive(move || {
        if fold.open.get() {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        }
    })
}

/// What the line of a call shows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Head {
    icon: Icon,
    /// The tool, when the icon and the title do not say enough.
    name: Option<String>,
    title: String,
    status: ToolStatus,
    exit_code: Option<i32>,
    added: u32,
    removed: u32,
    ended_at: Option<Millis>,
}

impl Head {
    fn of(call: &ToolCall) -> Self {
        let (added, removed) = call
            .changes
            .iter()
            .filter_map(|change| change.patch.as_deref())
            .map(|patch| counts(&read(patch)))
            .fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
        let named = matches!(
            call.kind,
            ToolKind::Mcp | ToolKind::Other | ToolKind::Subagent
        );
        Self {
            icon: icon(call.kind),
            name: Some(call.name.clone())
                .filter(|name| named && *name != call.title && !name.starts_with("mcp__")),
            title: call.title.clone(),
            status: call.status,
            exit_code: call.exit_code,
            added,
            removed,
            ended_at: call.ended_at,
        }
    }

    /// Why it did not work, in two words.
    fn trouble(&self) -> Option<String> {
        match (self.status, self.exit_code) {
            (ToolStatus::Failed, Some(code)) if code != 0 => Some(format!("Exit code {code}")),
            (ToolStatus::Failed, _) => Some("Failed".to_owned()),
            (ToolStatus::Cancelled, _) => Some("Not run to the end".to_owned()),
            _ => None,
        }
    }
}

pub fn icon(kind: ToolKind) -> Icon {
    match kind {
        ToolKind::Command => Icon::Terminal,
        ToolKind::Edit => Icon::Pencil,
        ToolKind::Read => Icon::File,
        ToolKind::Search => Icon::Search,
        ToolKind::Web => Icon::Globe,
        ToolKind::Mcp => Icon::Unplug,
        ToolKind::Subagent => Icon::Bot,
        ToolKind::Other => Icon::Settings,
    }
}

/// Said to those who do not see the icon.
fn kind_label(icon: Icon) -> &'static str {
    match icon {
        Icon::Terminal => "Command",
        Icon::Pencil => "Edit",
        Icon::File => "Read",
        Icon::Search => "Search",
        Icon::Globe => "Web",
        Icon::Bot => "Subagent",
        _ => "Tool",
    }
}

/// One call: a line, and its details once opened. A failure opens by itself.
#[component]
fn Tool(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let output = RwSignal::from(row.text.clone());
    let head = Memo::new(move |_| body.with(|body| call_of(body, Head::of)));
    let status = Memo::new(move |_| head.with(|head| head.as_ref().map(|head| head.status)));
    let running = Memo::new(move |_| status.get() == Some(ToolStatus::Running));
    let failed = Memo::new(move |_| status.get() == Some(ToolStatus::Failed));
    let fold = chat.fold(format!("tool {}", row.id), failed);
    let started = row.created_at;
    let line = move || {
        head.get().map(|head| {
            let trouble = head.trouble();
            let changed = head.added + head.removed > 0;
            let took = head
                .ended_at
                .map(|end| end - started)
                .filter(|took| *took >= 1000);
            view! {
                <span class="tool-icon" role="img" aria-label=kind_label(head.icon)>
                    {if head.status == ToolStatus::Running {
                        view! { <Spinner/> }.into_any()
                    } else {
                        view! { <Glyph icon=head.icon/> }.into_any()
                    }}
                </span>
                {head.name.map(|name| view! { <span class="tool-name">{name}</span> })}
                <span class="tool-title mono">{head.title}</span>
                {changed.then(|| view! { <Counts added=head.added removed=head.removed/> })}
                {trouble.map(|trouble| view! { <span class="tool-trouble">{trouble}</span> })}
                {took.map(|took| view! { <span class="tool-time">{duration(took)}</span> })}
            }
        })
    };
    let id = StoredValue::new(row.id.clone());
    let nested = RwSignal::from(chat.children(&row.id));
    let live = move || running.get() && !fold.open.get();
    view! {
        <div class="tool" class:tool-failed=failed>
            <button
                type="button" class="line"
                aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
            >
                {line}
                <Show when=move || running.get()>
                    <span class="tool-time"><Elapsed start=started end=NOT_YET/></span>
                </Show>
            </button>
            <Show when=live>
                {move || latest(&nested.get()).map(|title| view! { <p class="tool-latest mono">{title}</p> })}
                {move || output.with(|text| {
                    let (last, _) = ansi::tail(text, LIVE_LINES);
                    (!last.is_empty()).then(|| view! { <pre class="output">{ansi::view(last)}</pre> })
                })}
            </Show>
            {move || fold.open.get().then(|| body.get()).and_then(|body| match body {
                ItemBody::Tool(call) => {
                    let details = Details { chat, item: id.get_value(), call, output };
                    Some(view! { <div class="details">{details.view()}</div> })
                }
                _ => None,
            })}
        </div>
    }
}

/// What a subagent is doing: the title of its last call.
fn latest(blocks: &[Block]) -> Option<String> {
    let Block::Work { rows, .. } = blocks.last()? else {
        return None;
    };
    let last = rows.with(|rows| rows.last().cloned())?;
    last.body
        .with(|body| call_of(body, |call| call.title.clone()))
}

#[component]
pub fn Spinner() -> impl IntoView {
    view! {
        <svg class="spinner" viewBox="0 0 10 10" width="12" height="12" aria-hidden="true">
            <path d="M9 5a4 4 0 1 1-4-4"/>
        </svg>
    }
}

/// Added and removed lines.
#[component]
pub fn Counts(added: u32, removed: u32) -> impl IntoView {
    view! {
        <span class="counts" aria-label=format!("{added} lines added, {removed} removed")>
            <span class="added">{format!("+{added}")}</span>
            <span class="removed">{format!("-{removed}")}</span>
        </span>
    }
}

/// A call that was opened.
struct Details {
    chat: Chat,
    item: ItemId,
    /// Without its output.
    call: ToolCall,
    output: RwSignal<String>,
}

impl Details {
    fn view(self) -> AnyView {
        match self.call.kind {
            ToolKind::Command => self.command(),
            ToolKind::Edit if !self.call.changes.is_empty() => self.edit(),
            ToolKind::Read => self.read(),
            ToolKind::Search => self.search(),
            ToolKind::Web => self.web(),
            ToolKind::Subagent => self.subagent(),
            ToolKind::Edit | ToolKind::Mcp | ToolKind::Other => self.raw(),
        }
    }

    fn input(&self, key: &str) -> Option<&str> {
        self.call
            .input
            .get(key)?
            .as_str()
            .filter(|text| !text.trim().is_empty())
    }

    fn cut(&self) -> impl IntoView + use<> {
        self.call.output_truncated.then(|| {
            view! { <p class="aside">"The output was too long: its middle was left out."</p> }
        })
    }

    fn command(self) -> AnyView {
        let command = self.input("command").unwrap_or(&self.call.title).to_owned();
        let why = self.input("description").map(str::to_owned);
        let done = self.call.status != ToolStatus::Running;
        view! {
            {why.map(|why| view! { <p class="aside" dir="auto">{why}</p> })}
            <Command command/>
            <Output text=self.output end=true done/>
            {self.cut()}
        }
        .into_any()
    }

    fn edit(self) -> AnyView {
        let trouble = self.call.status == ToolStatus::Failed;
        view! {
            <Changes changes=self.call.changes/>
            {trouble.then(|| view! { <Output text=self.output end=false done=false/> })}
        }
        .into_any()
    }

    fn read(self) -> AnyView {
        let path = self
            .input("file_path")
            .or(self.input("path"))
            .unwrap_or(&self.call.title);
        let line = self.call.input.get("offset").and_then(Value::as_u64);
        let shown = match line.filter(|line| *line > 0) {
            Some(line) => format!("{path}:{line}"),
            None => path.to_owned(),
        };
        view! {
            <p class="mono"><Linked text=shown/></p>
            <Output text=self.output end=false done=false/>
            {self.cut()}
        }
        .into_any()
    }

    fn search(self) -> AnyView {
        let done = self.call.status != ToolStatus::Running;
        let output = self.output;
        view! {
            {move || output.with(|text| {
                let (shown, more) = ansi::head(text, SHOWN_LINES);
                if shown.is_empty() {
                    return done.then(|| view! { <p class="aside">"Nothing was found."</p> }.into_any());
                }
                Some(view! {
                    <pre class="output"><Linked text=shown.to_owned()/></pre>
                    {more.then(|| view! { <p class="aside">{format!("The first {SHOWN_LINES} lines.")}</p> })}
                }.into_any())
            })}
            {self.cut()}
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
            <p>{link}</p>
            {prompt.map(|prompt| view! { <p class="aside" dir="auto">{prompt}</p> })}
            <Prose text=self.output/>
            {self.cut()}
        }
        .into_any()
    }

    fn subagent(self) -> AnyView {
        let prompt = self.input("prompt").map(str::to_owned);
        let children = RwSignal::from(self.chat.children(&self.item));
        let fold = self.chat.fold(format!("prompt {}", self.item), false);
        view! {
            {prompt.map(|prompt| {
                let prompt = StoredValue::new(prompt);
                view! {
                    <button
                        type="button" class="line"
                        aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
                    >
                        <Glyph icon=chevron(fold)/>
                        <span class="line-title">"Its instructions"</span>
                    </button>
                    <Show when=move || fold.open.get()>
                        <div class="details"><Markdown text=prompt.get_value() streaming=false/></div>
                    </Show>
                }
            })}
            <For each=move || children.get() key=Block::key let:block>
                {block_view(block)}
            </For>
            <Prose text=self.output/>
            {self.cut()}
        }
        .into_any()
    }

    /// The input as sent, and the output as it came.
    fn raw(self) -> AnyView {
        let input = given(&self.call.input);
        let done = self.call.status != ToolStatus::Running;
        let output = self.output;
        let json = Memo::new(move |_| done.then(|| output.with(|text| pretty(text))).flatten());
        view! {
            {input.map(|input| view! { <CodeBlock language="json" text=input/> })}
            {move || match json.get() {
                Some(json) => view! { <CodeBlock language="json" text=json/> }.into_any(),
                None => view! { <Output text=output end=false done/> }.into_any(),
            }}
            {self.cut()}
        }
        .into_any()
    }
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
    let chat = Chat::expect();
    let copied = StoredValue::new(command.clone());
    view! {
        <div class="command-line" dir="ltr">
            <pre tabindex="0"><span class="prompt" aria-hidden="true">"$ "</span>{command}</pre>
            <IconButton
                icon=Icon::Copy label="Copy command"
                on:click=move |_| copy(chat.app, copied.get_value(), "Command")
            />
        </div>
    }
}

/// What a tool printed.
#[component]
fn Output(
    text: RwSignal<String>,
    /// The end matters more than the start.
    end: bool,
    /// Say so when nothing was printed.
    done: bool,
) -> impl IntoView {
    let all = RwSignal::new(false);
    let cut = move |text: &str| {
        let cut = if end { ansi::tail } else { ansi::head };
        let lines = if all.get() { usize::MAX } else { SHOWN_LINES };
        let (shown, more) = cut(text, lines);
        (shown.to_owned(), more)
    };
    let shown = Memo::new(move |_| text.with(|text| cut(text)));
    let more = move || {
        view! {
            <button type="button" class="more" on:click=move |_| all.set(true)>
                {if end { "Show the earlier lines" } else { "Show the other lines" }}
            </button>
        }
    };
    move || {
        let (shown, cut) = shown.get();
        if shown.is_empty() {
            return done.then(|| view! { <p class="aside">"It printed nothing."</p> }.into_any());
        }
        Some(
            view! {
                {(cut && end).then(more)}
                <pre class="output" tabindex="0">{ansi::view(&shown)}</pre>
                {(cut && !end).then(more)}
            }
            .into_any(),
        )
    }
}

/// An output written for people: the answer of a subagent, a page.
#[component]
fn Prose(text: RwSignal<String>) -> impl IntoView {
    view! {
        <Show when=move || text.with(|text| !text.trim().is_empty())>
            <div class="output-prose"><Markdown text streaming=false/></div>
        </Show>
    }
}

/// Files touched by a call or by the action to approve, each with its change.
#[component]
pub fn Changes(changes: Vec<FileChange>) -> impl IntoView {
    changes
        .into_iter()
        .map(|change| {
            let lines = change.patch.as_deref().map(read).unwrap_or_default();
            let (added, removed) = counts(&lines);
            let kind = match change.kind {
                ChangeKind::Added => Some("New file"),
                ChangeKind::Deleted => Some("Deleted"),
                ChangeKind::Renamed => Some("Renamed"),
                ChangeKind::Modified => None,
            };
            let path = change.path.clone();
            view! {
                <figure class="change">
                    <figcaption class="change-head">
                        <span class="mono"><Linked text=change.path/></span>
                        {kind.map(|kind| view! { <small>{kind}</small> })}
                        {(!lines.is_empty()).then(|| view! { <Counts added removed/> })}
                    </figcaption>
                    {if lines.is_empty() {
                        view! { <p class="aside">"The change cannot be shown here."</p> }.into_any()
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

    fn call() -> ToolCall {
        ToolCall {
            name: "Bash".into(),
            kind: ToolKind::Command,
            title: "ls é".into(),
            status: ToolStatus::Completed,
            input: Value::Null,
            output: String::new(),
            output_truncated: false,
            exit_code: Some(0),
            changes: Vec::new(),
            ended_at: None,
            background: false,
            agent: None,
        }
    }

    #[test]
    fn a_line_says_what_went_wrong() {
        let mut call = call();
        assert_eq!(Head::of(&call).trouble(), None);
        call.status = ToolStatus::Failed;
        assert_eq!(Head::of(&call).trouble().as_deref(), Some("Failed"));
        call.exit_code = Some(101);
        assert_eq!(Head::of(&call).trouble().as_deref(), Some("Exit code 101"));
        call.status = ToolStatus::Cancelled;
        assert!(Head::of(&call).trouble().is_some());
    }

    #[test]
    fn a_line_counts_what_changed_and_names_unknown_tools() {
        let mut call = call();
        let change = |patch: Option<&str>| FileChange {
            path: "é".into(),
            kind: ChangeKind::Modified,
            patch: patch.map(Into::into),
        };
        call.changes = vec![
            change(Some("@@ -1 +1,2 @@\n-a\n+b\n+c")),
            change(None),
            change(Some("@@ -1 +0,0 @@\n-a")),
        ];
        let head = Head::of(&call);
        assert_eq!((head.added, head.removed, head.name), (2, 2, None));
        call.kind = ToolKind::Other;
        assert_eq!(Head::of(&call).name.as_deref(), Some("Bash"));
        call.name = "mcp__git__log".into();
        assert_eq!(Head::of(&call).name, None);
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

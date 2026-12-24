//! One file: read, previewed, or handed to the editor.

use super::Files;
use super::editor::Editor;
use super::text::{Preview, for_field, preview, size};
use crate::highlight::Highlighter;
use crate::panel::code::{LINE_HEIGHT, code, colour, comment, language};
use crate::panel::diff::model::columns;
use crate::panel::drafts::{self, Field};
use crate::panel::lazy::{Block, Lazy};
use crate::panel::notes::{CommentBox, Notes};
use crate::panel::{Latest, Load, Path, copy_path};
use crate::router::encode;
use crate::thread::markdown::Markdown;
use crate::ui::{
    Button, Dialog, Glyph, Icon, IconButton, Kind, MenuButton, MenuEntry, Segmented, TextField,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::FileRead;
use rustycrew_proto::{DiffLine, FileContent, LineKind};
use std::sync::Arc;
use std::time::Duration;

const BLOCK: usize = 50;
/// Lines above the one jumped to.
const ABOVE: f64 = 6.0;

#[component]
pub fn Viewer(files: Files, path: String) -> impl IntoView {
    let content = RwSignal::new(Load::<FileContent>::Waiting);
    let again = RwSignal::new(0u32);
    let latest = Latest::new();
    let name = StoredValue::new(path.clone());
    Effect::new(move || {
        again.track();
        if files.revision.get() == 0 {
            return;
        }
        let ticket = latest.next();
        let reply = files.app.net.call(FileRead {
            thread_id: files.thread_id.get_value(),
            path: name.get_value(),
        });
        spawn_local(async move {
            let reply = Load::from(reply.await);
            if latest.is(ticket) && content.with_untracked(|now| *now != reply) {
                content.set(reply);
            }
        });
    });

    let kind = preview(&path);
    let line = Memo::new(move |_| files.open.with(|open| open.as_ref().and_then(|o| o.line)));
    let previewed = RwSignal::new(kind.is_some() && line.get_untracked().is_none());
    Effect::new(move || {
        if line.get().is_some() {
            previewed.set(false);
        }
    });
    let editing = RwSignal::new(has_draft(files, &path));
    let asking = RwSignal::new(false);
    let shape = Memo::new(move |_| {
        content.with(|content| match content {
            Load::Ready(FileContent::Text { truncated, .. }) => Shape::Text {
                truncated: *truncated,
            },
            _ => Shape::Other,
        })
    });
    let is_text = move || shape.get() != Shape::Other;
    let may_edit =
        move || shape.get() == Shape::Text { truncated: false } && files.app.shell.full_access();
    let entries = move || {
        let mut entries = vec![copy_path(files.app, &name.get_value())];
        if untrack(is_text) && !editing.get_untracked() {
            entries.push(
                MenuEntry::item("Go to line", move || asking.set(true))
                    .icon(Icon::ArrowDown)
                    .into(),
            );
        }
        entries.push(
            MenuEntry::item("Read again", move || again.update(|n| *n += 1))
                .icon(Icon::RefreshCw)
                .into(),
        );
        entries
    };
    view! {
        <div class="panel-bar">
            <span class="files-back">
                <IconButton icon=Icon::ArrowLeft label="Files" on:click=move |_| files.browsing.set(true)/>
            </span>
            <Path path=path.clone()/>
            <span class="panel-bar-end">
                <Show when=move || kind.is_some() && is_text() && !editing.get()>
                    <Segmented
                        label="Show" options=vec![(true, "Preview"), (false, "Source")]
                        value=previewed on_change=move |on| previewed.set(on)
                    />
                </Show>
                <Show when=move || may_edit() && !editing.get()>
                    <Button icon=Icon::Pencil on:click=move |_| editing.set(true)>"Edit"</Button>
                </Show>
                <MenuButton label="File actions" entries><Glyph icon=Icon::Ellipsis/></MenuButton>
            </span>
        </div>
        <Show when=move || asking.get()>
            <GoToLine files path=name.get_value() on_close=move || asking.set(false)/>
        </Show>
        {move || {
            if editing.get() {
                return view! { <Editor files path=name.get_value() content editing/> }.into_any();
            }
            let preview = kind.filter(|_| previewed.get());
            content.with(|content| shown(files, name.get_value(), content, preview, again))
        }}
    }
}

/// What the bar needs to know of the content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Text { truncated: bool },
    Other,
}

fn has_draft(files: Files, path: &str) -> bool {
    let field = Field::File(path.to_owned());
    files
        .thread_id
        .with_value(|id| drafts::get(id, &field).is_some())
}

fn shown(
    files: Files,
    path: String,
    content: &Load<FileContent>,
    preview: Option<Preview>,
    again: RwSignal<u32>,
) -> AnyView {
    match content {
        Load::Waiting => {
            view! { <div class="empty" aria-busy="true"><p>"Reading the file…"</p></div> }
                .into_any()
        }
        Load::Failed(error) => view! {
            <div class="empty">
                <p class="panel-failure">{error.message.clone()}</p>
                <Button on:click=move |_| again.update(|n| *n += 1)>"Try again"</Button>
            </div>
        }
        .into_any(),
        Load::Ready(FileContent::Binary { size: bytes }) => {
            let bytes = size(*bytes);
            view! {
                <div class="empty">
                    <p>{format!("This file is not text, or is too large to show ({bytes}).")}</p>
                </div>
            }
            .into_any()
        }
        Load::Ready(FileContent::Image { mime, data }) => {
            picture(&path, format!("data:{mime};base64,{data}"))
        }
        Load::Ready(FileContent::Text { text, .. }) if preview == Some(Preview::Svg) => {
            // Shown as an image, so that scripts inside it do not run.
            picture(&path, format!("data:image/svg+xml,{}", encode(text)))
        }
        Load::Ready(FileContent::Text { text, .. }) if preview.is_some() => {
            let text = text.clone();
            view! {
                <div class="files-preview">
                    <Markdown text=Signal::derive(move || text.clone()) streaming=Signal::derive(|| false)/>
                </div>
            }
            .into_any()
        }
        Load::Ready(FileContent::Text {
            text, truncated, ..
        }) => {
            let lines = lines(text);
            view! { <Source files path lines truncated=*truncated/> }.into_any()
        }
    }
}

fn picture(path: &str, source: String) -> AnyView {
    let name = path.rsplit('/').next().unwrap_or(path).to_owned();
    let dimensions = RwSignal::new(String::new());
    let measure = move |event: web_sys::Event| {
        let image = event_target::<web_sys::HtmlElement>(&event);
        let read = |name: &str| {
            js_sys::Reflect::get(&image, &name.into())
                .ok()
                .and_then(|value| value.as_f64())
                .unwrap_or_default()
        };
        dimensions.set(format!(
            "{} × {}",
            read("naturalWidth"),
            read("naturalHeight")
        ));
    };
    view! {
        <figure class="files-image">
            <img src=source alt=name on:load=measure/>
            <figcaption>{dimensions}</figcaption>
        </figure>
    }
    .into_any()
}

fn lines(text: &str) -> Arc<[DiffLine]> {
    let text = for_field(text);
    let mut lines: Vec<&str> = text.split('\n').collect();
    // The end of the last line is not a line of its own.
    if lines.len() > 1 && lines.last() == Some(&"") {
        lines.pop();
    }
    let line = |(number, text): (u32, &str)| DiffLine {
        kind: LineKind::Context,
        old: None,
        new: Some(number),
        text: text.to_owned(),
    };
    (1..).zip(lines).map(line).collect()
}

/// What the lines before each block leave open, such as a comment.
fn starts(language: &str, lines: &[DiffLine]) -> Vec<Highlighter> {
    let mut colours = Highlighter::new(language);
    let mut starts = Vec::with_capacity(lines.len().div_ceil(BLOCK));
    for block in lines.chunks(BLOCK) {
        starts.push(colours);
        for line in block {
            colour(&mut colours, &line.text);
        }
    }
    starts
}

/// The text with line numbers. Mounts only the lines near the visible part.
#[component]
fn Source(files: Files, path: String, lines: Arc<[DiffLine]>, truncated: bool) -> impl IntoView {
    let app = files.app;
    let lazy = Lazy::new();
    let notes = files.thread_id.with_value(|id| Notes::new(app, id));
    let wrap = app.prefs.memo(|p| p.wrap_code);
    let longest = lines.iter().map(|line| columns(&line.text)).max();
    let width = format!("calc({}ch + 5rem)", longest.unwrap_or(0).min(2_100));
    let last = lines.len();
    let target = Memo::new(move |_| {
        let open = files.open.get()?;
        let line = open.line?;
        Some(((line.max(1) as usize).min(last), open.request))
    });
    jump(lazy, target);

    let starts = starts(&language(&path), &lines);
    let path: Arc<str> = path.into();
    let make = {
        let (lines, path) = (lines.clone(), path.clone());
        Callback::new(move |text: String| {
            let picked = notes.picked.get_untracked()?;
            let lines: Vec<&DiffLine> = lines.get(picked.lines())?.iter().collect();
            comment(&path, &lines, &text)
        })
    };
    let row = {
        let (lines, path) = (lines.clone(), path.clone());
        move |colours: &mut Highlighter, at: usize| {
            let picked = {
                let path = path.clone();
                move || notes.has(&path, None, at)
            };
            let written = {
                let path = path.clone();
                Memo::new(move |_| notes.is_written_under(&path, at))
            };
            let aimed = move || target.get().is_some_and(|(line, _)| line == at + 1);
            view! {
                <div class="code-line" class:picked=picked class:aimed=aimed data-line=at>
                    <span class="ln">{at + 1}</span>
                    {code(colour(colours, &lines[at].text), &lines[at].text, &[])}
                </div>
                {move || written.get().then(|| view! { <CommentBox notes make/> })}
            }
        }
    };
    let blocks = (0..lines.len())
        .step_by(BLOCK)
        .zip(starts)
        .map(|(start, colours)| {
            let row = row.clone();
            let range = start..(start + BLOCK).min(lines.len());
            view! {
                <Block lazy height=range.len() * LINE_HEIGHT>
                    {
                        let mut colours = colours;
                        range.clone().map(|at| row(&mut colours, at)).collect_view()
                    }
                </Block>
            }
        })
        .collect_view();
    let hovered = path.clone();
    view! {
        <div
            class="files-source" class:wrap=wrap node_ref=lazy.root tabindex="-1"
            on:pointerdown=move |event| notes.on_press(&event, &path)
            on:pointerover=move |event| notes.on_hover(&event, &hovered)
        >
            <div class="hunks-lines" style:--code-width=width>{blocks}</div>
            {truncated.then(|| view! {
                <p class="no-lines">"The rest of this file is too large to show here, so it cannot be edited here either."</p>
            })}
        </div>
    }
}

/// Scrolls to the line asked for, each time one is.
fn jump(lazy: Lazy, target: Memo<Option<(usize, u64)>>) {
    Effect::new(move || {
        let (Some(root), Some((line, _))) = (lazy.root.get(), target.get()) else {
            return;
        };
        let top = (line as f64 - 1.0 - ABOVE) * LINE_HEIGHT as f64;
        root.set_scroll_top(top.max(0.0) as i32);
        // Wrapped lines above make that a guess: correct it once the line is there.
        let settle = move || {
            let row = lazy.root.try_get_untracked().flatten().and_then(|root| {
                let row = format!("[data-line='{}']", line - 1);
                root.query_selector(&row).ok().flatten()
            });
            if let Some(row) = row {
                let options = web_sys::ScrollIntoViewOptions::new();
                options.set_block(web_sys::ScrollLogicalPosition::Center);
                row.scroll_into_view_with_scroll_into_view_options(&options);
            }
        };
        set_timeout(settle, Duration::from_millis(80));
    });
}

#[component]
fn GoToLine(
    files: Files,
    path: String,
    on_close: impl Fn() + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let typed = RwSignal::new(String::new());
    let line = move || typed.with(|typed| typed.trim().parse::<u32>().ok().filter(|n| *n > 0));
    let go = move || {
        if let Some(line) = untrack(line) {
            files.show(path.clone(), Some(line));
            on_close();
        }
    };
    let submit = go.clone();
    view! {
        <Dialog title="Go to line" size="small" on_close=move |()| on_close()>
            <TextField
                label="Line number" value=typed autofocus=true
                on:keydown=move |event: web_sys::KeyboardEvent| {
                    if event.key() == "Enter" {
                        submit();
                    }
                }
            />
            <Button
                kind=Kind::Primary disabled=Signal::derive(move || line().is_none())
                on:click=move |_| go()
            >"Go to line"</Button>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_numbered_and_the_last_end_is_no_line() {
        let texts = |text: &str| -> Vec<String> {
            lines(text).iter().map(|line| line.text.clone()).collect()
        };
        assert_eq!(texts("a\r\né\n"), ["a", "é"]);
        assert_eq!(texts("a\n\n"), ["a", ""]);
        assert_eq!(texts("a"), ["a"]);
        assert_eq!(texts(""), [""]);
        assert_eq!(lines("a\nb")[1].new, Some(2));
    }

    #[test]
    fn a_comment_reaches_the_next_blocks() {
        let text = format!("/* open\n{}", "still\n".repeat(BLOCK * 2));
        let starts = starts("rs", &lines(&text));
        assert_eq!(starts.len(), 3);
        assert_eq!(starts[0], Highlighter::new("rs"));
        assert!(starts[1] != starts[0] && starts[1] == starts[2]);
    }
}

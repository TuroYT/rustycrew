//! What the user wrote: text, files and review comments. Styles: `styles/thread.css`.

use super::chat::Chat;
use super::code::CodeBlock;
use super::copy::CopyButton;
use super::images::{Picture, Pictures};
use super::markdown::Linked;
use super::turn::ask_revert;
use crate::clock::Timestamp;
use crate::composer::files::format_size;
use crate::net::content::save;
use crate::panel::FileIcon;
use crate::state::thread::Row;
use crate::ui::float::on_resize;
use crate::ui::{Button, Glyph, Icon, Kind, Size, Spinner};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::{
    Attachment, ItemBody, MessageState, OriginKind, ReviewComment, TurnId, TurnStatus,
};
use std::sync::Arc;
use wasm_bindgen::JsCast;

/// A message this tall is folded, to that height: see `.said-body.folded`.
const TALL: i32 = 352;
pub const FOLDED: i32 = 176;
/// Characters and lines of a message that is the heading of its turn from end to end.
const HEADING: (usize, usize) = (240, 4);
/// Files shown before asking, when there are more than one over it.
const FILES: usize = 3;
/// Lines of a file shown with a comment.
const EXCERPT: usize = 12;

/// `src/a.rs:3` or `src/a.rs:3-9`.
pub fn lines_of(comment: &ReviewComment) -> String {
    let (path, start, end) = (&comment.path, comment.start_line, comment.end_line);
    if end > start {
        format!("{path}:{start}-{end}")
    } else {
        format!("{path}:{start}")
    }
}

/// A message of the user, in the conversation.
#[component]
pub fn Said(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let at = row.created_at;
    let key = StoredValue::new(row.id.to_string());
    let turn = StoredValue::new(row.turn_id.clone());
    move || {
        let ItemBody::User {
            text,
            attachments,
            comments,
            state,
            fresh,
        } = body.get()
        else {
            return None;
        };
        let (images, files): (Vec<_>, Vec<_>) =
            attachments.into_iter().partition(Attachment::is_image);
        let pictures: Vec<Picture> = images
            .into_iter()
            .map(|file| Picture {
                url: chat.app.net.picture(&file.id),
                name: file.name,
            })
            .collect();
        let has_text = !text.trim().is_empty();
        let has_words = has_text || !comments.is_empty();
        let (heading, rest) = heading(&text);
        let (heading, rest) = (heading.to_owned(), rest.to_owned());
        let copied = StoredValue::new(text);
        let touched = RwSignal::new(false);
        let source = if state.is_steer() {
            None
        } else {
            source(chat, turn)
        };
        Some(view! {
            <article class="said" class:touched=touched aria-label="You">
                {steer(state)}
                {source.is_some().then(|| view! { <p class="said-by">"Sent by RustyCrew"</p> })}
                {fresh.then(|| view! {
                    <p class="said-by" data-tip="The agent does not see the messages above">"Fresh session"</p>
                })}
                {(!pictures.is_empty()).then(|| view! { <Pictures pictures/> })}
                {(!files.is_empty()).then(|| view! { <Files files/> })}
                {has_words.then(|| view! {
                    <div class="said-words" on:click=move |event| if is_plain_touch(&event) {
                        touched.update(|touched| *touched = !*touched);
                    }>
                        <Folded key=key.get_value() source>
                            {(!heading.is_empty()).then(|| view! {
                                <h2 class="said-heading"><Lite text=heading/></h2>
                            })}
                            {(!rest.is_empty()).then(|| view! { <Lite text=rest/> })}
                            <Comments comments/>
                        </Folded>
                    </div>
                })}
                <footer class="said-actions">
                    <Timestamp at/>
                    {(state == MessageState::Sent).then(|| turn.get_value()).flatten().map(|turn| view! {
                        <EditFromHere turn/>
                    })}
                    {has_text.then(|| view! {
                        <CopyButton label="Copy message" text=move || copied.get_value()/>
                    })}
                </footer>
            </article>
        })
    }
}

/// Not on something in the message that has its own answer, nor the end of a selection.
fn is_plain_touch(event: &web_sys::MouseEvent) -> bool {
    let target = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok());
    let answers = target.is_none_or(|target| matches!(target.closest("a, button"), Ok(Some(_))));
    let selected = window()
        .get_selection()
        .ok()
        .flatten()
        .is_some_and(|selection| !selection.is_collapsed());
    !answers && !selected
}

/// The first paragraph of a message when it is short enough to head the turn, then the rest.
/// A quote or a block of code is no heading.
fn heading(text: &str) -> (&str, &str) {
    let text = text.trim_start_matches(['\n', '\r']);
    let end = [text.find("\n\n"), text.find("\n```")]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(text.len());
    let (first, rest) = text.split_at(end);
    let is_heading = !first.starts_with("```")
        && !first.starts_with('>')
        && first.chars().count() <= HEADING.0
        && first.lines().count() <= HEADING.1;
    if is_heading {
        (first, rest.trim_start_matches('\n').trim_end())
    } else {
        ("", text.trim_end())
    }
}

/// Who wrote the first message of a thread that the user did not start by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Agent,
    Automation,
}

fn source(chat: Chat, turn: StoredValue<Option<TurnId>>) -> Option<Source> {
    let kind = chat
        .thread
        .with_untracked(|thread| thread.as_ref()?.origin.as_ref().map(|origin| origin.kind))?;
    let first = chat.turns.with_untracked(|turns| {
        let turn = turns
            .iter()
            .find(|known| turn.with_value(|turn| turn.as_ref() == Some(&known.id)));
        turn.is_some_and(|turn| turn.ordinal <= 1)
    });
    match kind {
        OriginKind::Delegate if first => Some(Source::Agent),
        OriginKind::Schedule if first => Some(Source::Automation),
        _ => None,
    }
}

/// How a message sent while the agent worked fared.
fn steer(state: MessageState) -> Option<impl IntoView> {
    let (text, tip) = match state {
        MessageState::Sent => return None,
        MessageState::Read => ("Steer", "Steered the active turn"),
        MessageState::Pending => (
            "Steer · waiting to be read",
            "Waiting for the agent to read this. It reads steers between steps, after a running command finishes.",
        ),
        MessageState::Cancelled => (
            "Steer · Cancelled",
            "The turn ended before the agent read this",
        ),
    };
    Some(view! {
        <p class="steer" data-tip=tip><Glyph icon=Icon::CornerUpRight/>{text}</p>
    })
}

#[component]
fn EditFromHere(turn: TurnId) -> impl IntoView {
    let chat = Chat::expect();
    let turn = StoredValue::new(turn);
    let busy = Memo::new(move |_| {
        let running = chat
            .turns
            .with(|turns| turns.iter().any(|turn| turn.status == TurnStatus::Running));
        running || chat.rewinding.get() || chat.status().is_busy()
    });
    view! {
        <Show when=move || chat.can_act()>
            <Button
                kind=Kind::GhostMuted size=Size::Xs icon=Icon::Pencil disabled=busy
                on:click=move |_| ask_revert(chat, turn.get_value())
            >
                "Edit from here"
            </Button>
        </Show>
    }
}

/// The content of a message: cut when it is tall, or behind one line when a program wrote it.
#[component]
fn Folded(key: String, source: Option<Source>, children: Children) -> impl IntoView {
    let chat = Chat::expect();
    let content = NodeRef::<html::Div>::new();
    let tall = RwSignal::new(false);
    on_resize(content, move || {
        if let Some(content) = content.try_get_untracked().flatten() {
            let now = content.offset_height() >= TALL;
            if tall.try_get_untracked().is_some_and(|before| before != now) {
                tall.set(now);
            }
        }
    });
    let opened = chat.fold(&format!("said {key}"), false);
    let shown = chat.fold(&format!("source {key}"), source.is_none());
    let cut = Memo::new(move |_| tall.get() && !opened.open.get());
    let head = source.map(|source| {
        let (icon, label) = match source {
            Source::Agent => (Icon::MessagesSquare, "Another thread"),
            Source::Automation => (Icon::CalendarClock, "Automation"),
        };
        view! {
            <button
                type="button" class="said-source"
                aria-expanded=move || shown.expanded() on:click=move |_| shown.toggle()
            >
                <Glyph icon/><span>{label}</span>
                <span class="chevron" class:open=move || shown.open.get()><Glyph icon=Icon::ChevronDown/></span>
            </button>
        }
    });
    view! {
        {head}
        <div class="said-body" class:folded=cut hidden=move || !shown.open.get()>
            <div node_ref=content>{children()}</div>
        </div>
        <Show when=move || tall.get() && shown.open.get()>
            <Button
                kind=Kind::GhostMuted size=Size::Xs
                attr:aria-expanded=move || opened.expanded()
                on:click=move |_| opened.toggle()
            >
                {move || if opened.open.get() { "Show less" } else { "Show full message" }}
            </Button>
        </Show>
    }
}

/// A part of a message. What the user typed is shown as typed: only code and addresses
/// stand out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece<'a> {
    Text(&'a str),
    Code(&'a str),
    Block { language: &'a str, text: &'a str },
}

fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some((before, language, inside, after)) = next_fence(rest) {
        spans(before.trim_end_matches('\n'), &mut out);
        out.push(Piece::Block {
            language,
            text: inside,
        });
        rest = after;
    }
    spans(rest.trim_end(), &mut out);
    out
}

/// The text before a fence, its language, its content, and what follows it.
fn next_fence(text: &str) -> Option<(&str, &str, &str, &str)> {
    let start = if text.starts_with("```") {
        0
    } else {
        text.find("\n```")? + 1
    };
    let (language, inside) = text[start + 3..].split_once('\n')?;
    let (content, after) = if let Some(after) = inside.strip_prefix("```") {
        ("", after)
    } else {
        let end = inside.find("\n```")?;
        (&inside[..end], &inside[end + 4..])
    };
    let after = after.strip_prefix('\n').unwrap_or(after);
    Some((&text[..start], language.trim(), content, after))
}

/// Text with `code` in it. A mark without its pair is text.
fn spans<'a>(text: &'a str, out: &mut Vec<Piece<'a>>) {
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let inside = &rest[start + 1..];
        let end = inside
            .find(['`', '\n'])
            .filter(|end| *end > 0 && inside[*end..].starts_with('`'));
        let Some(end) = end else {
            let (before, after) = rest.split_at(start + 1);
            // Runs of marks are read one by one.
            if after.is_empty() {
                break;
            }
            push_text(before, out);
            rest = after;
            continue;
        };
        push_text(&rest[..start], out);
        out.push(Piece::Code(&inside[..end]));
        rest = &inside[end + 1..];
    }
    push_text(rest, out);
}

fn push_text<'a>(text: &'a str, out: &mut Vec<Piece<'a>>) {
    if !text.is_empty() {
        out.push(Piece::Text(text));
    }
}

#[component]
pub fn Lite(text: String) -> impl IntoView {
    let shown = pieces(&text)
        .into_iter()
        .map(|piece| match piece {
            Piece::Text(text) => view! { <Linked text=text.to_owned()/> }.into_any(),
            Piece::Code(code) => view! { <code>{code.to_owned()}</code> }.into_any(),
            Piece::Block { language, text } => {
                view! { <CodeBlock language=language.to_owned() text=text.to_owned()/> }.into_any()
            }
        })
        .collect_view();
    view! { <div class="said-text" dir="auto">{shown}</div> }
}

/// The comments on lines that came with a message.
#[component]
fn Comments(comments: Vec<ReviewComment>) -> impl IntoView {
    let chat = Chat::expect();
    comments
        .into_iter()
        .map(|comment| {
            let place = lines_of(&comment);
            let (path, start) = (comment.path.clone(), comment.start_line);
            let open = move |_| chat.open_file(&path, Some(start));
            let lines = (start..)
                .zip(comment.excerpt.lines().take(EXCERPT))
                .map(|(number, line)| {
                    view! { <span class="line-number">{number}</span><code>{line.to_owned()}</code> }
                })
                .collect_view();
            view! {
                <blockquote class="remark">
                    {if untrack(|| chat.app.shell.full_access()) {
                        view! {
                            <button type="button" class="remark-place" on:click=open>
                                <FileIcon path=&comment.path/>{place}
                            </button>
                        }.into_any()
                    } else {
                        view! { <span class="remark-place">{place}</span> }.into_any()
                    }}
                    {(!comment.excerpt.is_empty()).then(|| view! { <div class="remark-lines" dir="ltr">{lines}</div> })}
                    <p dir="auto">{comment.text}</p>
                </blockquote>
            }
        })
        .collect_view()
}

/// `PDF` for `report.pdf`.
fn extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((before, end)) if !before.is_empty() && (1..=5).contains(&end.chars().count()) => {
            end.to_uppercase()
        }
        _ => "FILE".to_owned(),
    }
}

#[component]
fn Files(files: Vec<Attachment>) -> impl IntoView {
    // One more file is shown rather than announced.
    let hidden = if files.len() > FILES + 1 {
        files.len() - FILES
    } else {
        0
    };
    let all = RwSignal::new(hidden == 0);
    let files = StoredValue::new(files);
    let shown = move || {
        let count = if all.get() { usize::MAX } else { FILES };
        files.with_value(|files| {
            files
                .iter()
                .take(count)
                .map(|file| view! { <li><FileCard file=file.clone()/></li> })
                .collect_view()
        })
    };
    view! {
        <ul class="file-cards">{shown}</ul>
        <Show when=move || !all.get()>
            <Button kind=Kind::GhostMuted size=Size::Xs on:click=move |_| all.set(true)>
                {format!("Show {hidden} more")}
            </Button>
        </Show>
    }
}

/// A file that is saved when it is pressed.
#[component]
fn FileCard(file: Attachment) -> impl IntoView {
    let app = Chat::expect().app;
    let busy = RwSignal::new(false);
    let name = file.name.clone();
    let about = format!("{} · {}", extension(&name), format_size(file.size));
    view! {
        <button
            type="button" class="file-card" aria-label=format!("Download {name}, {about}")
            aria-busy=move || busy.get().to_string()
            on:click=move |_| save(app, file.clone(), busy)
        >
            <span class="file-card-icon"><FileIcon path=&name/></span>
            <span class="file-card-text">
                <span class="truncate">{name.clone()}</span>
                <small>{about.clone()}</small>
            </span>
            {move || if busy.get() {
                view! { <Spinner label="Downloading"/> }.into_any()
            } else {
                view! { <Glyph icon=Icon::Download/> }.into_any()
            }}
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_name_their_lines() {
        let mut comment = ReviewComment {
            path: "src/é.rs".into(),
            start_line: 3,
            end_line: 3,
            excerpt: String::new(),
            text: String::new(),
        };
        assert_eq!(lines_of(&comment), "src/é.rs:3");
        comment.end_line = 9;
        assert_eq!(lines_of(&comment), "src/é.rs:3-9");
    }

    #[test]
    fn the_first_words_head_the_turn() {
        assert_eq!(heading(""), ("", ""));
        assert_eq!(heading("\nFix é.\n"), ("Fix é.\n", ""));
        assert_eq!(heading("Fix:\n- a\n- b"), ("Fix:\n- a\n- b", ""));
        assert_eq!(heading("Fix\n\n\nWhy\n\nso\n"), ("Fix", "Why\n\nso"));
        assert_eq!(
            heading("Fix\n```\na\n\nb\n```"),
            ("Fix", "```\na\n\nb\n```")
        );
        for body in ["```\na\n```", "> a\n\nb", "a\nb\nc\nd\ne"] {
            assert_eq!(heading(body), ("", body));
        }
        assert_eq!(heading("a\nb\nc\nd"), ("a\nb\nc\nd", ""));
        let longest = "é".repeat(HEADING.0);
        assert_eq!(heading(&longest), (longest.as_str(), ""));
        let longer = "é".repeat(HEADING.0 + 1);
        assert_eq!(heading(&longer), ("", longer.as_str()));
    }

    #[test]
    fn only_code_stands_out() {
        use Piece::*;
        for (text, expected) in [
            ("", vec![]),
            ("# é\n- *a*", vec![Text("# é\n- *a*")]),
            ("a `é` b", vec![Text("a "), Code("é"), Text(" b")]),
            ("a ` b", vec![Text("a `"), Text(" b")]),
            ("`a\nb`", vec![Text("`"), Text("a\nb`")]),
            (
                "x\n```rs\nfn é\n\ny\n```\nz",
                vec![
                    Text("x"),
                    Block {
                        language: "rs",
                        text: "fn é\n\ny",
                    },
                    Text("z"),
                ],
            ),
            (
                "```\n```",
                vec![Block {
                    language: "",
                    text: "",
                }],
            ),
        ] {
            assert_eq!(pieces(text), expected, "{text}");
        }
        // An unfinished fence is text.
        let text: String = pieces("```rs\nfn")
            .into_iter()
            .map(|piece| match piece {
                Text(text) => text,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(text, "```rs\nfn");
    }

    #[test]
    fn files_show_their_type() {
        assert_eq!(extension("a.b.pdf"), "PDF");
        assert_eq!(extension(".env"), "FILE");
        assert_eq!(extension("Makefile"), "FILE");
        assert_eq!(extension("a.é"), "É");
        assert_eq!(extension("a.averylongend"), "FILE");
        assert_eq!(extension("a."), "FILE");
    }
}

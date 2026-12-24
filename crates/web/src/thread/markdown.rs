//! Markdown to elements. Styles: `styles/thread.css`.
//!
//! The text of an agent is never handed to the browser as HTML: it is parsed into data
//! ([`ast`]), and each piece becomes an element here.

pub mod ast;
pub mod links;
mod split;

use super::code::CodeBlock;
use crate::app::use_app;
use crate::panel::Surface;
use ast::{Align, Block, Inline, ListItem, References, parse, plain};
use leptos::prelude::*;
use links::{FileRef, Piece, file_ref, pieces, safe_url};
use rustycrew_proto::ThreadId;
use split::Splitter;
use std::sync::Arc;

/// Agent prose. Paths such as `src/a.rs:12` open the Files tab of the thread on screen.
#[component]
pub fn Markdown(
    /// The source. Grows while the agent writes.
    #[prop(into)]
    text: Signal<String>,
    /// More text is coming, so the last block may be incomplete.
    #[prop(into)]
    streaming: Signal<bool>,
) -> impl IntoView {
    let place = Place::find();
    let splitter = StoredValue::new(Splitter::default());
    let slots = RwSignal::new(Vec::<Slot>::new());
    let references = RwSignal::new(Arc::new(References::new()));
    let refresh = move |growing: bool| {
        text.with(|text| {
            splitter.try_update_value(|splitter| {
                splitter.update(text, growing);
                slots.maybe_update(|slots| fill(slots, splitter.blocks()));
                if references.with_untracked(|known| **known != *splitter.references()) {
                    references.set(Arc::new(splitter.references().clone()));
                }
                if !growing {
                    splitter.close();
                }
            });
        });
    };
    // Now, so that the text has its height from the first layout on.
    untrack(|| refresh(streaming.get()));
    Effect::new(move |first: Option<()>| {
        let growing = streaming.get();
        if first.is_some() || growing {
            refresh(growing);
        } else {
            text.track();
        }
    });
    view! {
        <div class="prose" dir="auto" aria-busy=move || streaming.get().then_some("true")>
            <For each=move || slots.get() key=|slot| slot.at let:slot>
                <TopBlock source=slot.source references place/>
            </For>
        </div>
    }
}

/// Plain text whose addresses and paths can be followed.
#[component]
pub fn Linked(#[prop(into)] text: String) -> impl IntoView {
    text_view(&text, Place::find())
}

/// One top-level block on screen.
#[derive(Clone)]
struct Slot {
    at: usize,
    source: ArcRwSignal<String>,
}

/// Writes the blocks into their slots. Returns whether slots came or went.
fn fill<'a>(slots: &mut Vec<Slot>, blocks: impl ExactSizeIterator<Item = &'a str>) -> bool {
    let changed = slots.len() != blocks.len();
    slots.truncate(blocks.len());
    for (at, block) in blocks.enumerate() {
        match slots.get(at) {
            Some(slot) => {
                if slot.source.with_untracked(|source| source != block) {
                    slot.source.set(block.to_owned());
                }
            }
            None => slots.push(Slot {
                at,
                source: ArcRwSignal::new(block.to_owned()),
            }),
        }
    }
    changed
}

/// Where the paths of the text are.
#[derive(Clone, Copy)]
struct Place {
    /// `None` when files cannot be opened from here.
    thread: StoredValue<Option<(ThreadId, String)>>,
}

impl Place {
    fn find() -> Self {
        let app = use_app();
        let thread = untrack(|| {
            app.current_thread()
                .filter(|_| app.shell.full_access())
                .map(|thread| (thread.id, thread.workspace.path))
        });
        Self {
            thread: StoredValue::new(thread),
        }
    }

    fn with_root<T>(self, read: impl FnOnce(&str) -> T) -> Option<T> {
        self.thread
            .with_value(|thread| thread.as_ref().map(|(_, root)| read(root)))
    }
}

/// The language and text of a block that is a fence, however unfinished.
fn fenced(source: &str) -> Option<(String, String)> {
    let start = source.trim_start_matches(' ');
    if !start.starts_with("```") && !start.starts_with("~~~") {
        return None;
    }
    match parse(source, &References::new()).pop()? {
        Block::Code { language, text } => Some((language, text)),
        _ => None,
    }
}

#[component]
fn TopBlock(
    source: ArcRwSignal<String>,
    references: RwSignal<Arc<References>>,
    place: Place,
) -> impl IntoView {
    let source = RwSignal::from(source);
    let fence = Memo::new(move |_| source.with(|source| fenced(source)));
    // Apart from the text, which is what grows.
    let language = Memo::new(move |_| {
        fence.with(|fence| fence.as_ref().map(|(language, _)| language.clone()))
    });
    move || match language.get() {
        Some(language) => {
            let text = Signal::derive(move || {
                fence.with(|fence| {
                    fence
                        .as_ref()
                        .map(|(_, text)| text.clone())
                        .unwrap_or_default()
                })
            });
            view! { <CodeBlock language text/> }.into_any()
        }
        None => {
            let blocks = source.with(|source| references.with(|known| parse(source, known)));
            blocks_view(blocks, place)
        }
    }
}

fn blocks_view(blocks: Vec<Block>, place: Place) -> AnyView {
    blocks
        .into_iter()
        .map(|block| block_view(block, place))
        .collect_view()
        .into_any()
}

fn block_view(block: Block, place: Place) -> AnyView {
    match block {
        Block::Paragraph(children) => view! { <p>{inlines(children, place)}</p> }.into_any(),
        Block::Tight(children) => inlines(children, place),
        Block::Heading { level, children } => {
            let children = inlines(children, place);
            // The page has its title already.
            match level {
                1 => view! { <h2>{children}</h2> }.into_any(),
                2 => view! { <h3>{children}</h3> }.into_any(),
                _ => view! { <h4>{children}</h4> }.into_any(),
            }
        }
        Block::Quote(blocks) => {
            view! { <blockquote>{blocks_view(blocks, place)}</blockquote> }.into_any()
        }
        Block::List { start, items } => {
            let items = items
                .into_iter()
                .map(|item| item_view(item, place))
                .collect_view();
            match start {
                Some(start) => view! { <ol start=start.to_string()>{items}</ol> }.into_any(),
                None => view! { <ul>{items}</ul> }.into_any(),
            }
        }
        Block::Code { language, text } => view! { <CodeBlock language text=text/> }.into_any(),
        Block::Table { aligns, head, rows } => {
            let class = move |at: usize| match aligns.get(at) {
                Some(Align::Center) => "center",
                Some(Align::End) => "end",
                _ => "",
            };
            let head = (0..)
                .zip(head)
                .map(|(at, cell)| view! { <th class=class(at)>{inlines(cell, place)}</th> })
                .collect_view();
            let rows = rows
                .into_iter()
                .map(|row| {
                    let cells = (0..)
                        .zip(row)
                        .map(|(at, cell)| view! { <td class=class(at)>{inlines(cell, place)}</td> })
                        .collect_view();
                    view! { <tr>{cells}</tr> }
                })
                .collect_view();
            view! {
                <div class="table" tabindex="0">
                    <table><thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table>
                </div>
            }
            .into_any()
        }
        Block::Html(source) => view! { <p class="html">{source}</p> }.into_any(),
        Block::Rule => view! { <hr/> }.into_any(),
    }
}

fn item_view(item: ListItem, place: Place) -> AnyView {
    let children = blocks_view(item.blocks, place);
    match item.done {
        Some(done) => view! {
            <li class="task">
                <input type="checkbox" checked=done disabled=true aria-label=if done { "Done" } else { "To do" }/>
                <div>{children}</div>
            </li>
        }
        .into_any(),
        None => view! { <li>{children}</li> }.into_any(),
    }
}

fn inlines(children: Vec<Inline>, place: Place) -> AnyView {
    children
        .into_iter()
        .map(|inline| inline_view(inline, place))
        .collect_view()
        .into_any()
}

fn inline_view(inline: Inline, place: Place) -> AnyView {
    match inline {
        Inline::Text(text) => text_view(&text, place),
        Inline::Code(code) => match place.with_root(|root| file_ref(&code, root)).flatten() {
            Some(file) => file_link(view! { <code>{code}</code> }.into_any(), file, place),
            None => view! { <code>{code}</code> }.into_any(),
        },
        Inline::Emphasis(children) => view! { <em>{inlines(children, place)}</em> }.into_any(),
        Inline::Strong(children) => {
            view! { <strong>{inlines(children, place)}</strong> }.into_any()
        }
        Inline::Strike(children) => view! { <s>{inlines(children, place)}</s> }.into_any(),
        Inline::Link { url, children } => link_view(&url, children, place),
        Inline::Image { url, children } => {
            let children = if children.is_empty() {
                vec![Inline::Text("image".into())]
            } else {
                children
            };
            link_view(&url, children, place)
        }
        Inline::Break => view! { <br/> }.into_any(),
    }
}

fn text_view(text: &str, place: Place) -> AnyView {
    let found = place
        .with_root(|root| pieces(text, root))
        .unwrap_or_else(|| pieces(text, ""));
    found
        .into_iter()
        .map(|piece| match piece {
            Piece::Text(text) => text.to_owned().into_any(),
            Piece::Url(url) => web_link(url.to_owned().into_any(), url.to_owned()),
            Piece::File(shown, file) => file_link(shown.to_owned().into_any(), file, place),
        })
        .collect_view()
        .into_any()
}

/// A link to the web, to a file, or its text alone when it is neither.
fn link_view(url: &str, children: Vec<Inline>, place: Place) -> AnyView {
    if let Some(url) = safe_url(url) {
        // The text may be a link of its own, which cannot nest.
        return web_link(plain(&children).into_any(), url);
    }
    let path = crate::router::decode(url.strip_prefix("file://").unwrap_or(url));
    match place.with_root(|root| file_ref(&path, root)).flatten() {
        Some(file) => file_link(plain(&children).into_any(), file, place),
        None => inlines(children, place),
    }
}

/// Opens elsewhere, without telling the site where it was opened from.
pub fn web_link(children: AnyView, url: String) -> AnyView {
    let tip = url.clone();
    view! { <a href=url target="_blank" rel="noopener noreferrer" data-tip=tip>{children}</a> }
        .into_any()
}

fn file_link(children: AnyView, file: FileRef, place: Place) -> AnyView {
    let app = use_app();
    if place.thread.with_value(Option::is_none) {
        return children;
    }
    let open = move |_| {
        crate::panel::open(
            app,
            Surface::File {
                path: file.path.clone(),
                line: file.line,
            },
        )
    };
    view! {
        <button type="button" class="file-link" data-tip="Open in Files" on:click=open>
            {children}
        </button>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_change_only_where_the_text_did() {
        let mut slots = Vec::new();
        assert!(fill(&mut slots, ["a", "b"].into_iter()));
        let first = slots[0].source.clone();
        assert!(!fill(&mut slots, ["a", "bé"].into_iter()));
        assert_eq!(slots[1].source.get_untracked(), "bé");
        assert!(fill(&mut slots, ["a"].into_iter()));
        first.set("seen".into());
        assert_eq!(slots[0].source.get_untracked(), "seen");
        assert!(fill(&mut slots, [].into_iter()));
    }

    #[test]
    fn unfinished_fences_are_code_already() {
        assert_eq!(fenced("```rs\nfn é"), Some(("rs".into(), "fn é".into())));
        assert_eq!(fenced("  ~~~"), Some((String::new(), String::new())));
        assert_eq!(fenced("```a` b"), None);
        assert_eq!(fenced("a ```"), None);
        assert_eq!(fenced(""), None);
    }
}

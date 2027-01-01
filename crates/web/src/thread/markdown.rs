//! Markdown to elements. Styles: `styles/prose.css`.
//!
//! The text of an agent is never handed to the browser as HTML: it is parsed into data
//! ([`ast`]), and each piece becomes an element here.

pub mod ast;
mod chip;
mod embed;
pub mod files;
pub mod links;
mod split;
mod table;

use super::code::CodeBlock;
use crate::app::use_app;
use crate::ui::{Glyph, Icon};
use ast::{Block, Inline, ListItem, References, Tone, notes, parse, plain};
use chip::file_chip;
use files::Found;
use leptos::prelude::*;
use links::{FileRef, Piece, file_ref, pieces, safe_url};
use rustycrew_i18n::{common, t};
use rustycrew_proto::ThreadId;
use split::Splitter;
use std::sync::Arc;
use table::table_view;

/// Agent prose. Paths such as `src/a.rs:12` open the Files tab of the thread on screen.
#[component]
pub fn Markdown(
    /// The source. Grows while the agent writes.
    #[prop(into)]
    text: Signal<String>,
    /// More text is coming, so the last block may be incomplete.
    #[prop(into)]
    streaming: Signal<bool>,
    /// Pictures, videos and sounds of the workspace that the text names are shown in it.
    /// Without it, only the pictures it inserts as `![text](path)` are.
    #[prop(optional)]
    media: bool,
) -> impl IntoView {
    let place = Place::find(media);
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
    // What comes from now on appears softly.
    let known = slots.with_untracked(Vec::len);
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
                <div class="prose-block" class:fresh={slot.at >= known}>
                    <TopBlock
                        source=slot.source
                        references
                        place
                        // A player would start over with every token.
                        growing=Memo::new(move |_| {
                            streaming.get() && slots.with(|slots| slots.len() == slot.at + 1)
                        })
                    />
                </div>
            </For>
        </div>
    }
}

/// What the reader sees of a message, without its marks.
pub fn words(source: &str) -> String {
    let mut splitter = Splitter::default();
    splitter.update(source, false);
    let blocks: Vec<Block> = splitter
        .blocks()
        .flat_map(|block| parse(block, splitter.references()))
        .collect();
    ast::words(&blocks)
}

/// Plain text whose addresses and paths can be followed.
#[component]
pub fn Linked(#[prop(into)] text: String) -> impl IntoView {
    text_view(&text, Place::find(false))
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
    /// See [`Markdown`].
    media: bool,
    /// Still being written: nothing is loaded yet.
    growing: bool,
}

impl Place {
    fn find(media: bool) -> Self {
        let app = use_app();
        let thread = untrack(|| {
            app.current_thread()
                .filter(|_| app.shell.full_access())
                .map(|thread| (thread.id, thread.workspace.path))
        });
        Self {
            thread: StoredValue::new(thread),
            media,
            growing: false,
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
    /// Still being written.
    growing: Memo<bool>,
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
            let growing = growing.get();
            let place = Place { growing, ..place };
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
        Block::Paragraph(children) => match embed::alone(&children, place) {
            Some(shown) => shown,
            None => view! { <p>{inlines(children, place)}</p> }.into_any(),
        },
        Block::Tight(children) => {
            embed::alone(&children, place).unwrap_or_else(|| inlines(children, place))
        }
        Block::Heading { level, children } => {
            let children = inlines(children, place);
            // The page has its title already.
            match level {
                1 => view! { <h3>{children}</h3> }.into_any(),
                2 => view! { <h4>{children}</h4> }.into_any(),
                3 => view! { <h5>{children}</h5> }.into_any(),
                _ => view! { <h6>{children}</h6> }.into_any(),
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
        Block::Table(table) => table_view(table, |cell| inlines(cell, place)),
        Block::Alert { tone, blocks } => {
            let (class, icon, mark, label) = alert(tone);
            view! {
                <div class=format!("alert {class}")>
                    <p class="alert-label" data-mark=mark><Glyph icon/>{label}</p>
                    {blocks_view(blocks, place)}
                </div>
            }
            .into_any()
        }
        Block::Details { summary, blocks } => view! {
            <details>
                <summary><Glyph icon=Icon::ChevronRight/><span>{inlines(summary, place)}</span></summary>
                <div class="details-body">{blocks_view(blocks, place)}</div>
            </details>
        }
        .into_any(),
        Block::Footnote { label, blocks } => view! {
            <div class="footnote"><sup>{label}</sup><div>{blocks_view(blocks, place)}</div></div>
        }
        .into_any(),
        Block::Html(source) => view! { <p class="html">{source}</p> }.into_any(),
        Block::Rule => view! { <hr/> }.into_any(),
    }
}

/// The class, the icon, the mark it is written with and its name.
fn alert(tone: Tone) -> (&'static str, Icon, &'static str, &'static str) {
    match tone {
        Tone::Note => (
            "alert-note",
            Icon::Info,
            "Note", // not translated
            t!("Note", "Remarque"),
        ),
        Tone::Tip => (
            "alert-tip",
            Icon::Lightbulb,
            "Tip", // not translated
            t!("Tip", "Conseil"),
        ),
        Tone::Important => (
            "alert-important",
            Icon::MessageSquareText,
            "Important", // not translated
            t!("Important", "Important"),
        ),
        Tone::Warning => (
            "alert-warning",
            Icon::TriangleAlert,
            "Warning", // not translated
            t!("Warning", "Attention"),
        ),
        Tone::Caution => (
            "alert-caution",
            Icon::OctagonX,
            "Caution", // not translated
            t!("Caution", "Prudence"),
        ),
        Tone::Insight => (
            "alert-note",
            Icon::Star,
            "Insight", // not translated
            t!("Insight", "À retenir"),
        ),
    }
}

fn item_view(item: ListItem, place: Place) -> AnyView {
    let children = blocks_view(item.blocks, place);
    match item.done {
        Some(done) => view! {
            <li class="task">
                <input type="checkbox" checked=done disabled=true aria-label=if done { common::DONE.get() } else { t!("To do", "À faire") }/>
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
        Inline::Text(text) => notes(&text)
            .into_iter()
            .map(|(is_note, part)| {
                if is_note {
                    view! { <sup class="note-ref">{part.to_owned()}</sup> }.into_any()
                } else {
                    text_view(part, place)
                }
            })
            .collect_view()
            .into_any(),
        Inline::Code(code) => match place.with_root(|root| file_ref(&code, root)).flatten() {
            Some(file) => file_link(None, file, Plain::Code(code), place),
            None => code_view(code),
        },
        Inline::Emphasis(children) => view! { <em>{inlines(children, place)}</em> }.into_any(),
        Inline::Strong(children) => {
            view! { <strong>{inlines(children, place)}</strong> }.into_any()
        }
        Inline::Strike(children) => view! { <s>{inlines(children, place)}</s> }.into_any(),
        Inline::Link { url, children } => link_view(&url, children, place),
        Inline::Image { url, children } => {
            if let Some(shown) = embed::image(&url, &children, place) {
                return shown;
            }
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
            Piece::Url(url) => site_link(url.to_owned(), url.to_owned()),
            Piece::File(text, file) => file_link(None, file, Plain::Text(text.to_owned()), place),
        })
        .collect_view()
        .into_any()
}

/// A link to the web, to a file, or its text alone when it is neither.
fn link_view(url: &str, children: Vec<Inline>, place: Place) -> AnyView {
    if let Some(url) = safe_url(url) {
        // The text may be a link of its own, which cannot nest.
        let text = plain(&children);
        return site_link(text, url);
    }
    let path = crate::router::decode(url.strip_prefix("file://").unwrap_or(url));
    match place.with_root(|root| file_ref(&path, root)).flatten() {
        Some(file) => {
            let text = plain(&children);
            // A path as its own text shows as any other file.
            let named = text != path && text != url;
            file_link(named.then(|| text.clone()), file, Plain::Text(text), place)
        }
        None => inlines(children, place),
    }
}

/// Opens elsewhere, without telling the site where it was opened from.
pub fn web_link(children: AnyView, url: String) -> AnyView {
    let tip = url.clone();
    view! { <a href=url target="_blank" rel="noopener noreferrer" data-tip=tip>{children}</a> }
        .into_any()
}

/// A link to a site, which the globe tells from a file.
fn site_link(text: String, url: String) -> AnyView {
    let shown = view! { <Glyph icon=Icon::Globe/>{text} }.into_any();
    web_link(shown, url)
}

/// Inline code. Pressed twice, it is selected whole.
fn code_view(code: String) -> AnyView {
    let select = |event: web_sys::MouseEvent| {
        let node = event
            .current_target()
            .and_then(|target| wasm_bindgen::JsCast::dyn_into::<web_sys::Node>(target).ok());
        if let (Some(node), Ok(Some(selection))) = (node, window().get_selection()) {
            let _ = selection.select_all_children(&node);
        }
    };
    view! { <code on:dblclick=select>{code}</code> }.into_any()
}

/// What was written, for a file that does not exist.
enum Plain {
    Text(String),
    Code(String),
}

impl Plain {
    fn view(&self) -> AnyView {
        match self {
            Self::Text(text) => text.clone().into_any(),
            Self::Code(code) => code_view(code.clone()),
        }
    }
}

/// Without a `label`, the name of the file.
fn file_link(label: Option<String>, file: FileRef, plain: Plain, place: Place) -> AnyView {
    let Some((thread, root)) = place.thread.get_value() else {
        return plain.view();
    };
    let found = files::find(use_app(), &thread, &file.path);
    let shown = move || match found.get() {
        Found::Missing => plain.view(),
        Found::At(path) => {
            let line = file.line;
            file_chip(
                label.clone(),
                FileRef { path, line },
                thread.clone(),
                root.clone(),
            )
            .into_any()
        }
    };
    shown.into_any()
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

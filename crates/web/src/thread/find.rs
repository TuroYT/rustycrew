//! Finds words in the messages and plans of the conversation, those that are folded or not
//! loaded yet too. Styles: `styles/thread.css`.

use super::chat::{Chat, Shown, row_key};
use super::markdown::words;
use super::timeline::Window;
use crate::panel::find::{FindBar, step};
use crate::state::put;
use crate::state::thread::Row;
use crate::ui::{InlineButton, Spinner};
use leptos::prelude::*;
use rustycrew_proto::*;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use wasm_bindgen::{JsCast, JsValue};

/// More than this many places are not coloured: the arrows still go to them.
const MOST: usize = 2_000;
const ALL: &str = "found";
const CURRENT: &str = "found-current";

/// One place where the words are.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hit {
    /// Of the block of the row.
    key: String,
    row: ItemId,
    turn: Option<TurnId>,
    ordinal: i64,
    /// Which one in this row.
    nth: usize,
}

/// The same letter whatever its case, one for one.
fn fold(letter: char) -> char {
    match letter {
        '\n' => '\n',
        _ if letter.is_whitespace() => ' ',
        _ => letter.to_lowercase().next().unwrap_or(letter),
    }
}

fn needle(query: &str) -> Vec<char> {
    query.trim().chars().map(fold).collect()
}

/// Where the needle is, counted as the browser counts: in UTF-16 units.
fn places(text: &str, needle: &[char]) -> Vec<Range<u32>> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let mut offset = 0;
    let letters: Vec<(char, u32)> = text
        .chars()
        .map(|letter| {
            let at = offset;
            offset += letter.len_utf16() as u32;
            (fold(letter), at)
        })
        .collect();
    let mut at = 0;
    while at + needle.len() <= letters.len() {
        let end = at + needle.len();
        if letters[at..end].iter().map(|(letter, _)| letter).eq(needle) {
            let to = letters.get(end).map_or(offset, |(_, at)| *at);
            out.push(letters[at].1..to);
            at = end;
        } else {
            at += 1;
        }
    }
    out
}

/// Where to go first: from the row being read on, or else back up.
fn nearest(hits: &[Hit], from: i64) -> Option<&Hit> {
    hits.iter().find(|hit| hit.ordinal >= from).or(hits.last())
}

/// What a row says, as displayed.
fn said(row: &Row) -> Option<String> {
    if row.parent_id.is_some() {
        return None;
    }
    row.body.with_untracked(|body| match body {
        ItemBody::User { text, .. } => Some(text.clone()),
        ItemBody::Assistant { .. } => Some(row.text.with_untracked(|text| words(text))),
        ItemBody::Plan { markdown, .. } => Some(words(markdown)),
        _ => None,
    })
}

/// The words of the rows, read once for those that do not change any more.
#[derive(Clone, Copy, Default)]
struct Texts(StoredValue<HashMap<ItemId, Option<Arc<str>>>>);

impl Texts {
    fn of(self, row: &Row) -> Option<Arc<str>> {
        if row.body.with_untracked(ItemBody::is_open) {
            return said(row).map(Arc::from);
        }
        if let Some(known) = self.0.with_value(|known| known.get(&row.id).cloned()) {
            return known;
        }
        let text: Option<Arc<str>> = said(row).map(Arc::from);
        self.0.update_value(|known| {
            known.insert(row.id.clone(), text.clone());
        });
        text
    }

    fn hits(self, rows: &[Arc<Row>], needle: &[char]) -> Vec<Hit> {
        let of_row = |row: &Arc<Row>| {
            let count = self.of(row).map_or(0, |text| places(&text, needle).len());
            let row = row.clone();
            (0..count).map(move |nth| Hit {
                key: row_key(&row),
                row: row.id.clone(),
                turn: row.turn_id.clone(),
                ordinal: row.ordinal,
                nth,
            })
        };
        rows.iter().flat_map(of_row).collect()
    }
}

#[component]
pub fn Find() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let is_open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    // Goes up each time the shortcut is pressed.
    let asked = RwSignal::new(0_u32);
    let open = move |words: Option<String>| {
        if let Some(words) = words.or_else(|| selected(".timeline")) {
            query.set(words);
        }
        is_open.set(true);
        asked.update(|asked| *asked += 1);
    };
    app.commands.on("thread.find", move || open(None));
    // From a result of the palette.
    Effect::new(move || {
        let words = app.ui.find.with(|find| {
            let (id, words) = find.as_ref()?;
            (*id == chat.id()).then(|| words.clone())
        });
        if let Some(words) = words {
            app.ui.find.set(None);
            open(Some(words));
        }
    });
    view! {
        <Show when=move || is_open.get()>
            <Bar query asked on_close=move |()| {
                is_open.set(false);
                app.commands.run("composer.focus");
            }/>
        </Show>
    }
}

#[component]
fn Bar(
    query: RwSignal<String>,
    #[prop(into)] asked: Signal<u32>,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let chat = Chat::expect();
    let finding = chat.app.ui.finding;
    finding.set(true);
    on_cleanup(move || finding.set(false));
    let window = expect_context::<Window>();
    let rows = RwSignal::from(chat.state().rows);
    let texts = Texts::default();
    let needle = Memo::new(move |_| query.with(|query| needle(query)));
    let hits = Memo::new(move |_| {
        needle.with(|needle| match needle.is_empty() {
            true => Vec::new(),
            false => rows.with(|rows| texts.hits(rows, needle)),
        })
    });
    let current = RwSignal::new(None::<Hit>);
    let at = Memo::new(move |_| {
        current.with(|current| {
            let current = current.as_ref()?;
            hits.with(|hits| hits.iter().position(|hit| hit == current))
        })
    });
    // Whether the current place is still to be shown.
    let wanted = StoredValue::new(false);
    let go = move |hit: Option<Hit>| {
        wanted.set_value(hit.is_some());
        if let Some(hit) = &hit {
            uncover(chat, window, hit);
        }
        current.set(hit);
    };
    Effect::new(move || {
        needle.track();
        let known = current.with_untracked(|hit| hit.as_ref().map(|hit| hit.ordinal));
        let from = known.or_else(|| first_ordinal(chat, window));
        go(hits.with_untracked(|hits| nearest(hits, from.unwrap_or(i64::MAX)).cloned()));
    });
    // The first ones may come with older messages.
    Effect::new(move || {
        let found = hits.with(|hits| hits.last().cloned());
        if found.is_some() && current.with_untracked(Option::is_none) {
            go(found);
        }
    });
    Effect::new(move || {
        window.track();
        chat.drawn.track();
        hits.track();
        current.track();
        request_animation_frame(move || {
            // The bar may be gone.
            if let (Some(hits), Some(current), Some(needle)) = (
                hits.try_get_untracked(),
                current.try_get_untracked(),
                needle.try_get_untracked(),
            ) && let Some((part, within)) = colour(chat, &hits, current.as_ref(), &needle)
                && wanted.get_value()
            {
                wanted.set_value(false);
                chat.scroller.show(part, within);
            }
        });
    });
    on_cleanup(|| {
        paint(ALL, &[]);
        paint(CURRENT, &[]);
    });
    let is_searching = Signal::derive(move || needle.with(|needle| !needle.is_empty()));
    let older = Older::load(chat, is_searching);
    view! {
        <div class="thread-find">
            <FindBar
                label="Find in thread" query asked at
                count=Signal::derive(move || hits.with(Vec::len))
                on_step=move |forward| {
                    let next = hits.with_untracked(|hits| {
                        step(at.get_untracked(), hits.len(), forward).map(|at| hits[at].clone())
                    });
                    go(next);
                }
                on_close
            />
            {move || match older.get() {
                Older::Done => ().into_any(),
                Older::Coming => view! {
                    <p class="thread-find-older" role="status"><Spinner/>"Searching earlier turns…"</p>
                }.into_any(),
                Older::Failed(again) => view! {
                    <p class="thread-find-older" role="alert">
                        "Could not load the earlier turns."
                        <InlineButton on:click=move |_| again.run(())>"Retry"</InlineButton>
                    </p>
                }.into_any(),
            }}
        </div>
    }
}

/// The rows that are not loaded, while something is searched.
#[derive(Clone, Copy)]
enum Older {
    Done,
    Coming,
    Failed(Callback<()>),
}

impl Older {
    fn load(chat: Chat, is_searching: Signal<bool>) -> Signal<Self> {
        let state = chat.state();
        let rows = RwSignal::from(state.rows.clone());
        let has_older = RwSignal::from(state.has_older.clone());
        let is_loading = RwSignal::from(state.loading_older.clone());
        let failed = RwSignal::new(false);
        // The first row when a page was last asked for. The same one afterwards means that
        // nothing came.
        let first = StoredValue::new(None::<i64>);
        Effect::new(move || {
            if !is_searching.get() || !has_older.get() || is_loading.get() || failed.get() {
                return;
            }
            let now = rows.with_untracked(|rows| rows.first().map(|row| row.ordinal));
            if now.is_some() && now == first.get_value() {
                failed.set(true);
            } else {
                first.set_value(now);
                chat.app.open.load_older(&chat.state());
            }
        });
        let again = Callback::new(move |()| {
            first.set_value(None);
            failed.set(false);
        });
        Signal::derive(move || match () {
            () if !is_searching.get() || !has_older.get() => Self::Done,
            () if failed.get() => Self::Failed(again),
            () => Self::Coming,
        })
    }
}

/// The row at the top of the view.
fn first_ordinal(chat: Chat, window: Window) -> Option<i64> {
    let (first, _) = chat.scroller.span()?;
    window.all.with_untracked(|all| {
        let block = all.iter().find(|block| block.key == first)?;
        Some(block.ordinal)
    })
}

/// Has the row of a place drawn, and whole.
fn uncover(chat: Chat, window: Window, hit: &Hit) {
    let memory = chat.memory();
    for what in ["said", "source", "plan"] {
        put(&memory.fold(format!("{what} {}", hit.row)), Some(true));
    }
    if window.reveal(&hit.key) {
        return;
    }
    let folded: Vec<String> = window.all.with_untracked(|all| {
        let heads = all.iter().filter_map(|block| match &block.shown {
            Shown::Head(head) => Some(head.get_untracked()),
            _ => None,
        });
        heads
            .filter(|head| head.folds && !head.open && Some(&head.turn) == hit.turn.as_ref())
            .map(|head| head.key)
            .collect()
    });
    for key in folded {
        chat.fold_turn(&key, true);
    }
    // Once the rows of the turn are laid out.
    let key = hit.key.clone();
    request_animation_frame(move || {
        if window.all.try_get_untracked().is_some() {
            window.reveal(&key);
        }
    });
}

/// Colours the places that are drawn. Returns where the current one is, if it is.
fn colour(
    chat: Chat,
    hits: &[Hit],
    current: Option<&Hit>,
    needle: &[char],
) -> Option<(web_sys::Element, f64)> {
    let keys: HashSet<&str> = hits.iter().map(|hit| hit.key.as_str()).collect();
    let mut all = Vec::new();
    let mut place = None;
    for (key, part) in chat.scroller.parts() {
        let is_current = current.is_some_and(|hit| hit.key == key);
        if !keys.contains(key.as_str()) || (all.len() >= MOST && !is_current) {
            continue;
        }
        let mut found = ranges(&part, needle);
        if let Some(hit) = current.filter(|_| is_current)
            && !found.is_empty()
        {
            // What is displayed may hold a little less than the text.
            let range = found.swap_remove(hit.nth.min(found.len() - 1));
            place = Some((part, range));
        }
        all.append(&mut found);
    }
    paint(ALL, &all);
    let Some((part, range)) = place else {
        paint(CURRENT, &[]);
        return None;
    };
    if let Ok(node) = range.start_container()
        && let Some(details) = node
            .parent_element()
            .and_then(|at| at.closest("details").ok()?)
    {
        let _ = details.set_attribute("open", "");
    }
    let within = range.get_bounding_client_rect().top() - part.get_bounding_client_rect().top();
    paint(CURRENT, &[range]);
    Some((part, within))
}

/// Gives ranges the colours of `::highlight(name)`. Browsers without them only scroll.
fn paint(name: &str, ranges: &[web_sys::Range]) {
    let get = |of: &JsValue, name: &str| js_sys::Reflect::get(of, &name.into()).ok();
    let page: JsValue = window().into();
    let registry = get(&page, "CSS")
        .and_then(|css| get(&css, "highlights"))
        .filter(JsValue::is_object);
    let make = get(&page, "Highlight").and_then(|make| make.dyn_into::<js_sys::Function>().ok());
    let (Some(registry), Some(make)) = (registry, make) else {
        return;
    };
    // It has the methods of a map.
    let registry: js_sys::Map = registry.unchecked_into();
    if ranges.is_empty() {
        registry.delete(&name.into());
        return;
    }
    let ranges: js_sys::Array = ranges.iter().collect();
    if let Ok(highlight) = js_sys::Reflect::construct(&make, &ranges) {
        registry.set(&name.into(), &highlight);
    }
}

/// The places of the needle in what is displayed of a part.
fn ranges(part: &web_sys::Element, needle: &[char]) -> Vec<web_sys::Range> {
    let Ok(roots) = part.query_selector_all(".said-text, .prose") else {
        return Vec::new();
    };
    let mut text = Letters::default();
    for at in 0..roots.length() {
        if let Some(root) = roots.item(at) {
            text.read(&root);
        }
    }
    places(&text.text, needle)
        .into_iter()
        .filter_map(|place| text.range(place))
        .collect()
}

/// The text of a part, and the nodes it comes from.
#[derive(Default)]
struct Letters {
    text: String,
    length: u32,
    nodes: Vec<(u32, web_sys::Node)>,
}

impl Letters {
    fn read(&mut self, node: &web_sys::Node) {
        if node.node_type() == web_sys::Node::TEXT_NODE {
            let text = node.text_content().unwrap_or_default();
            self.nodes.push((self.length, node.clone()));
            self.length += text.encode_utf16().count() as u32;
            self.text.push_str(&text);
            return;
        }
        let Some(element) = node.dyn_ref::<web_sys::Element>() else {
            return;
        };
        if element.matches(SKIPPED).unwrap_or(false) {
            return;
        }
        let is_block = !element.matches(INLINE).unwrap_or(false);
        if is_block {
            self.cut();
        }
        let mut child = node.first_child();
        while let Some(node) = child {
            self.read(&node);
            child = node.next_sibling();
        }
        if is_block {
            self.cut();
        }
    }

    /// Words do not go from one paragraph to the next.
    fn cut(&mut self) {
        self.text.push('\n');
        self.length += 1;
    }

    fn range(&self, place: Range<u32>) -> Option<web_sys::Range> {
        let range = document().create_range().ok()?;
        // The last node that starts before the end holds it.
        let node = |at: u32| {
            let index = self.nodes.partition_point(|(start, _)| *start <= at);
            self.nodes.get(index.checked_sub(1)?)
        };
        let (start, from) = node(place.start)?;
        range.set_start(from, place.start - start).ok()?;
        let (start, to) = node(place.end.checked_sub(1)?)?;
        range.set_end(to, place.end - start).ok()?;
        Some(range)
    }
}

/// Controls and labels among the text.
const SKIPPED: &str = "button:not(.file-link), .code-head, .alert-label, [aria-hidden]";
const INLINE: &str = "a, b, button, code, del, em, i, mark, s, span, strong, sub, sup";

/// The words selected in an element, when they are on one line.
pub fn selected(within: &str) -> Option<String> {
    let selection = window().get_selection().ok()??;
    let node = selection.anchor_node()?;
    let element = node
        .dyn_ref::<web_sys::Element>()
        .cloned()
        .or_else(|| node.parent_element())?;
    element.closest(within).ok()??;
    let text = String::from(selection.to_string());
    let text = text.trim();
    let is_one_line = !text.is_empty() && !text.contains('\n') && text.chars().count() <= 200;
    is_one_line.then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, query: &str) -> Vec<(u32, u32)> {
        let places = places(text, &needle(query));
        places
            .iter()
            .map(|place| (place.start, place.end))
            .collect()
    }

    #[test]
    fn places_are_counted_like_the_browser() {
        assert_eq!(found("", "a"), []);
        assert_eq!(found("abc", " "), []);
        assert_eq!(found("abc", "abcd"), []);
        assert_eq!(found("abc", "ABC"), [(0, 3)]);
        assert_eq!(found("aaaaa", "aa"), [(0, 2), (2, 4)]);
        // Two units for the face, one for the accent.
        assert_eq!(found("😀é é", "É"), [(2, 3), (4, 5)]);
        assert_eq!(found("é😀", "😀"), [(1, 3)]);
        // A letter whose small form is two letters.
        assert_eq!(found("İx", "x"), [(1, 2)]);
    }

    #[test]
    fn words_stay_in_their_paragraph() {
        assert_eq!(found("a\u{a0}b", "a b"), [(0, 3)]);
        assert_eq!(found("a\nb", "a b"), []);
    }

    fn hit(ordinal: i64) -> Hit {
        Hit {
            key: String::new(),
            row: "a".into(),
            turn: None,
            ordinal,
            nth: 0,
        }
    }

    #[test]
    fn the_search_starts_where_the_reader_is() {
        let hits = [hit(2), hit(5), hit(9)];
        assert_eq!(nearest(&hits, 0), Some(&hits[0]));
        assert_eq!(nearest(&hits, 5), Some(&hits[1]));
        assert_eq!(nearest(&hits, 10), Some(&hits[2]));
        assert_eq!(nearest(&[], 3), None);
    }
}

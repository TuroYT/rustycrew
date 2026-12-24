//! What is selected in the conversation: it is copied as the agent wrote it, with its
//! marks, and can be answered to. Styles: `styles/thread.css`.

use super::chat::Chat;
use super::turn::quote;
use crate::ui::{Button, Icon, Kind, Size};
use leptos::prelude::*;
use wasm_bindgen::{JsCast, closure::Closure};

/// A piece of a page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Piece {
    /// Empty for text.
    tag: String,
    class: String,
    /// The text, the address of a link, the path of a file or the first number of a list.
    text: String,
    done: bool,
    inside: Vec<Piece>,
}

impl Piece {
    fn is(&self, class: &str) -> bool {
        self.class.split(' ').any(|known| known == class)
    }

    fn read(node: &web_sys::Node) -> Option<Self> {
        if node.node_type() == web_sys::Node::TEXT_NODE {
            return Some(Self {
                text: node.text_content()?,
                ..Self::default()
            });
        }
        let mut piece = Self::default();
        if let Some(element) = node.dyn_ref::<web_sys::Element>() {
            piece.tag = element.tag_name().to_lowercase();
            piece.class = element.get_attribute("class").unwrap_or_default();
            if piece.tag == "svg" || (piece.tag == "button" && !piece.is("file-link")) {
                return None;
            }
            let name = match piece.tag.as_str() {
                "a" => "href",
                "button" => "data-tip",
                "ol" => "start",
                _ => "",
            };
            piece.text = element.get_attribute(name).unwrap_or_default();
            piece.done = element.has_attribute("checked");
        }
        let mut child = node.first_child();
        while let Some(node) = child {
            piece.inside.extend(Self::read(&node));
            child = node.next_sibling();
        }
        Some(piece)
    }

    /// The text alone.
    fn plain(&self) -> String {
        if self.tag.is_empty() && self.inside.is_empty() {
            return self.text.clone();
        }
        self.inside.iter().map(Self::plain).collect()
    }
}

/// Collects blocks, with an empty line between them.
#[derive(Default)]
struct Blocks {
    done: Vec<String>,
    /// Words that are in no block yet.
    line: String,
}

impl Blocks {
    fn push(&mut self, block: String) {
        self.cut();
        if !block.trim().is_empty() {
            self.done.push(block);
        }
    }

    fn cut(&mut self) {
        let line = std::mem::take(&mut self.line);
        if !line.trim().is_empty() {
            self.done.push(line.trim().to_owned());
        }
    }
}

fn blocks(pieces: &[Piece]) -> Blocks {
    let mut out = Blocks::default();
    for piece in pieces {
        add(piece, &mut out);
    }
    out.cut();
    out
}

/// Markdown for what the page shows.
fn markdown(pieces: &[Piece]) -> String {
    blocks(pieces).done.join("\n\n")
}

fn add(piece: &Piece, out: &mut Blocks) {
    let inside = &piece.inside;
    match piece.tag.as_str() {
        "p" if piece.is("alert-label") => {
            // `Insight` and the others are written as they are named.
            out.push(format!("[!{}]", piece.plain().trim().to_uppercase()));
        }
        "p" => out.push(line(inside)),
        "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = usize::from(piece.tag.as_bytes()[1] - b'1');
            out.push(format!("{} {}", "#".repeat(level), line(inside).trim()));
        }
        "ul" | "ol" => out.push(list(piece)),
        // The list itself is not selected, only a part of it.
        "li" => out.push(item(piece, "- ")),
        "blockquote" => out.push(before_lines(&markdown(inside), "> ")),
        "div" if piece.is("alert") => {
            let text = blocks(inside).done.join("\n\n").replacen("]\n\n", "]\n", 1);
            out.push(before_lines(&text, "> "));
        }
        "div" if piece.is("footnote") => {
            let (label, text) = inside.split_first().unzip();
            let label = label.map(Piece::plain).unwrap_or_default();
            let text = markdown(text.unwrap_or_default());
            out.push(format!("[^{label}]: {text}"));
        }
        "hr" => out.push("---".to_owned()),
        "pre" => out.push(fence("", &piece.plain())),
        "figure" => {
            let part = |tag: &str| inside.iter().find(|inside| inside.tag == tag);
            let language = part("figcaption").map(Piece::plain).unwrap_or_default();
            match part("pre") {
                Some(code) => out.push(fence(language.trim(), &code.plain())),
                None => out.push(markdown(inside)),
            }
        }
        "table" => out.push(table(piece)),
        "div" | "article" | "section" | "details" | "summary" | "#fragment" | "thead" | "tbody"
        | "header" => {
            out.cut();
            inside.iter().for_each(|piece| add(piece, out));
            out.cut();
        }
        "footer" | "figcaption" => {}
        _ => out.line.push_str(&words(piece)),
    }
}

/// Words of one line, with their marks.
fn line(pieces: &[Piece]) -> String {
    pieces.iter().map(words).collect()
}

fn words(piece: &Piece) -> String {
    let inside = || line(&piece.inside);
    let marked = |mark: &str| {
        let inside = inside();
        match inside.trim().is_empty() {
            true => inside,
            false => format!("{mark}{inside}{mark}"),
        }
    };
    match piece.tag.as_str() {
        "" if piece.inside.is_empty() => piece.text.clone(),
        "strong" => marked("**"),
        "em" => marked("*"),
        "s" => marked("~~"),
        "code" => code(&piece.plain()),
        "br" => "\n".to_owned(),
        "input" => String::new(),
        "a" => {
            let text = inside();
            match text.trim() == piece.text {
                true => piece.text.clone(),
                false => format!("[{}]({})", text.trim(), piece.text),
            }
        }
        "button" => {
            let label = piece.plain();
            let place = label.rsplit_once(':').map(|(_, line)| line);
            let place = place.filter(|line| line.parse::<u32>().is_ok());
            code(&match place {
                Some(line) => format!("{}:{line}", piece.text),
                None => piece.text.clone(),
            })
        }
        _ => inside(),
    }
}

/// With more marks around than there are inside.
fn code(text: &str) -> String {
    let marks = "`".repeat(longest(text) + 1);
    let space = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{marks}{space}{text}{space}{marks}")
}

fn fence(language: &str, text: &str) -> String {
    let marks = "`".repeat((longest(text) + 1).max(3));
    format!(
        "{marks}{language}\n{}\n{marks}",
        text.trim_end_matches('\n')
    )
}

/// The most backquotes in a row.
fn longest(text: &str) -> usize {
    text.split(|letter| letter != '`')
        .map(str::len)
        .max()
        .unwrap_or(0)
}

fn list(piece: &Piece) -> String {
    let first: Option<u64> = (piece.tag == "ol").then(|| piece.text.parse().unwrap_or(1));
    let items = piece.inside.iter().filter(|inside| inside.tag == "li");
    let items: Vec<String> = (0..)
        .zip(items)
        .map(|(at, piece)| match first {
            Some(first) => item(piece, &format!("{}. ", first + at)),
            None => item(piece, "- "),
        })
        .collect();
    items.join("\n")
}

fn item(piece: &Piece, mark: &str) -> String {
    let checkbox = piece.inside.iter().find(|inside| inside.tag == "input");
    let task = match checkbox {
        Some(input) if input.done => "[x] ",
        Some(_) => "[ ] ",
        None => "",
    };
    // A list right under its words stays close to them.
    let text = blocks(&piece.inside).done.join("\n");
    let inside = before_lines(&text, &" ".repeat(mark.len()));
    format!("{mark}{task}{}", inside.trim_start())
}

fn table(piece: &Piece) -> String {
    fn rows<'a>(piece: &'a Piece, out: &mut Vec<&'a Piece>) {
        match piece.tag.as_str() {
            "tr" => out.push(piece),
            _ => piece.inside.iter().for_each(|inside| rows(inside, out)),
        }
    }
    let mut found = Vec::new();
    rows(piece, &mut found);
    let mut lines: Vec<String> = found
        .iter()
        .map(|row| {
            let cells = row.inside.iter();
            let cells = cells.map(|cell| line(&cell.inside).replace('|', "\\|").replace('\n', " "));
            format!("| {} |", cells.collect::<Vec<_>>().join(" | "))
        })
        .collect();
    if let Some(head) = found.first() {
        lines.insert(1, format!("|{}", " --- |".repeat(head.inside.len())));
    }
    lines.join("\n")
}

fn before_lines(text: &str, mark: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(|line| format!("{mark}{line}").trim_end().to_owned())
        .collect();
    lines.join("\n")
}

/// What is selected inside the conversation.
fn range() -> Option<web_sys::Range> {
    let selection = window().get_selection().ok()??;
    let range = selection.get_range_at(0).ok()?;
    (!range.collapsed()).then_some(range)
}

/// The element that holds the whole of a range.
fn holder(range: &web_sys::Range) -> Option<web_sys::Element> {
    let node = range.common_ancestor_container().ok()?;
    node.dyn_ref::<web_sys::Element>()
        .cloned()
        .or_else(|| node.parent_element())
}

fn source(range: &web_sys::Range) -> Option<String> {
    let copied = Piece::read(range.clone_contents().ok()?.as_ref())?;
    let text = markdown(&copied.inside);
    (!text.is_empty()).then_some(text)
}

/// For the copy event of the conversation. What is written there with marks keeps them;
/// inside a block of code or an output, the browser copies the text.
pub fn copy_source(event: &web_sys::ClipboardEvent) {
    let Some(range) = range() else {
        return;
    };
    let is_said = holder(&range).is_some_and(|holder| {
        let raw = holder.closest("pre, code, input, textarea, .line-details");
        !matches!(raw, Ok(Some(_)))
    });
    if is_said
        && let (Some(text), Some(data)) = (source(&range), event.clipboard_data())
        && data.set_data("text/plain", &text).is_ok()
    {
        event.prevent_default();
    }
}

/// Where the button goes, from the corner of the window.
type Place = (f64, f64);

/// The end of what is selected in an answer.
fn selected_answer() -> Option<Place> {
    let range = range()?;
    holder(&range)?.closest(".part-answer").ok()??;
    let end = range.get_bounding_client_rect();
    Some((end.left() + end.width() / 2.0, end.top()))
}

/// Answers to the selected words.
#[component]
pub fn ReplyToSelection() -> impl IntoView {
    let chat = Chat::expect();
    let place = RwSignal::new(None::<Place>);
    let pressed = StoredValue::new(false);
    let look = move || {
        if pressed.try_get_value() == Some(false) {
            let found = selected_answer();
            if place
                .try_get_untracked()
                .is_some_and(|known| known != found)
            {
                place.set(found);
            }
        }
    };
    // The button would be in the way while the selection grows.
    let down = window_event_listener(leptos::ev::pointerdown, move |_| pressed.set_value(true));
    let up = window_event_listener(leptos::ev::pointerup, move |_| {
        pressed.set_value(false);
        // The browser clears the selection after this event.
        request_animation_frame(look);
    });
    let changed = Closure::<dyn Fn()>::new(look);
    let _ = document()
        .add_event_listener_with_callback("selectionchange", changed.as_ref().unchecked_ref());
    let changed = StoredValue::new_local(changed);
    on_cleanup(move || {
        down.remove();
        up.remove();
        changed.try_with_value(|changed| {
            let _ = document().remove_event_listener_with_callback(
                "selectionchange",
                changed.as_ref().unchecked_ref(),
            );
        });
    });
    // It follows the words.
    Effect::new(move || {
        chat.scroller.moved.track();
        if place.with_untracked(Option::is_some) {
            look();
        }
    });
    let reply = move |_| {
        if let Some(text) = range().as_ref().and_then(source) {
            quote(chat, &text);
        }
        if let Ok(Some(selection)) = window().get_selection() {
            let _ = selection.remove_all_ranges();
        }
        place.set(None);
    };
    move || {
        place.get().filter(|_| chat.can_act()).map(|(left, top)| {
            view! {
                <div class="selection-reply" style=format!("left: {left}px; top: {top}px")>
                    <Button
                        kind=Kind::Glass size=Size::Xs icon=Icon::Reply
                        // The selection stays.
                        on:pointerdown=move |event| {
                            event.prevent_default();
                            event.stop_propagation();
                        }
                        on:click=reply
                    >
                        "Reply"
                    </Button>
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Piece {
        Piece {
            text: text.into(),
            ..Piece::default()
        }
    }

    fn of(tag: &str, inside: Vec<Piece>) -> Piece {
        Piece {
            tag: tag.into(),
            inside,
            ..Piece::default()
        }
    }

    fn classed(tag: &str, class: &str, inside: Vec<Piece>) -> Piece {
        Piece {
            class: class.into(),
            ..of(tag, inside)
        }
    }

    #[test]
    fn words_keep_their_marks() {
        let link = Piece {
            text: "https://a.b".into(),
            ..of("a", vec![text("é")])
        };
        let bare = Piece {
            text: "https://a.b".into(),
            ..of("a", vec![text("https://a.b")])
        };
        let file = Piece {
            text: "src/a.rs".into(),
            ..classed(
                "button",
                "file-link",
                vec![of("span", vec![text("a.rs:12")])],
            )
        };
        let pieces = [of(
            "p",
            vec![
                of("strong", vec![text("a")]),
                text(" "),
                of("em", vec![text(" ")]),
                of("code", vec![text("b`")]),
                text(" "),
                link,
                text(" "),
                bare,
                text(" "),
                file,
            ],
        )];
        assert_eq!(
            markdown(&pieces),
            "**a**  `` b` `` [é](https://a.b) https://a.b `src/a.rs:12`"
        );
        assert_eq!(markdown(&[]), "");
        // A part of a paragraph.
        assert_eq!(markdown(&[text("a"), of("em", vec![text("b")])]), "a*b*");
    }

    #[test]
    fn blocks_are_written_back() {
        let task = |done| {
            let input = Piece {
                done,
                ..of("input", vec![])
            };
            of("li", vec![input, of("div", vec![text("b")])])
        };
        let inner = of("ul", vec![task(true), task(false)]);
        let numbered = Piece {
            text: "9".into(),
            ..of(
                "ol",
                vec![
                    of("li", vec![text("a"), inner]),
                    of("li", vec![of("p", vec![text("c")])]),
                ],
            )
        };
        let code = of(
            "figure",
            vec![
                of("figcaption", vec![of("span", vec![text("rust")])]),
                of("pre", vec![of("code", vec![text("```\n")])]),
            ],
        );
        let alert = classed(
            "div",
            "alert alert-note",
            vec![
                classed("p", "alert-label", vec![text("Note")]),
                of("p", vec![text("d")]),
            ],
        );
        let row = |tag: &str| {
            of(
                "tr",
                vec![of(tag, vec![text("x|y")]), of(tag, vec![text("z")])],
            )
        };
        let table = of(
            "table",
            vec![of("thead", vec![row("th")]), of("tbody", vec![row("td")])],
        );
        let pieces = [
            of("h2", vec![text("T")]),
            numbered,
            code,
            alert,
            table,
            of("footer", vec![text("3 files")]),
        ];
        assert_eq!(
            markdown(&pieces),
            "# T\n\n\
             9. a\n   - [x] b\n   - [ ] b\n10. c\n\n\
             ````rust\n```\n````\n\n\
             > [!NOTE]\n> d\n\n\
             | x\\|y | z |\n| --- | --- |\n| x\\|y | z |"
        );
    }

    #[test]
    fn an_empty_table_is_nothing() {
        assert_eq!(markdown(&[of("table", vec![])]), "");
    }
}

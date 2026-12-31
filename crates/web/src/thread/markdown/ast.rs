//! Markdown as plain data, ready to become elements.

use super::table::Table;
use pulldown_cmark::{
    Alignment, BrokenLink, CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag,
};
use rustycrew_i18n::common;
use std::collections::BTreeMap;

/// Where the reference links of a text point, by lowercase label.
pub type References = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Code(String),
    Emphasis(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    Link {
        url: String,
        children: Vec<Inline>,
    },
    /// Never loaded: the page may only show images of this server.
    Image {
        url: String,
        children: Vec<Inline>,
    },
    Break,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
    /// `Some` for a task.
    pub done: Option<bool>,
    pub blocks: Vec<Block>,
}

pub type Cell = Vec<Inline>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
    Insight,
}

impl Tone {
    fn read(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "note" => Self::Note,
            "tip" => Self::Tip,
            "important" => Self::Important,
            "warning" => Self::Warning,
            "caution" => Self::Caution,
            "insight" => Self::Insight,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// Text of a list whose items are not paragraphs.
    Tight(Vec<Inline>),
    Heading {
        level: u8,
        children: Vec<Inline>,
    },
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Quote(Vec<Block>),
    /// A quote that starts with a mark such as `[!NOTE]`.
    Alert {
        tone: Tone,
        blocks: Vec<Block>,
    },
    /// A part that unfolds.
    Details {
        summary: Vec<Inline>,
        blocks: Vec<Block>,
    },
    /// What `[^label]` refers to.
    Footnote {
        label: String,
        blocks: Vec<Block>,
    },
    Code {
        language: String,
        text: String,
    },
    Table(Table),
    /// Shown as written.
    Html(String),
    Rule,
}

/// Deeper levels are flattened: a text made of ten thousand `>` must not exhaust the stack.
const DEEPEST: usize = 24;

pub fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
}

pub fn parse(source: &str, references: &References) -> Vec<Block> {
    let resolve = |link: BrokenLink| {
        let url = references.get(&link.reference.to_lowercase())?;
        Some((CowStr::from(url.clone()), CowStr::Borrowed("")))
    };
    let mut builder = Builder::default();
    for event in Parser::new_with_broken_link_callback(source, options(), Some(resolve)) {
        builder.event(event);
    }
    unfold(builder.finish(), references, 0)
}

/// The tag that opens a part that unfolds, whatever its attributes.
pub fn opens_details(html: &str) -> bool {
    tag_at_start(html, "<details")
}

fn tag_at_start(html: &str, tag: &str) -> bool {
    let html = html.trim_start();
    let after = html.as_bytes().get(tag.len());
    html.get(..tag.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(tag))
        && after.is_some_and(|byte| matches!(byte, b'>' | b' ' | b'\n' | b'\t'))
}

/// How many more `<details>` than `</details>` there are.
pub fn details_balance(html: &str) -> i32 {
    let html = html.to_ascii_lowercase();
    let count = |tag: &str| i32::try_from(html.matches(tag).count()).unwrap_or(i32::MAX);
    count("<details") - count("</details>")
}

/// Turns the blocks between the tags of a `<details>` into one.
fn unfold(blocks: Vec<Block>, references: &References, depth: usize) -> Vec<Block> {
    let is_open = |block: &Block| matches!(block, Block::Html(html) if opens_details(html));
    if depth >= DEEPEST || !blocks.iter().any(is_open) {
        return blocks;
    }
    let mut out = Vec::with_capacity(blocks.len());
    let mut blocks = blocks.into_iter();
    while let Some(block) = blocks.next() {
        let Block::Html(html) = block else {
            out.push(block);
            continue;
        };
        if !opens_details(&html) {
            out.push(Block::Html(html));
            continue;
        }
        let mut open = details_balance(&html);
        let (summary, rest) = summary(&html, references);
        let mut inside = parse(rest, references);
        while open > 0
            && let Some(block) = blocks.next()
        {
            if let Block::Html(html) = &block {
                open += details_balance(html);
                if open <= 0 {
                    inside.extend(parse(without_end(html), references));
                    break;
                }
            }
            inside.push(block);
        }
        out.push(Block::Details {
            summary,
            blocks: unfold(inside, references, depth + 1),
        });
    }
    out
}

/// The title of a `<details>`, and what follows it in the same piece of HTML.
fn summary<'a>(html: &'a str, references: &References) -> (Vec<Inline>, &'a str) {
    let html = html.trim_start();
    let body = html.find('>').map_or("", |at| &html[at + 1..]);
    let lower = body.to_ascii_lowercase();
    let found = lower.find("<summary").and_then(|start| {
        let inside = start + lower[start..].find('>')? + 1;
        let end = inside + lower[inside..].find("</summary>")?;
        Some((inside, end))
    });
    let Some((start, end)) = found else {
        return (
            vec![Inline::Text(common::DETAILS.get().into())],
            without_end(body),
        );
    };
    let title = match parse(body[start..end].trim(), references)
        .into_iter()
        .next()
    {
        Some(Block::Paragraph(title) | Block::Tight(title)) => title,
        _ => vec![Inline::Text(body[start..end].trim().to_owned())],
    };
    (title, without_end(&body[end + "</summary>".len()..]))
}

/// Without the last closing tag.
fn without_end(html: &str) -> &str {
    let end = html.to_ascii_lowercase().rfind("</details>");
    end.map_or(html, |at| &html[..at]).trim()
}

/// The kind of alert a quote is, which its first line says; that line is removed.
fn alert(blocks: &mut Vec<Block>) -> Option<Tone> {
    let Some(Block::Paragraph(first) | Block::Tight(first)) = blocks.first_mut() else {
        return None;
    };
    let Some(Inline::Text(text)) = first.first_mut() else {
        return None;
    };
    let (word, rest) = text.strip_prefix("[!")?.split_once(']')?;
    let tone = Tone::read(word)?;
    // Anything else on that line makes it an ordinary quote.
    let alone = rest.is_empty() && matches!(first.get(1), None | Some(Inline::Break));
    let Some(Inline::Text(text)) = first.first_mut() else {
        return None;
    };
    let (_, rest) = text.split_once(']')?;
    if !alone && !rest.starts_with('\n') {
        return None;
    }
    *text = rest.trim_start().to_owned();
    if text.is_empty() {
        first.remove(0);
        if matches!(first.first(), Some(Inline::Break)) {
            first.remove(0);
        }
    }
    if first.is_empty() {
        blocks.remove(0);
    }
    Some(tone)
}

/// Splits a text at its references to footnotes: `[^1]`. The others are plain.
pub fn notes(text: &str) -> Vec<(bool, &str)> {
    let mut out = Vec::new();
    let mut rest = text;
    let mut from = 0;
    while let Some(at) = rest[from..].find("[^").map(|at| at + from) {
        let label = rest[at + 2..].split_once(']').map(|(label, _)| label);
        let label = label.filter(|label| {
            !label.is_empty() && !label.contains(|c: char| c.is_whitespace() || c == '[')
        });
        let Some(label) = label else {
            from = at + 2;
            continue;
        };
        if at > 0 {
            out.push((false, &rest[..at]));
        }
        out.push((true, label));
        rest = &rest[at + 3 + label.len()..];
        from = 0;
    }
    if !rest.is_empty() {
        out.push((false, rest));
    }
    out
}

/// An element being read.
#[derive(Debug, Default)]
struct Frame {
    kind: Kind,
    blocks: Vec<Block>,
    inlines: Vec<Inline>,
    items: Vec<ListItem>,
    done: Option<bool>,
    cells: Vec<Cell>,
    rows: Vec<Vec<Cell>>,
}

#[derive(Debug, Default)]
enum Kind {
    #[default]
    Container,
    Paragraph,
    Heading(u8),
    Quote,
    Footnote(String),
    List(Option<u64>),
    Item,
    Code(String),
    Html,
    Table(Vec<Align>),
    Row,
    Cell,
    Emphasis,
    Strong,
    Strike,
    Link(String),
    Image(String),
}

impl Frame {
    fn push(&mut self, block: Block) {
        self.settle();
        self.blocks.push(block);
    }

    /// Text met outside a paragraph becomes a block of its own.
    fn settle(&mut self) {
        if !self.inlines.is_empty() {
            let inlines = std::mem::take(&mut self.inlines);
            self.blocks.push(Block::Tight(inlines));
        }
    }

    fn text(self) -> String {
        plain(&self.inlines)
    }
}

/// The text without its marks.
pub fn plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Break => out.push('\n'),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strike(children)
            | Inline::Link { children, .. }
            | Inline::Image { children, .. } => out.push_str(&plain(children)),
        }
    }
    out
}

/// What the reader sees of blocks, a line per paragraph, item or cell.
pub fn words(blocks: &[Block]) -> String {
    let mut out = String::new();
    for block in blocks {
        add_words(block, &mut out);
    }
    out
}

fn add_words(block: &Block, out: &mut String) {
    let mut line = |text: &str| {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(text);
    };
    let inner = match block {
        Block::Paragraph(text) | Block::Tight(text) | Block::Heading { children: text, .. } => {
            return line(&plain(text));
        }
        Block::Code { text, .. } | Block::Html(text) => return line(text),
        Block::Table(table) => {
            let cells = table.head.iter().chain(table.rows.iter().flatten());
            return cells.for_each(|cell| line(&plain(cell)));
        }
        Block::Rule => return,
        Block::List { items, .. } => {
            let blocks = items.iter().flat_map(|item| &item.blocks);
            return blocks.for_each(|block| add_words(block, out));
        }
        Block::Details { summary, blocks } => {
            line(&plain(summary));
            blocks
        }
        Block::Quote(blocks) | Block::Alert { blocks, .. } | Block::Footnote { blocks, .. } => {
            blocks
        }
    };
    inner.iter().for_each(|block| add_words(block, out));
}

#[derive(Default)]
struct Builder {
    root: Frame,
    stack: Vec<Frame>,
    /// Elements open beyond [`DEEPEST`].
    skipped: usize,
}

fn level(level: HeadingLevel) -> u8 {
    level as u8
}

fn align(alignment: &Alignment) -> Align {
    match alignment {
        Alignment::None | Alignment::Left => Align::Start,
        Alignment::Center => Align::Center,
        Alignment::Right => Align::End,
    }
}

fn kind(tag: Tag) -> Kind {
    match tag {
        Tag::Paragraph => Kind::Paragraph,
        Tag::Heading { level: found, .. } => Kind::Heading(level(found)),
        Tag::BlockQuote(_) => Kind::Quote,
        Tag::CodeBlock(CodeBlockKind::Fenced(info)) => Kind::Code(info.into_string()),
        Tag::CodeBlock(CodeBlockKind::Indented) => Kind::Code(String::new()),
        Tag::HtmlBlock => Kind::Html,
        Tag::List(start) => Kind::List(start),
        Tag::Item => Kind::Item,
        Tag::Table(aligns) => Kind::Table(aligns.iter().map(align).collect()),
        Tag::TableHead | Tag::TableRow => Kind::Row,
        Tag::TableCell => Kind::Cell,
        Tag::Emphasis => Kind::Emphasis,
        Tag::Strong => Kind::Strong,
        Tag::Strikethrough => Kind::Strike,
        Tag::Link { dest_url, .. } => Kind::Link(dest_url.into_string()),
        Tag::Image { dest_url, .. } => Kind::Image(dest_url.into_string()),
        Tag::FootnoteDefinition(label) => Kind::Footnote(label.into_string()),
        // Extensions that are off.
        Tag::DefinitionList
        | Tag::DefinitionListTitle
        | Tag::DefinitionListDefinition
        | Tag::Superscript
        | Tag::Subscript
        | Tag::MetadataBlock(_) => Kind::Container,
    }
}

impl Builder {
    fn top(&mut self) -> &mut Frame {
        self.stack.last_mut().unwrap_or(&mut self.root)
    }

    fn inline(&mut self, inline: Inline) {
        let inlines = &mut self.top().inlines;
        match (inlines.last_mut(), inline) {
            (Some(Inline::Text(text)), Inline::Text(more)) => text.push_str(&more),
            (_, inline) => inlines.push(inline),
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) if self.stack.len() < DEEPEST => self.stack.push(Frame {
                kind: kind(tag),
                ..Frame::default()
            }),
            Event::Start(_) => self.skipped += 1,
            Event::End(_) if self.skipped > 0 => self.skipped -= 1,
            Event::End(_) => {
                if let Some(frame) = self.stack.pop() {
                    self.close(frame);
                }
            }
            Event::Text(text) => self.inline(Inline::Text(text.into_string())),
            Event::Code(code) => self.inline(Inline::Code(code.into_string())),
            Event::InlineHtml(html) if is_line_break(&html) => self.inline(Inline::Break),
            Event::InlineHtml(html) | Event::Html(html) => {
                self.inline(Inline::Text(html.into_string()));
            }
            Event::SoftBreak => self.inline(Inline::Text("\n".into())),
            Event::HardBreak => self.inline(Inline::Break),
            Event::Rule => self.top().push(Block::Rule),
            Event::TaskListMarker(done) => self.top().done = Some(done),
            Event::FootnoteReference(label) => self.inline(Inline::Text(format!("[^{label}]"))),
            Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.inline(Inline::Text(text.into_string()));
            }
        }
    }

    fn close(&mut self, mut frame: Frame) {
        match std::mem::take(&mut frame.kind) {
            Kind::Paragraph => self.top().push(Block::Paragraph(frame.inlines)),
            Kind::Heading(level) => self.top().push(Block::Heading {
                level,
                children: frame.inlines,
            }),
            Kind::Quote => {
                frame.settle();
                let tone = alert(&mut frame.blocks);
                let blocks = frame.blocks;
                self.top().push(match tone {
                    Some(tone) => Block::Alert { tone, blocks },
                    None => Block::Quote(blocks),
                });
            }
            Kind::Footnote(label) => {
                frame.settle();
                let blocks = frame.blocks;
                self.top().push(Block::Footnote { label, blocks });
            }
            Kind::Code(language) => {
                let text = frame.text();
                self.top().push(Block::Code { language, text });
            }
            Kind::Html => {
                let text = frame.text();
                if !is_comment(&text) {
                    self.top().push(Block::Html(text));
                }
            }
            Kind::List(start) => self.top().push(Block::List {
                start,
                items: frame.items,
            }),
            Kind::Item => {
                frame.settle();
                self.top().items.push(ListItem {
                    done: frame.done,
                    blocks: frame.blocks,
                });
            }
            Kind::Table(aligns) => {
                let mut rows = frame.rows.into_iter();
                self.top().push(Block::Table(Table {
                    aligns,
                    head: rows.next().unwrap_or_default(),
                    rows: rows.collect(),
                }));
            }
            Kind::Row => self.top().rows.push(frame.cells),
            Kind::Cell => self.top().cells.push(frame.inlines),
            Kind::Emphasis => self.inline(Inline::Emphasis(frame.inlines)),
            Kind::Strong => self.inline(Inline::Strong(frame.inlines)),
            Kind::Strike => self.inline(Inline::Strike(frame.inlines)),
            Kind::Link(url) => self.inline(Inline::Link {
                url,
                children: frame.inlines,
            }),
            Kind::Image(url) => self.inline(Inline::Image {
                url,
                children: frame.inlines,
            }),
            Kind::Container => {
                frame.settle();
                self.top().blocks.extend(frame.blocks);
            }
        }
    }

    fn finish(mut self) -> Vec<Block> {
        while let Some(frame) = self.stack.pop() {
            self.close(frame);
        }
        self.root.settle();
        self.root.blocks
    }
}

fn is_line_break(html: &str) -> bool {
    let name = html
        .trim_start_matches('<')
        .trim_end_matches(['>', '/', ' ']);
    name.eq_ignore_ascii_case("br")
}

fn is_comment(html: &str) -> bool {
    let html = html.trim();
    html.starts_with("<!--") && html.find("-->").is_some_and(|end| end + 3 == html.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Inline {
        Inline::Text(text.into())
    }

    fn read(source: &str) -> Vec<Block> {
        parse(source, &References::new())
    }

    #[test]
    fn prose() {
        assert_eq!(read(""), []);
        assert_eq!(
            read("# É\n\na **b *c*** ~~d~~ `e`\nf  \ng<br/>h"),
            [
                Block::Heading {
                    level: 1,
                    children: vec![text("É")]
                },
                Block::Paragraph(vec![
                    text("a "),
                    Inline::Strong(vec![text("b "), Inline::Emphasis(vec![text("c")])]),
                    text(" "),
                    Inline::Strike(vec![text("d")]),
                    text(" "),
                    Inline::Code("e".into()),
                    text("\nf"),
                    Inline::Break,
                    text("g"),
                    Inline::Break,
                    text("h"),
                ]),
            ]
        );
    }

    #[test]
    fn lists_and_tasks() {
        let Block::List { start, items } = &read("3. a\n4. b\n   - [x] c\n   - [ ] d")[0] else {
            panic!("a list");
        };
        assert_eq!((*start, items.len()), (Some(3), 2));
        assert_eq!(items[0].blocks, [Block::Tight(vec![text("a")])]);
        let Block::List { items: tasks, .. } = &items[1].blocks[1] else {
            panic!("a list inside");
        };
        let done: Vec<_> = tasks.iter().map(|task| task.done).collect();
        assert_eq!(done, [Some(true), Some(false)]);
        assert_eq!(tasks[0].blocks, [Block::Tight(vec![text("c")])]);
    }

    #[test]
    fn tables_and_code() {
        assert_eq!(
            read("| a | b |\n|---|:-:|\n| `x` | é |\n\n```rs,ignore\nfn a() {}\n```"),
            [
                Block::Table(Table {
                    aligns: vec![Align::Start, Align::Center],
                    head: vec![vec![text("a")], vec![text("b")]],
                    rows: vec![vec![vec![Inline::Code("x".into())], vec![text("é")]]],
                }),
                Block::Code {
                    language: "rs,ignore".into(),
                    text: "fn a() {}\n".into()
                },
            ]
        );
    }

    #[test]
    fn html_is_kept_as_text() {
        let source = "<script>alert(1)</script>";
        assert_eq!(read(source), [Block::Html(source.into())]);
        assert_eq!(
            read("a <b onclick=x>c</b>"),
            [Block::Paragraph(vec![text("a <b onclick=x>c</b>")])]
        );
        assert_eq!(read("<!-- hidden -->"), []);
        assert_eq!(read("<!-- a --><b>").len(), 1);
    }

    #[test]
    fn quotes_with_a_mark_are_alerts() {
        let alert = |source: &str| match read(source).pop() {
            Some(Block::Alert { tone, blocks }) => Some((tone, blocks)),
            _ => None,
        };
        let said = |words: &str| vec![Block::Paragraph(vec![text(words)])];
        assert_eq!(alert("> [!NOTE]\n> é"), Some((Tone::Note, said("é"))));
        assert_eq!(
            alert("> [!warning]\n>\n> a"),
            Some((Tone::Warning, said("a")))
        );
        assert_eq!(alert("> [!TIP]"), Some((Tone::Tip, vec![])));
        assert_eq!(alert("> [!TIP]  \n> a"), Some((Tone::Tip, said("a"))));
        for source in ["> [!NOTE] a", "> [!OTHER]\n> a", "> [!", "> a [!NOTE]", ">"] {
            assert_eq!(alert(source), None, "{source}");
        }
    }

    #[test]
    fn details_hold_what_is_between_their_tags() {
        let details = |source: &str| match read(source).as_slice() {
            [Block::Details { summary, blocks }] => (plain(summary), blocks.len()),
            other => panic!("{source}: {other:?}"),
        };
        let long = "<details>\n<summary>More **é**</summary>\n\na\n\n- b\n\n</details>";
        assert_eq!(details(long), ("More é".to_owned(), 2));
        assert_eq!(
            details("<details open><summary>A</summary>text</details>"),
            ("A".to_owned(), 1)
        );
        assert_eq!(
            details("<DETAILS>\nx\n</DETAILS>"),
            ("Details".to_owned(), 1)
        );
        // Not closed yet.
        assert_eq!(
            details("<details>\n<summary>A</summary>\n\nb\n\nc"),
            ("A".to_owned(), 2)
        );
        let nested = "<details>\n<summary>A</summary>\n\n<details>\n<summary>B</summary>\n\nb\n\n</details>\n\nc\n\n</details>\n\nd";
        let blocks = read(nested);
        assert_eq!(blocks.len(), 2, "{blocks:?}");
        assert!(matches!(&blocks[0], Block::Details { blocks, .. } if blocks.len() == 2));
        assert_eq!(read("<detailsx>").len(), 1);
        assert!(!opens_details("<details"));
        let _ = read(&"<details>\n\n".repeat(20_000));
    }

    #[test]
    fn footnotes() {
        assert_eq!(
            read("[^1]: é"),
            [Block::Footnote {
                label: "1".into(),
                blocks: vec![Block::Paragraph(vec![text("é")])]
            }]
        );
        assert_eq!(
            notes("a[^1] é[^b]"),
            [(false, "a"), (true, "1"), (false, " é"), (true, "b")]
        );
        assert_eq!(notes(""), []);
        for text in ["[^", "[^]", "[^a b]", "a [^é"] {
            assert_eq!(notes(text), [(false, text)], "{text}");
        }
        assert_eq!(notes("[^ [^1]"), [(false, "[^ "), (true, "1")]);
    }

    #[test]
    fn references_from_elsewhere_resolve() {
        let references = References::from([("été".to_owned(), "https://a.b".to_owned())]);
        let link = Inline::Link {
            url: "https://a.b".into(),
            children: vec![text("x")],
        };
        assert_eq!(
            parse("[x][ÉTÉ]", &references),
            [Block::Paragraph(vec![link])]
        );
        assert_eq!(read("[x][y]"), [Block::Paragraph(vec![text("[x][y]")])]);
    }

    #[test]
    fn unfinished_markup_is_accepted() {
        for source in [
            "```",
            "```rust\nfn",
            "| a |\n|",
            "| a |\n|---|\n| b",
            "- ",
            "- [",
            "**a",
            "[a](",
            "`a",
            "<",
            "<!--",
            "![",
            "> ",
            "1.",
            "\\",
            "&",
            "é\u{0}🦀",
            "~~~é",
            "[a]: ",
            "<details>",
            "<details><summary>",
            "<details><summary>é",
            "[^1]:",
            "> [!NOTE",
        ] {
            let _ = read(source);
        }
    }

    #[test]
    fn deep_nesting_is_flattened() {
        fn depth(blocks: &[Block]) -> usize {
            let inside = blocks.iter().map(|block| match block {
                Block::Quote(blocks) => depth(blocks),
                Block::List { items, .. } => items
                    .iter()
                    .map(|item| depth(&item.blocks))
                    .max()
                    .unwrap_or(0),
                _ => 0,
            });
            1 + inside.max().unwrap_or(0)
        }
        let quotes = read(&format!("{} deep", ">".repeat(20_000)));
        assert!(depth(&quotes) <= DEEPEST + 1);
        let lists: String = (0..400)
            .map(|n| format!("{}- a\n", "  ".repeat(n)))
            .collect();
        assert!(depth(&read(&lists)) <= DEEPEST + 1);
        let _ = read(&"*a ".repeat(20_000));
        let _ = read(&"[".repeat(20_000));
    }
}

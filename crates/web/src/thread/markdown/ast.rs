//! Markdown as plain data, ready to become elements.

use pulldown_cmark::{
    Alignment, BrokenLink, CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag,
};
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
    Code {
        language: String,
        text: String,
    },
    Table {
        aligns: Vec<Align>,
        head: Vec<Cell>,
        rows: Vec<Vec<Cell>>,
    },
    /// Shown as written.
    Html(String),
    Rule,
}

/// Deeper levels are flattened: a text made of ten thousand `>` must not exhaust the stack.
const DEEPEST: usize = 24;

pub fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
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
    builder.finish()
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
        // Extensions that are off.
        Tag::FootnoteDefinition(_)
        | Tag::DefinitionList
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
            Event::InlineMath(text) | Event::DisplayMath(text) | Event::FootnoteReference(text) => {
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
                self.top().push(Block::Quote(frame.blocks));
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
                self.top().push(Block::Table {
                    aligns,
                    head: rows.next().unwrap_or_default(),
                    rows: rows.collect(),
                });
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
                Block::Table {
                    aligns: vec![Align::Start, Align::Center],
                    head: vec![vec![text("a")], vec![text("b")]],
                    rows: vec![vec![vec![Inline::Code("x".into())], vec![text("é")]]],
                },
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

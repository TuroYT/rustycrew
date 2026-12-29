//! Tables of a message, and ways to take them elsewhere. Styles: `styles/prose.css`.

use super::ast::{Align, Cell, Inline, plain};
use crate::app::use_app;
use crate::ui::{self, Glyph, Icon, Kind, MenuButton, MenuEntry, Size, button_classes, copy};
use leptos::prelude::*;
use rustycrew_i18n::t;

/// What a table holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub aligns: Vec<Align>,
    pub head: Vec<Cell>,
    pub rows: Vec<Vec<Cell>>,
}

impl Table {
    /// Every row, the head first, as plain text on one line per cell.
    fn texts(&self) -> Vec<Vec<String>> {
        std::iter::once(&self.head)
            .chain(&self.rows)
            .map(|row| row.iter().map(|cell| plain(cell)).collect())
            .collect()
    }

    fn markdown(&self) -> String {
        let line = |cells: Vec<String>| format!("| {} |\n", cells.join(" | "));
        let cells = |row: &[Cell]| {
            row.iter()
                .map(|cell| source(cell).replace('|', "\\|").replace('\n', " "))
                .collect::<Vec<_>>()
        };
        let mut out = line(cells(&self.head));
        let marks = (0..self.head.len()).map(|at| match self.aligns.get(at) {
            Some(Align::Center) => ":-:".to_owned(),
            Some(Align::End) => "--:".to_owned(),
            _ => "---".to_owned(),
        });
        out.push_str(&line(marks.collect()));
        for row in &self.rows {
            out.push_str(&line(cells(row)));
        }
        out
    }

    fn csv(&self) -> String {
        let cell = |text: String| {
            if text.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", text.replace('"', "\"\""))
            } else {
                text
            }
        };
        let mut out = String::new();
        for row in self.texts() {
            let cells: Vec<String> = row.into_iter().map(cell).collect();
            out.push_str(&cells.join(","));
            out.push_str("\r\n");
        }
        out
    }

    fn html(&self) -> String {
        let escape = |text: &str| {
            text.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('\n', "<br>")
        };
        let row = |cells: &[String], tag: &str| {
            let cells = cells
                .iter()
                .map(|text| format!("<{tag}>{}</{tag}>", escape(text)));
            format!("<tr>{}</tr>", cells.collect::<String>())
        };
        let texts = self.texts();
        let head = texts
            .first()
            .map(|head| row(head, "th"))
            .unwrap_or_default();
        let body: String = texts.iter().skip(1).map(|cells| row(cells, "td")).collect();
        format!("<table><thead>{head}</thead><tbody>{body}</tbody></table>")
    }

    /// Columns that line up in a fixed-width font, for applications without tables.
    fn aligned(&self) -> String {
        let texts: Vec<Vec<String>> = self
            .texts()
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| cell.replace('\n', " "))
                    .collect()
            })
            .collect();
        let columns = texts.iter().map(Vec::len).max().unwrap_or(0);
        let width = |at: usize| {
            let cells = texts.iter().filter_map(|row| row.get(at));
            cells.map(|cell| cell.chars().count()).max().unwrap_or(0)
        };
        let widths: Vec<usize> = (0..columns).map(width).collect();
        let mut out = String::from("```\n");
        for (at, row) in texts.iter().enumerate() {
            let cells = row
                .iter()
                .zip(&widths)
                .map(|(cell, width)| format!("{cell:<width$}"));
            out.push_str(cells.collect::<Vec<_>>().join("  ").trim_end());
            out.push('\n');
            if at == 0 {
                let rules = widths.iter().map(|width| "-".repeat(*width));
                out.push_str(&rules.collect::<Vec<_>>().join("  "));
                out.push('\n');
            }
        }
        out.push_str("```\n");
        out
    }
}

/// The marks of a cell, written again.
fn source(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(text) => text.clone(),
            Inline::Code(code) => format!("`{code}`"),
            Inline::Emphasis(children) => format!("*{}*", source(children)),
            Inline::Strong(children) => format!("**{}**", source(children)),
            Inline::Strike(children) => format!("~~{}~~", source(children)),
            Inline::Link { url, children } => format!("[{}]({url})", source(children)),
            Inline::Image { url, children } => format!("![{}]({url})", source(children)),
            Inline::Break => "<br>".to_owned(),
        })
        .collect()
}

/// A table and its menu. `cell` draws what is in one.
pub fn table_view(table: Table, cell: impl Fn(Cell) -> AnyView) -> AnyView {
    let app = use_app();
    let class = |at: usize| match table.aligns.get(at) {
        Some(Align::Center) => "center",
        Some(Align::End) => "end",
        _ => "",
    };
    let head = (0..)
        .zip(&table.head)
        .map(|(at, content)| view! { <th class=class(at)>{cell(content.clone())}</th> })
        .collect_view();
    let rows = table
        .rows
        .iter()
        .map(|row| {
            let cells = (0..)
                .zip(row)
                .map(|(at, content)| view! { <td class=class(at)>{cell(content.clone())}</td> })
                .collect_view();
            view! { <tr>{cells}</tr> }
        })
        .collect_view();
    let table = StoredValue::new(table);
    let entries = move || {
        let entry = |label: &'static str, write: fn(&Table) -> String| {
            MenuEntry::item(label, move || {
                copy(app, table.with_value(write), t!("Table", "Tableau"))
            })
            .into()
        };
        vec![
            entry(
                t!("Copy as Markdown", "Copier en Markdown"),
                Table::markdown,
            ),
            entry(t!("Copy as CSV", "Copier en CSV"), Table::csv),
            entry(t!("Copy as HTML", "Copier en HTML"), Table::html),
            entry(
                t!("Copy for chat apps", "Copier pour une messagerie"),
                Table::aligned,
            ),
        ]
    };
    view! {
        <div class="table">
            <div class="table-scroll" tabindex="0" role="group" aria-label=t!("Table", "Tableau")>
                <table><thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table>
            </div>
            <div class="table-actions">
                <MenuButton
                    label=t!("Copy table", "Copier le tableau") entries align=ui::Align::End
                    class=format!("{} button-icon", button_classes(Kind::GhostMuted, Size::Xs))
                >
                    <Glyph icon=Icon::Copy/>
                </MenuButton>
            </div>
        </div>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::super::ast::{Block, References, parse};
    use super::*;

    fn read(source: &str) -> Table {
        match parse(source, &References::new()).pop() {
            Some(Block::Table(table)) => table,
            other => panic!("{other:?}"),
        }
    }

    const SOURCE: &str = "| a | b |\n| --- | --: |\n| `x` \\| **é** | 1, \"2\" |\n| <i> |  |\n";

    #[test]
    fn markdown_reads_back_the_same() {
        let table = read(SOURCE);
        assert_eq!(read(&table.markdown()), table);
    }

    #[test]
    fn cells_are_quoted_for_each_format() {
        let table = read(SOURCE);
        assert_eq!(table.csv(), "a,b\r\nx | é,\"1, \"\"2\"\"\"\r\n<i>,\r\n");
        assert!(table.html().contains("<td>&lt;i&gt;</td><td></td>"));
        assert_eq!(
            table.aligned(),
            "```\na      b\n-----  ------\nx | é  1, \"2\"\n<i>\n```\n"
        );
    }

    #[test]
    fn a_table_can_be_a_head_alone() {
        let table = read("| a |\n|---|");
        assert_eq!(table.csv(), "a\r\n");
        assert_eq!(table.markdown(), "| a |\n| --- |\n");
    }
}

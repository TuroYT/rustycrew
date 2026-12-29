//! Comma separated values as a table.

use super::text::for_field;
use leptos::prelude::*;
use rustycrew_i18n::t;

/// Rows shown at first, and added by each "Show more".
const PAGE: usize = 500;

/// The cells of each row. Quotes hold separators, line breaks and doubled quotes.
fn parse(text: &str, separator: char) -> Vec<Vec<String>> {
    let text = for_field(text);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if quoted && letters.peek() == Some(&'"') => {
                letters.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            letter if letter == separator && !quoted => row.push(std::mem::take(&mut cell)),
            letter => cell.push(letter),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

#[component]
pub fn Table(#[prop(into)] text: Signal<String>, separator: char) -> impl IntoView {
    let rows = Memo::new(move |_| text.with(|text| parse(text, separator)));
    let shown = RwSignal::new(PAGE);
    let columns = Memo::new(move |_| {
        rows.with(|rows| rows.iter().map(Vec::len).max())
            .unwrap_or(0)
    });
    let cells = move |row: &[String]| {
        (0..columns.get())
            .map(|at| row.get(at).cloned().unwrap_or_default())
            .collect::<Vec<_>>()
    };
    let head = move || {
        let names = rows.with(|rows| rows.first().map(|row| cells(row)).unwrap_or_default());
        let names = names.into_iter();
        names
            .map(|name| view! { <th scope="col">{name}</th> })
            .collect_view()
    };
    let body = move || {
        rows.with(|rows| {
            let rows = rows.iter().enumerate().skip(1).take(shown.get());
            rows.map(|(at, row)| {
                let cells = cells(row).into_iter();
                view! {
                    <tr>
                        <th scope="row">{at}</th>
                        {cells.map(|cell| view! { <td>{cell}</td> }).collect_view()}
                    </tr>
                }
            })
            .collect_view()
        })
    };
    let left = move || rows.with(|rows| rows.len().saturating_sub(1 + shown.get()));
    view! {
        <div class="files-table" tabindex="0" role="region" aria-label={t!("Table", "Tableau")}>
            {move || if columns.get() == 0 {
                view! { <p class="panel-note">{t!("This file is empty.", "Ce fichier est vide.")}</p> }.into_any()
            } else {
                view! {
                    <table>
                        <thead><tr><th><span class="unseen">{t!("Row", "Ligne")}</span></th>{head}</tr></thead>
                        <tbody>{body}</tbody>
                    </table>
                }
                .into_any()
            }}
            <Show when=move || { left() > 0 }>
                <button
                    type="button" class="files-table-more"
                    on:click=move |_| shown.update(|shown| *shown += PAGE)
                >{move || t!(format!("Show more ({} left)", left()), format!("Afficher plus (encore {})", left()))}</button>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_hold_separators_breaks_and_quotes() {
        let rows = parse("a,\"b, \"\"é\"\"\nc\",\r\nd", ',');
        assert_eq!(rows, [vec!["a", "b, \"é\"\nc", ""], vec!["d"]]);
        assert_eq!(parse("a\tb,c\n", '\t'), [["a", "b,c"]]);
    }

    #[test]
    fn odd_files_lose_nothing() {
        assert!(parse("", ',').is_empty());
        assert_eq!(parse("\n", ','), [[""]]);
        assert_eq!(parse(",", ','), [["", ""]]);
        // A quote in the middle of a cell is only a letter, and an open one runs on.
        assert_eq!(parse("5\" pipe,x", ','), [["5\" pipe", "x"]]);
        assert_eq!(parse("\"a,b", ','), [["a,b"]]);
    }
}

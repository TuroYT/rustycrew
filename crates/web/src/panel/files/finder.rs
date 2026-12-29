//! Two dialogs over the page, in the shape of the command palette: a file by its name, and
//! text in every file of the workspace. What is picked opens in the right panel.

use super::search::Search;
use crate::app::{App, use_app};
use crate::fuzzy;
use crate::palette::cursor::Cursor;
use crate::panel::{FileIcon, Latest, Load, Surface, count, split_path};
use crate::ui::dialog::Modal;
use crate::ui::{Glyph, Icon, Kbd, Spinner};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::FilesGrep;
use rustycrew_proto::{ErrorCode, GrepMatch, GrepResult, ProjectId, ThreadId};
use std::collections::BTreeSet;
use std::time::Duration;

/// Files the picker lists.
const FILES: u32 = 50;
/// Matches asked for.
const MATCHES: u32 = 500;
/// Long enough not to search every file at each letter of a fast typist.
const PAUSE: Duration = Duration::from_millis(200);

/// Where the search looks: the workspace of the thread on screen.
fn place(app: App) -> Option<(ProjectId, ThreadId)> {
    let id = app.router.thread_untracked()?;
    let thread = app.shell.thread_untracked(&id)?;
    Some((thread.project_id, id))
}

fn open(app: App, path: String, line: Option<u32>) {
    app.ui.close_overlay();
    // Once the dialog is gone, since the panel may take the focus.
    request_animation_frame(move || crate::panel::open(app, Surface::File { path, line }));
}

/// The field, what the caller shows under it, and what the keys do.
#[component]
fn Finder(
    label: &'static str,
    #[prop(into)] placeholder: String,
    typed: RwSignal<String>,
    cursor: Cursor,
    /// Opens the highlighted row.
    #[prop(into)]
    on_pick: Callback<usize>,
    /// Beside the field.
    #[prop(optional, into)]
    options: Option<AnyView>,
    children: Children,
) -> impl IntoView {
    let app = use_app();
    let close = move || app.ui.close_overlay();
    let is_open = place(app).is_some();
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        match event.key().as_str() {
            "Escape" => close(),
            "Enter" => {
                if let Some(at) = untrack(|| cursor.picked()) {
                    on_pick.run(at);
                }
            }
            _ => {
                cursor.on_key(&event);
                return;
            }
        }
        event.prevent_default();
        event.stop_propagation();
    };
    view! {
        <Modal label class="dialog floating palette finder" on_close=move |()| close()>
            <div class="palette-field">
                <span class="palette-lens"><Glyph icon=Icon::Search/></span>
                <input
                    type="text" class="palette-input" autofocus=true disabled=!is_open
                    autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="go"
                    placeholder=placeholder aria-label=label
                    role="combobox" aria-expanded="true" aria-autocomplete="list"
                    aria-controls=cursor.list_id()
                    aria-activedescendant=move || cursor.active()
                    bind:value=typed on:keydown=on_key
                />
                {options}
            </div>
            {if is_open {
                children().into_any()
            } else {
                view! { <p class="palette-note alone">{t!("Open a thread to search its files.", "Ouvrez un fil pour rechercher dans ses fichiers.")}</p> }.into_any()
            }}
            <footer class="palette-foot">
                <span class="kbd-group"><Kbd keys="↑"/><Kbd keys="↓"/><span>{t!("Navigate", "Naviguer")}</span></span>
                <span class="kbd-group"><Kbd keys="Enter"/><span>{t!("Open file", "Ouvrir le fichier")}</span></span>
                // not translated
                <span class="kbd-group"><Kbd keys="Esc"/><span>{t!("Close", "Fermer")}</span></span>
            </footer>
        </Modal>
    }
}

/// Letters of `text`, those at `chars` marked.
fn marked(text: &str, chars: &[usize]) -> impl IntoView + use<> {
    let runs = fuzzy::runs(text, chars).into_iter();
    runs.map(|(text, is_marked)| {
        if is_marked {
            view! { <mark>{text}</mark> }.into_any()
        } else {
            text.into_any()
        }
    })
    .collect_view()
}

/// Opens a file by a few letters of its path. `name:12` goes to a line.
#[component]
pub fn FilePicker() -> impl IntoView {
    let app = use_app();
    let search = Search::new(
        app,
        move || place(app).map(|(project, id)| (project, Some(id))),
        FILES,
    );
    let paths = Memo::new(move |_| {
        search.found.with(|found| match found {
            Some(Ok(paths)) => paths.clone(),
            _ => Vec::new(),
        })
    });
    let cursor = Cursor::new(Signal::derive(move || paths.with(Vec::len)));
    Effect::new(move || {
        search.found.track();
        cursor.reset(true);
    });
    let pick = move |at: usize| {
        if let Some(path) = paths.with_untracked(|paths| paths.get(at).cloned()) {
            open(app, path, search.line());
        }
    };
    let row = move |(at, path): (usize, String)| {
        let chars = search.name.with_untracked(|name| fuzzy::find(name, &path));
        let chars = chars.map(|found| found.chars).unwrap_or_default();
        let (folder, name) = split_path(&path);
        let start = folder.chars().count();
        let (in_folder, in_name): (Vec<usize>, Vec<usize>) =
            chars.iter().partition(|&&at| at < start);
        let in_name: Vec<usize> = in_name.into_iter().map(|at| at - start).collect();
        view! {
            <div
                class="palette-row" class:current=move || cursor.is_at(at)
                role="option" id=cursor.row_id(at)
                aria-selected=move || cursor.is_at(at).to_string()
                on:pointermove=move |_| cursor.go(at)
                on:mousedown=|event| event.prevent_default()
                on:click=move |_| pick(at)
            >
                <FileIcon path=&path/>
                <span class="palette-line">
                    <span class="palette-title truncate">{marked(name, &in_name)}</span>
                    <span class="finder-folder truncate">{marked(folder.trim_end_matches('/'), &in_folder)}</span>
                </span>
            </div>
        }
    };
    let note = move || {
        search.found.with(|found| match found {
            None if search.asking.get() => {
                view! { <p class="palette-note" role="status"><Spinner/>{t!("Searching…", "Recherche…")}</p> }.into_any()
            }
            None => view! {
                <p class="palette-note alone">{t!("Type a few letters of a file name. Add :12 to go to a line.", "Tapez quelques lettres d’un nom de fichier. Ajoutez :12 pour aller à une ligne.")}</p>
            }
            .into_any(),
            Some(Err(message)) => {
                view! { <p class="palette-note alone wrong" role="alert">{message.clone()}</p> }.into_any()
            }
            Some(Ok(paths)) if paths.is_empty() => {
                view! { <p class="palette-note alone" role="status">{t!("No matching files.", "Aucun fichier trouvé.")}</p> }.into_any()
            }
            Some(Ok(_)) => ().into_any(),
        })
    };
    view! {
        <Finder label={t!("Go to file", "Aller au fichier")} placeholder={t!("Search files…", "Rechercher un fichier…")} typed=search.typed cursor on_pick=pick>
            <div class="palette-list" role="listbox" id=cursor.list_id() aria-label={t!("Files", "Fichiers")}>
                {move || paths.get().into_iter().enumerate().map(row).collect_view()}
            </div>
            {note}
        </Finder>
    }
}

/// What the text is matched with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Asked {
    query: String,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
}

/// `12 results in 3 files`.
fn summary(found: &GrepResult) -> String {
    let files: BTreeSet<&str> = found
        .matches
        .iter()
        .map(|found| found.path.as_str())
        .collect();
    let files = count(files.len(), t!("file", "fichier"), t!("files", "fichiers"));
    let results = found.matches.len();
    if found.truncated {
        t!(
            format!("{results}+ results in {files}"),
            format!("{results}+ résultats dans {files}")
        )
    } else {
        let results = count(
            results,
            t!("result", "résultat"),
            t!("results", "résultats"),
        );
        t!(
            format!("{results} in {files}"),
            format!("{results} dans {files}")
        )
    }
}

/// Matches of one file follow each other: where each file starts and ends.
fn groups(matches: &[GrepMatch]) -> Vec<(usize, &[GrepMatch])> {
    let mut first = 0;
    let files = matches.chunk_by(|a, b| a.path == b.path);
    files
        .map(|file| {
            let at = first;
            first += file.len();
            (at, file)
        })
        .collect()
}

/// Finds text in every file of the workspace.
#[component]
pub fn ProjectSearch() -> impl IntoView {
    let app = use_app();
    let typed = RwSignal::new(String::new());
    let (case, word, regex) = (
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
    );
    let found = RwSignal::new(None::<Load<GrepResult>>);
    let asking = RwSignal::new(false);
    let latest = Latest::new();
    let asked = Memo::new(move |_| Asked {
        query: typed.get(),
        case_sensitive: case.get(),
        whole_word: word.get(),
        regex: regex.get(),
    });
    Effect::new(move || {
        let asked = asked.get();
        let ticket = latest.next();
        let Some((project_id, id)) = place(app).filter(|_| !asked.query.is_empty()) else {
            asking.set(false);
            return found.set(None);
        };
        asking.set(true);
        let ask = move || {
            if !latest.is(ticket) {
                return;
            }
            let reply = app.net.call(FilesGrep {
                project_id,
                thread_id: Some(id),
                query: asked.query,
                case_sensitive: asked.case_sensitive,
                whole_word: asked.whole_word,
                regex: asked.regex,
                limit: MATCHES,
            });
            spawn_local(async move {
                let reply = reply.await;
                if latest.is(ticket) {
                    asking.set(false);
                    found.set(Some(Load::from(reply)));
                }
            });
        };
        set_timeout(ask, PAUSE);
    });
    let matches = Memo::new(move |_| {
        found.with(|found| match found {
            Some(Load::Ready(found)) => found.matches.clone(),
            _ => Vec::new(),
        })
    });
    let cursor = Cursor::new(Signal::derive(move || matches.with(Vec::len)));
    Effect::new(move || {
        matches.track();
        cursor.reset(true);
    });
    let pick = move |at: usize| {
        let picked = matches.with_untracked(|matches| {
            let found = matches.get(at)?;
            Some((found.path.clone(), found.line))
        });
        if let Some((path, line)) = picked {
            open(app, path, Some(line));
        }
    };
    let option = move |label: &'static str, text: &'static str, on: RwSignal<bool>| {
        view! {
            <button
                type="button" aria-label=label data-tip=label
                aria-pressed=move || on.get().to_string()
                // The field keeps the focus.
                on:mousedown=|event| event.prevent_default()
                on:click=move |_| on.update(|on| *on = !*on)
            >{text}</button>
        }
    };
    let options = view! {
        <span class="finder-options" role="group" aria-label={t!("Search options", "Options de recherche")}>
            {option(t!("Match case", "Respecter la casse"), "Aa", case)} /* not translated */
            {option(t!("Match whole word", "Mot entier"), "ab", word)} /* not translated */
            {option(t!("Use regular expression", "Expression régulière"), ".*", regex)}
        </span>
    }
    .into_any();
    let project = place(app).and_then(|(id, _)| untrack(|| app.shell.project(&id)));
    let placeholder = match project {
        Some(project) => t!(
            format!("Search in {}", project.name),
            format!("Rechercher dans {}", project.name)
        ),
        None => t!(
            "Search project contents…",
            "Rechercher dans le contenu du projet…"
        )
        .to_owned(),
    };
    let status = move || {
        if asking.get() {
            return Some(view! { <Spinner/>{t!("Searching…", "Recherche…")} }.into_any());
        }
        found.with(|found| match found {
            Some(Load::Ready(found)) => Some(summary(found).into_any()),
            Some(Load::Failed(error)) => {
                let is_pattern = regex.get_untracked() && error.code == ErrorCode::Invalid;
                let text = if is_pattern {
                    t!(
                        "Invalid regular expression",
                        "Expression régulière invalide"
                    )
                    .to_owned()
                } else {
                    error.message.clone()
                };
                Some(view! { <span class="wrong">{text}</span> }.into_any())
            }
            _ => None,
        })
    };
    let nothing = move || {
        let is_empty = matches.with(Vec::is_empty);
        let note = found.with(|found| match found {
            None if !asking.get() => Some(t!(
                "Type to search across your project.",
                "Saisissez un texte à chercher dans le projet."
            )),
            Some(Load::Ready(_)) if is_empty && !asking.get() => {
                Some(t!("No results found.", "Aucun résultat."))
            }
            _ => None,
        });
        note.map(|note| view! { <p class="palette-note alone">{note}</p> })
    };
    view! {
        <Finder
            label={t!("Search project contents", "Rechercher dans le contenu du projet")} placeholder typed cursor on_pick=pick options
        >
            <div class="finder-status" aria-live="polite" class:shown=move || !typed.with(String::is_empty)>
                {status}
            </div>
            <div class="palette-list finder-matches" role="listbox" id=cursor.list_id() aria-label={t!("Results", "Résultats")}>
                {move || matches.with(|matches| {
                    let groups = groups(matches).into_iter();
                    groups.map(|(first, file)| group(first, file, cursor, pick)).collect_view()
                })}
            </div>
            {nothing}
        </Finder>
    }
}

/// The matches of one file under its name.
fn group<F>(first: usize, matches: &[GrepMatch], cursor: Cursor, pick: F) -> impl IntoView + use<F>
where
    F: Fn(usize) + Copy + 'static,
{
    let path = matches[0].path.clone();
    let (folder, name) = split_path(&path);
    let head = view! {
        <div class="finder-file" aria-hidden="true">
            <FileIcon path=&path/>
            <span class="palette-title">{name.to_owned()}</span>
            <span class="finder-folder truncate">{folder.trim_end_matches('/').to_owned()}</span>
            <span class="finder-count">{matches.len()}</span>
        </div>
    };
    let rows = matches.iter().enumerate().map(|(offset, found)| {
        let at = first + offset;
        let (text, chars) = line(found);
        view! {
            <div
                class="finder-row" class:current=move || cursor.is_at(at)
                role="option" id=cursor.row_id(at)
                aria-selected=move || cursor.is_at(at).to_string()
                on:pointermove=move |_| cursor.go(at)
                on:mousedown=|event| event.prevent_default()
                on:click=move |_| pick(at)
            >
                <span class="finder-line">{found.line}</span>
                <span class="truncate">{marked(&text, &chars)}</span>
            </div>
        }
    });
    view! {
        <div role="group" aria-label=path.clone()>{head}{rows.collect_view()}</div>
    }
}

/// The text of a match without the spaces it starts with, and its marked letters.
fn line(found: &GrepMatch) -> (String, Vec<usize>) {
    let text = found.text.trim_start();
    let left_out = found.text.chars().count() - text.chars().count();
    let chars = found
        .ranges
        .iter()
        .flat_map(|&(from, to)| from as usize..to as usize);
    let chars = chars.filter_map(|at| at.checked_sub(left_out)).collect();
    (text.to_owned(), chars)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(path: &str, line: u32) -> GrepMatch {
        GrepMatch {
            path: path.into(),
            line,
            text: "\t é été".into(),
            ranges: vec![(0, 1), (4, 6)],
        }
    }

    #[test]
    fn results_are_counted_by_file() {
        let result = |matches: Vec<GrepMatch>, truncated| GrepResult {
            matches,
            truncated,
            files: 9,
        };
        assert_eq!(summary(&result(vec![], false)), "0 results in 0 files");
        assert_eq!(
            summary(&result(vec![found("a", 1)], false)),
            "1 result in 1 file"
        );
        let three = vec![found("a", 1), found("a", 2), found("b", 1)];
        assert_eq!(
            summary(&result(three.clone(), true)),
            "3+ results in 2 files"
        );
        let starts: Vec<_> = groups(&three)
            .iter()
            .map(|(at, file)| (*at, file.len()))
            .collect();
        assert_eq!(starts, [(0, 2), (2, 1)]);
        assert!(groups(&[]).is_empty());
    }

    #[test]
    fn marks_move_with_the_spaces_left_out() {
        assert_eq!(line(&found("a", 1)), ("é été".to_owned(), vec![2, 3]));
    }
}

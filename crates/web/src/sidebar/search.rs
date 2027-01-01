//! Searching threads from the sidebar: titles at once, messages when the server answers.

use super::icon::ProjectIcon;
use crate::app::App;
use crate::clock::Ago;
use crate::fuzzy;
use crate::palette::cursor::Cursor;
use crate::prefs::storage;
use crate::router::Route;
use crate::state::sidebar::settled_time;
use crate::thread_actions::shorten;
use crate::ui::{Glyph, Icon, InlineButton, InlineTone, Spinner};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use rustycrew_proto::rpc::{SearchHit, ThreadsSearch};
use rustycrew_proto::*;
use std::collections::HashMap;
use std::time::Duration;

const MOST_TITLES: usize = 50;
const MOST_HITS: u32 = 20;
const TYPING_PAUSE: Duration = Duration::from_millis(180);
/// Message text is searched from this many letters on.
pub const LEAST: usize = 2;
const RECENT_KEY: &str = "recent-searches";
const MOST_RECENT: usize = 6;
/// Letters of a message shown under a title.
const EXCERPT: usize = 90;

/// How far the server is with the messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Hits {
    #[default]
    None,
    Asked,
    Failed,
    Found(Vec<SearchHit>),
}

/// Searches the messages for a text once it stops changing.
pub fn search_messages(
    app: App,
    text: impl Fn() -> String + Send + Sync + 'static,
) -> RwSignal<Hits> {
    let hits = RwSignal::new(Hits::None);
    let text = Memo::new(move |_| text().trim().to_owned());
    Effect::new(move || {
        let text_now = text.get();
        if text_now.chars().count() < LEAST {
            hits.set(Hits::None);
            return;
        }
        hits.set(Hits::Asked);
        let ask = move || {
            let asked = text_now.clone();
            let call = ThreadsSearch {
                query: text_now,
                limit: MOST_HITS,
            };
            app.net.call_then(call, move |reply| {
                if text.try_with_untracked(|text| *text == asked) == Some(true) {
                    hits.set(reply.map_or(Hits::Failed, Hits::Found));
                }
            });
        };
        if let Ok(timer) = set_timeout_with_handle(ask, TYPING_PAUSE) {
            on_cleanup(move || timer.clear());
        }
    });
    hits
}

/// The text of a message around what was found, on one line.
pub fn excerpt(snippet: &str, most: usize) -> String {
    shorten(
        &snippet.split_whitespace().collect::<Vec<_>>().join(" "),
        most,
    )
}

#[derive(Clone, Debug, PartialEq)]
struct Found {
    id: ThreadId,
    project: ProjectId,
    title: String,
    /// Characters of the title to mark.
    chars: Vec<usize>,
    excerpt: Option<String>,
    at: Millis,
    settled: bool,
}

fn found(thread: &Thread, chars: Vec<usize>) -> Found {
    let settled = thread.settled_at.is_some();
    Found {
        id: thread.id.clone(),
        project: thread.project_id.clone(),
        title: thread.title.clone(),
        chars,
        excerpt: None,
        at: if settled {
            settled_time(thread)
        } else {
            thread.last_activity_at
        },
        settled,
    }
}

/// Titles, branches, projects and pull requests that match, then messages.
fn search(query: &str, threads: &[(Thread, String)], hits: &[SearchHit]) -> Vec<Found> {
    let text = |(thread, project): &&(Thread, String)| {
        let branch = thread.workspace.branch.as_deref().unwrap_or_default();
        let pr = thread
            .pull_request
            .as_ref()
            .map(|pr| format!("#{}", pr.number));
        format!(
            "{} {project} {branch} {}",
            thread.title,
            pr.unwrap_or_default()
        )
    };
    let mut rows: Vec<Found> = fuzzy::rank(query, threads, text)
        .into_iter()
        .take(MOST_TITLES)
        .map(|((thread, _), matched)| {
            let length = thread.title.chars().count();
            // What follows the title in the text is not shown.
            let chars = matched
                .chars
                .into_iter()
                .filter(|&at| at < length)
                .collect();
            found(thread, chars)
        })
        .collect();
    for hit in hits {
        let known = rows.iter_mut().find(|row| row.id == hit.thread_id);
        let words = (!hit.snippet.trim().is_empty()).then(|| excerpt(&hit.snippet, EXCERPT));
        if let Some(row) = known {
            // A title matched only by scattered letters is explained by its message.
            row.excerpt = row.excerpt.take().or(words);
        } else if let Some((thread, _)) = threads.iter().find(|(t, _)| t.id == hit.thread_id) {
            rows.push(Found {
                excerpt: words,
                ..found(thread, Vec::new())
            });
        }
    }
    rows
}

/// Everything the user can look for, most recent first.
fn threads(app: App) -> Vec<(Thread, String)> {
    let filter = app.sidebar.filter.get();
    let mut names = app.shell.projects.with(|projects| {
        let names = projects
            .iter()
            .map(|project| (project.id.clone(), project.name.clone()));
        names.collect::<HashMap<_, _>>()
    });
    let scratch = app.shell.scratch.get();
    names.extend(scratch.map(|project| (project.id, project.name)));
    let mut all: Vec<(Thread, String)> = app.shell.threads.with(|threads| {
        threads
            .values()
            .map(|thread| thread.get())
            .filter(|t| t.archived_at.is_none() && !t.is_side())
            .filter(|t| filter.is_empty() || filter.contains(&t.project_id))
            .map(|t| {
                let name = names.get(&t.project_id).cloned().unwrap_or_default();
                (t, name)
            })
            .collect()
    });
    all.sort_by_key(|(thread, _)| std::cmp::Reverse(thread.last_activity_at));
    all
}

/// Puts a search on top of the recent ones.
fn remember(recent: &mut Vec<String>, query: &str) {
    let query = query.trim();
    if query.is_empty() {
        return;
    }
    recent.retain(|old| !old.eq_ignore_ascii_case(query));
    recent.insert(0, query.to_owned());
    recent.truncate(MOST_RECENT);
}

/// What the search field and its results share. `Copy`.
#[derive(Clone, Copy)]
pub struct Search {
    app: App,
    pub field: NodeRef<html::Input>,
    pub focused: RwSignal<bool>,
    /// Something is typed: the results replace the list.
    pub on: Memo<bool>,
    hits: RwSignal<Hits>,
    found: Memo<Vec<Found>>,
    recent: RwSignal<Vec<String>>,
    cursor: Cursor,
}

impl Search {
    pub fn new(app: App) -> Self {
        let query = app.sidebar.query;
        let on = Memo::new(move |_| query.with(|query| !query.trim().is_empty()));
        let hits = search_messages(app, move || query.get());
        let found = Memo::new(move |_| {
            if !on.get() {
                return Vec::new();
            }
            let threads = threads(app);
            query.with(|query| {
                hits.with(|hits| match hits {
                    Hits::Found(hits) => search(query, &threads, hits),
                    _ => search(query, &threads, &[]),
                })
            })
        });
        let cursor = Cursor::new(Signal::derive(move || found.with(Vec::len)));
        Effect::new(move || {
            query.track();
            cursor.go(0);
        });
        Self {
            app,
            field: NodeRef::new(),
            focused: RwSignal::new(false),
            on,
            hits,
            found,
            recent: RwSignal::new(storage::get_json(RECENT_KEY).unwrap_or_default()),
            cursor,
        }
    }

    /// Opens the sidebar if needed and goes to the field.
    pub fn focus(self) {
        self.app.prefs.update(|prefs| prefs.sidebar_open = true);
        self.app.ui.nav_open.set(true);
        request_animation_frame(move || {
            if let Some(Some(field)) = self.field.try_get_untracked() {
                let _ = field.focus();
                field.select();
            }
        });
    }

    fn clear(self) {
        self.app.sidebar.query.set(String::new());
    }

    fn open(self, id: ThreadId) {
        let query = self.app.sidebar.query.get_untracked();
        self.recent.update(|recent| remember(recent, &query));
        self.recent
            .with_untracked(|recent| storage::set(RECENT_KEY, recent));
        self.clear();
        self.app.router.go(Route::Thread(id));
    }

    fn on_key(self, event: &web_sys::KeyboardEvent) {
        if self.cursor.on_key(event) {
            return;
        }
        match event.key().as_str() {
            "Enter" if !event.is_composing() => {
                let at = self.cursor.get_untracked();
                let row = self
                    .found
                    .with_untracked(|rows| rows.get(at).map(|row| row.id.clone()));
                if let Some(id) = row {
                    event.prevent_default();
                    self.open(id);
                }
            }
            "Escape" if !event.is_composing() => {
                event.prevent_default();
                if self.on.get_untracked() {
                    self.clear();
                } else if let Some(field) = self.field.get_untracked() {
                    let _ = field.blur();
                }
            }
            _ => {}
        }
    }
}

#[component]
pub fn SearchField(search: Search) -> impl IntoView {
    let query = search.app.sidebar.query;
    view! {
        <div class="search-field">
            <Glyph icon=Icon::Search/>
            <input
                type="text" placeholder=t!("Search", "Rechercher")
                aria-label=t!("Search threads", "Rechercher des fils")
                autocomplete="off" spellcheck="false" enterkeyhint="search"
                role="combobox" aria-autocomplete="list" aria-controls=search.cursor.list_id()
                aria-expanded=move || if search.on.get() { "true" } else { "false" }
                aria-activedescendant=move || search.cursor.active()
                node_ref=search.field
                bind:value=query
                on:focus=move |_| search.focused.set(true)
                on:blur=move |_| { search.focused.try_set(false); }
                on:keydown=move |event| search.on_key(&event)
            />
            <Show when=move || search.on.get()>
                <button
                    type="button" class="search-clear" aria-label=t!("Clear thread search", "Effacer la recherche")
                    on:click=move |_| {
                        search.clear();
                        search.focus();
                    }
                >
                    <Glyph icon=Icon::X/>
                </button>
            </Show>
        </div>
    }
}

/// The searches made before, while the field is empty and has the focus.
#[component]
pub fn RecentSearches(search: Search) -> impl IntoView {
    let shown = move || {
        search.focused.get() && !search.on.get() && search.recent.with(|recent| !recent.is_empty())
    };
    view! {
        <Show when=shown>
            // Pressing a button must not take the focus from the field, which would hide it.
            <div class="recent-searches" on:pointerdown=|event| event.prevent_default()>
                <For each=move || search.recent.get() key=Clone::clone let:text>
                    <button
                        type="button" class="recent-search" tabindex="-1"
                        on:mousedown=|event| event.prevent_default()
                        on:click={
                            let text = text.clone();
                            move |_| search.app.sidebar.query.set(text.clone())
                        }
                    >
                        <Glyph icon=Icon::Clock/>
                        <span class="truncate" dir="auto">{text.clone()}</span>
                    </button>
                </For>
                <button
                    type="button" class="recent-search" tabindex="-1"
                    on:mousedown=|event| event.prevent_default()
                    on:click=move |_| {
                        search.recent.set(Vec::new());
                        storage::remove(RECENT_KEY);
                    }
                >{t!("Clear search history", "Effacer l’historique")}</button>
            </div>
        </Show>
    }
}

#[component]
pub fn Results(search: Search) -> impl IntoView {
    let state = move || {
        match search.hits.get() {
        Hits::Asked => Some(
            view! {
                <p class="search-state"><Spinner/>{t!("Searching thread messages…", "Recherche dans les messages…")}</p>
            }
            .into_any(),
        ),
        Hits::Failed => Some(
            view! {
                <p class="search-state" role="alert">
                    {t!("Couldn't search thread messages", "Impossible de chercher dans les messages")}
                    <InlineButton
                        tone=InlineTone::Muted
                        // The same words again ask again.
                        on:click=move |_| search.app.sidebar.query.update(|query| query.push(' '))
                    >{common::RETRY.get()}</InlineButton>
                </p>
            }
            .into_any(),
        ),
        _ if search.found.with(Vec::is_empty) => {
            Some(view! { <p class="search-state">{t!("No threads found", "Aucun fil trouvé")}</p> }.into_any())
        }
        _ => None,
    }
    };
    let rows = move || {
        let rows = search.found.get();
        rows.into_iter()
            .enumerate()
            .map(|(at, row)| view! { <ResultRow search at row/> })
            .collect_view()
    };
    view! {
        <div class="search-results">
            <div role="listbox" aria-label=t!("Threads found", "Fils trouvés") id=search.cursor.list_id()>{rows}</div>
            <div role="status">{state}</div>
        </div>
    }
}

/// A text with the characters that matched marked.
pub fn marked(text: &str, chars: &[usize]) -> impl IntoView + use<> {
    fuzzy::runs(text, chars)
        .into_iter()
        .map(|(run, marked)| {
            if marked {
                view! { <mark>{run}</mark> }.into_any()
            } else {
                run.into_any()
            }
        })
        .collect_view()
}

#[component]
fn ResultRow(search: Search, at: usize, row: Found) -> impl IntoView {
    let id = StoredValue::new(row.id);
    let title = marked(&row.title, &row.chars);
    let query = search.app.sidebar.query.get_untracked();
    let words = row.excerpt.map(|text| {
        let chars = fuzzy::find(&query, &text)
            .map(|found| found.chars)
            .unwrap_or_default();
        view! { <span class="result-excerpt truncate" dir="auto">{marked(&text, &chars)}</span> }
    });
    view! {
        <a
            class="result" class:settled=row.settled class:current=move || search.cursor.is_at(at)
            role="option" tabindex="-1" draggable="false" id=search.cursor.row_id(at)
            aria-selected=move || if search.cursor.is_at(at) { "true" } else { "false" }
            href=move || search.app.router.href(Route::Thread(id.get_value()))
            on:pointermove=move |_| search.cursor.go(at)
            on:mousedown=|event| event.prevent_default()
            on:click=move |event| {
                if !(event.ctrl_key() || event.meta_key() || event.shift_key()) {
                    event.prevent_default();
                    search.open(id.get_value());
                }
            }
        >
            <ProjectIcon id=row.project/>
            <span class="result-text">
                <span class="result-title truncate" dir="auto">{title}</span>
                {words}
            </span>
            <span class="result-time tabular"><Ago at=row.at/></span>
        </a>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::thread;

    fn hit(id: &str, snippet: &str) -> SearchHit {
        SearchHit {
            thread_id: id.into(),
            title: String::new(),
            project_id: "p".into(),
            snippet: snippet.into(),
            message: None,
        }
    }

    fn threads() -> Vec<(Thread, String)> {
        let mut login = thread("a", "p");
        login.title = "Fix the login".into();
        let mut invoices = thread("b", "p");
        invoices.title = "Invoices".into();
        vec![(login, "Shop".into()), (invoices, "Shop".into())]
    }

    #[test]
    fn titles_come_first_and_messages_add_the_others() {
        let threads = threads();
        let hits = [
            hit("a", "the  login\nform"),
            hit("b", "login page"),
            hit("gone", "login"),
        ];
        let rows = search("login", &threads, &hits);
        let shown: Vec<_> = rows
            .iter()
            .map(|row| (row.id.as_str(), row.chars.len(), row.excerpt.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                ("a", 5, Some("the login form")),
                ("b", 0, Some("login page"))
            ]
        );
    }

    #[test]
    fn marks_stay_inside_the_title() {
        let rows = search("shop", &threads(), &[]);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.chars.is_empty()));
    }

    #[test]
    fn recent_searches_do_not_repeat_and_stay_few() {
        let mut recent = Vec::new();
        for query in ["a", " B ", "b", "", "  "] {
            remember(&mut recent, query);
        }
        assert_eq!(recent, ["b", "a"]);
        for n in 0..10 {
            remember(&mut recent, &n.to_string());
        }
        assert_eq!(recent.len(), MOST_RECENT);
        assert_eq!(recent[0], "9");
    }
}

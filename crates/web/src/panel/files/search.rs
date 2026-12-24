//! Opening a file by a few letters of its name.

use super::Files;
use super::text::query;
use crate::fuzzy;
use crate::panel::Latest;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::FilesSearch;
use std::time::Duration;

const RESULTS: u32 = 50;
/// Long enough not to ask at each letter of a fast typist.
const PAUSE: Duration = Duration::from_millis(110);

#[derive(Clone, Copy)]
pub struct Search {
    files: Files,
    pub typed: RwSignal<String>,
    /// `None` until the first answer.
    found: RwSignal<Option<Result<Vec<String>, String>>>,
    current: RwSignal<usize>,
}

impl Search {
    pub fn new(files: Files) -> Self {
        let search = Self {
            files,
            typed: RwSignal::new(String::new()),
            found: RwSignal::new(None),
            current: RwSignal::new(0),
        };
        let latest = Latest::new();
        let name = Memo::new(move |_| search.typed.with(|typed| query(typed).0.to_owned()));
        Effect::new(move || {
            let name = name.get();
            let ticket = latest.next();
            search.current.set(0);
            if name.is_empty() {
                return search.found.set(None);
            }
            let ask = move || {
                if latest.is(ticket) {
                    search.ask(name, latest, ticket);
                }
            };
            set_timeout(ask, PAUSE);
        });
        search
    }

    fn ask(self, query: String, latest: Latest, ticket: u64) {
        let Some(project_id) = self.files.project() else {
            return;
        };
        let reply = self.files.app.net.call(FilesSearch {
            project_id,
            thread_id: Some(self.files.thread_id.get_value()),
            query,
            limit: RESULTS,
        });
        spawn_local(async move {
            let reply = reply.await;
            if latest.is(ticket) {
                self.found.set(Some(reply.map_err(|error| error.message)));
            }
        });
    }

    fn close(self) {
        self.typed.set(String::new());
    }

    fn pick(self, at: usize) {
        let (name, line) = self
            .typed
            .with_untracked(|typed| (query(typed).0.to_owned(), query(typed).1));
        if name.is_empty() {
            // `:12` alone goes to a line of the open file.
            let open = self.files.open.get_untracked();
            if let (Some(open), Some(line)) = (open, line) {
                self.files.show(open.path, Some(line));
                self.close();
            }
            return;
        }
        let path = self.found.with_untracked(|found| match found {
            Some(Ok(paths)) => paths.get(at).cloned(),
            _ => None,
        });
        if let Some(path) = path {
            self.files.show(path, line);
            self.close();
        }
    }

    fn step(self, by: isize) {
        let len = self.found.with_untracked(|found| match found {
            Some(Ok(paths)) => paths.len(),
            _ => 0,
        });
        self.current.update(|at| {
            *at = at.saturating_add_signed(by).min(len.saturating_sub(1));
        });
    }
}

#[component]
pub fn SearchField(search: Search) -> impl IntoView {
    view! {
        <input
            type="search" class="input" aria-label="Open a file by name"
            placeholder="Open a file, or name:line"
            autocomplete="off" spellcheck="false" autocapitalize="none"
            bind:value=search.typed
            on:keydown=move |event| {
                match event.key().as_str() {
                    "ArrowDown" => search.step(1),
                    "ArrowUp" => search.step(-1),
                    "Enter" if !event.is_composing() => search.pick(search.current.get_untracked()),
                    "Escape" if !search.typed.with_untracked(String::is_empty) => search.close(),
                    _ => return,
                }
                event.prevent_default();
            }
        />
    }
}

#[component]
pub fn Results(search: Search) -> impl IntoView {
    move || match search.found.get() {
        None => view! { <p class="tree-note">"Searching…"</p> }.into_any(),
        Some(Err(message)) => view! { <p class="tree-note panel-failure">{message}</p> }.into_any(),
        Some(Ok(paths)) if paths.is_empty() => {
            view! { <p class="tree-note">"No file has that name."</p> }.into_any()
        }
        Some(Ok(paths)) => {
            let name = search
                .typed
                .with_untracked(|typed| query(typed).0.to_owned());
            let rows = paths
                .into_iter()
                .enumerate()
                .map(|(at, path)| {
                    let marks = fuzzy::find(&name, &path).map(|found| found.chars);
                    let runs = fuzzy::runs(&path, &marks.unwrap_or_default())
                        .into_iter()
                        .map(|(text, marked)| {
                            if marked {
                                view! { <mark>{text}</mark> }.into_any()
                            } else {
                                text.into_any()
                            }
                        })
                        .collect_view();
                    view! {
                        <button
                            type="button" class="tree-row found mono"
                            class:current=move || search.current.get() == at
                            on:click=move |_| search.pick(at)
                        ><span class="tree-name">{runs}</span></button>
                    }
                })
                .collect_view();
            view! { <div class="tree">{rows}</div> }.into_any()
        }
    }
}

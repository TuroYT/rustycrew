//! The command palette: threads, commands and projects behind one search field.

use crate::app::{App, use_app};
use crate::commands::Spec;
use crate::fuzzy;
use crate::router::Route;
use crate::state::sidebar::{Mark, mark};
use crate::thread_actions::shorten;
use crate::ui::dialog::Modal;
use crate::ui::{Glyph, Icon, StatusMark};
use leptos::prelude::*;
use rustycrew_proto::rpc::{SearchHit, ThreadsSearch};
use rustycrew_proto::*;
use std::time::Duration;

/// Threads listed before anything is typed.
const RECENT: usize = 6;
const MOST_THREADS: usize = 12;
const MOST_HITS: u32 = 20;
const TYPING_PAUSE: Duration = Duration::from_millis(180);

#[derive(Clone, Debug, PartialEq)]
enum Target {
    Thread(ThreadId),
    Command(&'static str),
    NewThread(ProjectId),
    /// A command of a project, run in a terminal.
    Action(ProjectId, String),
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    group: &'static str,
    target: Target,
    title: String,
    /// Characters of the title to highlight.
    chars: Vec<usize>,
    detail: String,
    mark: Option<Mark>,
    keys: Option<String>,
}

/// What the palette can offer, gathered once when it opens.
struct Sources {
    /// Most recent first.
    threads: Vec<(Thread, String)>,
    commands: Vec<&'static Spec>,
    projects: Vec<Project>,
    full_access: bool,
}

impl Sources {
    fn gather(app: App) -> Self {
        let projects = app.shell.projects.get_untracked();
        let mut threads: Vec<(Thread, String)> = app.shell.threads.with_untracked(|threads| {
            threads
                .values()
                .map(|thread| thread.get_untracked())
                .filter(|thread| thread.archived_at.is_none())
                .map(|thread| {
                    let project = projects.iter().find(|p| p.id == thread.project_id);
                    let name = project.map(|p| p.name.clone()).unwrap_or_default();
                    (thread, name)
                })
                .collect()
        });
        threads.sort_by_key(|(thread, _)| std::cmp::Reverse(thread.last_activity_at));
        let commands = app
            .commands
            .available()
            .into_iter()
            .filter(|spec| spec.id != "palette.open" && !spec.id.starts_with("thread.jump."))
            .collect();
        Self {
            threads,
            commands,
            projects,
            full_access: untrack(|| app.shell.full_access()),
        }
    }

    /// The list for a query. `>` in front restricts it to commands.
    fn search(&self, query: &str, hits: &[SearchHit]) -> Vec<Entry> {
        if let Some(query) = query.strip_prefix('>') {
            return self.commands(query);
        }
        if query.trim().is_empty() {
            let waiting = self.threads.iter().filter(|(t, _)| t.status.needs_user());
            let others = self.threads.iter().filter(|(t, _)| !t.status.needs_user());
            let mut entries: Vec<Entry> = waiting
                .map(|t| thread_entry("Needs you", t, Vec::new()))
                .collect();
            entries.extend(
                others
                    .take(RECENT)
                    .map(|t| thread_entry("Recent", t, Vec::new())),
            );
            entries.extend(self.commands(""));
            return entries;
        }
        let mut entries: Vec<Entry> = fuzzy::rank(query, &self.threads, |(thread, project)| {
            let branch = thread.workspace.branch.as_deref().unwrap_or_default();
            format!("{} {project} {branch}", thread.title)
        })
        .into_iter()
        .take(MOST_THREADS)
        .map(|(thread, found)| thread_entry("Threads", thread, found.chars))
        .collect();
        entries.extend(self.commands(query));
        entries.extend(self.projects(query));
        let found_in_text = hits.iter().filter(|hit| {
            !entries
                .iter()
                .any(|e| matches!(&e.target, Target::Thread(id) if *id == hit.thread_id))
        });
        let found_in_text: Vec<Entry> = found_in_text.map(|hit| self.hit_entry(hit)).collect();
        entries.extend(found_in_text);
        entries
    }

    fn commands(&self, query: &str) -> Vec<Entry> {
        let found = fuzzy::rank(query, &self.commands, |spec| spec.title.to_owned());
        found
            .into_iter()
            .map(|(spec, found)| Entry {
                group: "Commands",
                target: Target::Command(spec.id),
                title: spec.title.into(),
                chars: found.chars,
                detail: String::new(),
                mark: None,
                keys: None,
            })
            .collect()
    }

    fn projects(&self, query: &str) -> Vec<Entry> {
        if !self.full_access {
            return Vec::new();
        }
        let new = fuzzy::rank(query, &self.projects, |p| p.name.clone())
            .into_iter()
            .map(|(project, found)| Entry {
                group: "New thread in",
                target: Target::NewThread(project.id.clone()),
                title: project.name.clone(),
                chars: found.chars,
                detail: project.path.clone(),
                mark: None,
                keys: None,
            });
        let actions = self
            .projects
            .iter()
            .flat_map(|project| project.actions.iter().map(move |action| (project, action)));
        let run = fuzzy::rank(query, actions, |(project, action)| {
            format!("{} {}", action.name, project.name)
        });
        let run = run.into_iter().map(|((project, action), found)| Entry {
            group: "Run",
            target: Target::Action(project.id.clone(), action.command.clone()),
            title: action.name.clone(),
            chars: found.chars,
            detail: project.name.clone(),
            mark: None,
            keys: None,
        });
        new.chain(run).collect()
    }

    fn hit_entry(&self, hit: &SearchHit) -> Entry {
        let project = self.projects.iter().find(|p| p.id == hit.project_id);
        let detail = if hit.snippet.trim().is_empty() {
            project.map(|p| p.name.clone()).unwrap_or_default()
        } else {
            shorten(
                &hit.snippet.split_whitespace().collect::<Vec<_>>().join(" "),
                140,
            )
        };
        Entry {
            group: "In conversations",
            target: Target::Thread(hit.thread_id.clone()),
            title: hit.title.clone(),
            chars: Vec::new(),
            detail,
            mark: Some(Mark::Idle),
            keys: None,
        }
    }
}

fn thread_entry(
    group: &'static str,
    (thread, project): &(Thread, String),
    chars: Vec<usize>,
) -> Entry {
    let length = thread.title.chars().count();
    Entry {
        group,
        target: Target::Thread(thread.id.clone()),
        title: thread.title.clone(),
        // The query also looked at the project and the branch, which follow the title.
        chars: chars.into_iter().filter(|&at| at < length).collect(),
        detail: project.clone(),
        mark: Some(mark(thread)),
        keys: None,
    }
}

#[component]
pub fn Palette() -> impl IntoView {
    let app = use_app();
    let sources = StoredValue::new(Sources::gather(app));
    let query = RwSignal::new(String::new());
    let hits = RwSignal::new(Vec::<SearchHit>::new());
    let current = RwSignal::new(0_usize);
    let entries = Memo::new(move |_| {
        let mut entries = sources.with_value(|sources| {
            query.with(|query| hits.with(|hits| sources.search(query, hits)))
        });
        for entry in &mut entries {
            if let Target::Command(id) = entry.target {
                entry.keys = app.commands.shortcut(id);
            }
        }
        entries
    });
    // Titles are searched here at once, message text by the server after a pause.
    Effect::new(move || {
        current.set(0);
        let text = query.with(|query| query.trim().to_owned());
        hits.set(Vec::new());
        if text.chars().count() < 2 || text.starts_with('>') {
            return;
        }
        let ask = move || {
            let asked = text.clone();
            let call = ThreadsSearch {
                query: text,
                limit: MOST_HITS,
            };
            app.net.call_then(call, move |reply| {
                let still = query.try_with_untracked(|query| query.trim() == asked);
                if let (Ok(found), Some(true)) = (reply, still) {
                    hits.set(found);
                }
            });
        };
        if let Ok(timer) = set_timeout_with_handle(ask, TYPING_PAUSE) {
            on_cleanup(move || timer.clear());
        }
    });
    Effect::new(move || {
        let selector = format!("#palette-{}", current.get());
        if let Ok(Some(row)) = document().query_selector(&selector) {
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Nearest);
            row.scroll_into_view_with_scroll_into_view_options(&options);
        }
    });

    let close = move || app.ui.close_overlay();
    let choose = move |at: usize| {
        let Some(entry) = entries.with_untracked(|entries| entries.get(at).cloned()) else {
            return;
        };
        close();
        app.ui.nav_open.set(false);
        match entry.target {
            Target::Thread(id) => app.router.go(Route::Thread(id)),
            Target::NewThread(id) => app.router.go(Route::New { project: Some(id) }),
            Target::Action(id, command) => app.open_terminal(&id, Some(command)),
            // Once the palette is gone, since commands may move the focus.
            Target::Command(id) => request_animation_frame(move || {
                app.commands.run(id);
            }),
        }
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        let last = entries.with_untracked(Vec::len).saturating_sub(1);
        let at = current.get_untracked().min(last);
        let is_primary = if app.commands.is_mac() {
            event.meta_key()
        } else {
            event.ctrl_key()
        };
        match event.key().as_str() {
            "ArrowDown" => current.set(if at == last { 0 } else { at + 1 }),
            "ArrowUp" => current.set(if at == 0 { last } else { at - 1 }),
            "PageDown" => current.set((at + 8).min(last)),
            "PageUp" => current.set(at.saturating_sub(8)),
            "Enter" if !event.is_composing() => choose(at),
            // Pressed again, the shortcut that opened the palette closes it.
            "k" if is_primary => close(),
            _ => return,
        }
        event.prevent_default();
    };
    let rows = move || {
        let mut group = "";
        entries
            .get()
            .into_iter()
            .enumerate()
            .map(|(at, entry)| {
                let heading = (entry.group != group).then_some(entry.group);
                group = entry.group;
                let title = fuzzy::runs(&entry.title, &entry.chars)
                    .into_iter()
                    .map(|(run, marked)| {
                        if marked {
                            view! { <mark>{run}</mark> }.into_any()
                        } else {
                            run.into_any()
                        }
                    })
                    .collect_view();
                let icon = match entry.target {
                    Target::Action(..) => Icon::Play,
                    Target::NewThread(_) => Icon::Plus,
                    _ => Icon::ChevronRight,
                };
                view! {
                    {heading.map(|name| view! { <div class="menu-heading" role="presentation">{name}</div> })}
                    <div
                        class="menu-item" role="option" id=format!("palette-{at}")
                        class:current=move || current.get() == at
                        aria-selected=move || if current.get() == at { "true" } else { "false" }
                        on:pointermove=move |_| {
                            if current.get_untracked() != at {
                                current.set(at);
                            }
                        }
                        on:click=move |_| choose(at)
                    >
                        <span class="menu-icon">
                            {match entry.mark {
                                Some(mark) => view! { <StatusMark mark/> }.into_any(),
                                None => view! { <Glyph icon/> }.into_any(),
                            }}
                        </span>
                        <span class="palette-title" dir="auto">{title}</span>
                        <span class="palette-detail" dir="auto">{entry.detail}</span>
                        {entry.keys.map(|keys| view! { <kbd>{keys}</kbd> })}
                    </div>
                }
            })
            .collect_view()
    };
    view! {
        <Modal label="Command palette" class="dialog palette dialog-glass" on_close=move |()| close()>
            <input
                type="search" class="palette-search" autofocus=true autocomplete="off" spellcheck="false"
                placeholder="Search threads, commands and projects. Type > for commands only"
                aria-label="Search" role="combobox" aria-expanded="true" aria-controls="palette-list"
                aria-activedescendant=move || format!("palette-{}", current.get())
                bind:value=query
                on:keydown=on_key
            />
            <div class="picker-list" role="listbox" id="palette-list" aria-label="Results">
                {rows}
                <Show when=move || entries.with(Vec::is_empty)>
                    <p class="picker-empty">"Nothing matches. Message text is searched from two letters on."</p>
                </Show>
            </div>
        </Modal>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CATALOG;
    use crate::state::sidebar::tests::{project, thread};

    fn sources() -> Sources {
        let mut waiting = thread("wait", "p");
        waiting.title = "Rename the login form".into();
        waiting.status = ThreadStatus::NeedsApproval;
        let mut plain = thread("plain", "p");
        plain.title = "Settle invoices".into();
        let mut p = project("p", 1);
        p.name = "Shop".into();
        p.actions.push(ProjectAction {
            name: "Test".into(),
            command: "cargo test".into(),
            on_worktree: false,
        });
        Sources {
            threads: vec![(plain, "Shop".into()), (waiting, "Shop".into())],
            commands: CATALOG.iter().filter(|s| s.id == "thread.settle").collect(),
            projects: vec![p],
            full_access: true,
        }
    }

    fn groups(entries: &[Entry]) -> Vec<(&str, &str)> {
        entries
            .iter()
            .map(|e| (e.group, e.title.as_str()))
            .collect()
    }

    #[test]
    fn an_empty_query_lists_waiting_then_recent_then_commands() {
        assert_eq!(
            groups(&sources().search("  ", &[])),
            [
                ("Needs you", "Rename the login form"),
                ("Recent", "Settle invoices"),
                ("Commands", "Settle or reopen"),
            ]
        );
    }

    #[test]
    fn a_leading_angle_bracket_keeps_commands_only() {
        assert_eq!(
            groups(&sources().search(">settle", &[])),
            [("Commands", "Settle or reopen")]
        );
        assert_eq!(sources().search(">", &[]).len(), 1);
    }

    #[test]
    fn everything_is_searched_and_highlights_stay_inside_the_title() {
        let found = sources().search("shop", &[]);
        assert_eq!(
            groups(&found),
            [
                ("Threads", "Settle invoices"),
                ("Threads", "Rename the login form"),
                ("New thread in", "Shop"),
                ("Run", "Test"),
            ]
        );
        assert!(
            found[0].chars.is_empty(),
            "the match is in the project's name"
        );
        assert_eq!(found[2].chars, [0, 1, 2, 3]);
    }

    #[test]
    fn read_only_devices_are_not_offered_new_threads() {
        let mut sources = sources();
        sources.full_access = false;
        assert!(
            sources
                .search("shop", &[])
                .iter()
                .all(|e| e.group == "Threads")
        );
    }

    #[test]
    fn server_hits_follow_and_never_repeat_a_thread() {
        let hit = |id: &str, snippet: &str| SearchHit {
            thread_id: id.into(),
            title: format!("Thread {id}"),
            project_id: "p".into(),
            snippet: snippet.into(),
            message: None,
        };
        let hits = [hit("wait", "x"), hit("other", "  a\n b "), hit("bare", "")];
        let found = sources().search("login", &hits);
        assert_eq!(
            groups(&found),
            [
                ("Threads", "Rename the login form"),
                ("In conversations", "Thread other"),
                ("In conversations", "Thread bare"),
            ]
        );
        assert_eq!(found[1].detail, "a b");
        assert_eq!(found[2].detail, "Shop");
    }
}

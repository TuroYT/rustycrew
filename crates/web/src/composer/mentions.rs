//! Suggestions while typing `@file` or `/command`. Styles: `styles/composer.css`.

use super::input::AppCommand;
use crate::app::App;
use crate::fuzzy;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::FilesSearch;
use rustycrew_proto::{AgentInfo, ProjectId, ThreadId};

/// Files shown at most.
const FILES_SHOWN: u32 = 30;
/// Typing is searched once it pauses this long.
const PAUSE_MS: u32 = 120;
/// Commands shown at most, for an agent with a long list.
const COMMANDS_SHOWN: usize = 60;

/// What choosing a line does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Mention this path.
    File(String),
    /// Put this command of the agent at the start of the message.
    Agent(String),
    /// Run this command of the app now.
    App(AppCommand),
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub pick: Pick,
    pub name: String,
    /// Indices of the characters of `name` that matched the query.
    pub name_marks: Vec<usize>,
    pub detail: String,
    pub detail_marks: Vec<usize>,
    pub group: String,
    /// Why the line cannot be chosen.
    pub off: Option<String>,
}

/// A file path as a file name and the folder it is in, with the matches in each.
pub fn file_entry(path: &str, query: &str) -> Entry {
    let marks = fuzzy::find(query, path)
        .map(|found| found.chars)
        .unwrap_or_default();
    let (dir, name) = split_path(path);
    // Indices count characters of the whole path.
    let dir_chars = dir.chars().count();
    let name_marks = marks
        .iter()
        .filter(|at| **at >= dir_chars)
        .map(|at| at - dir_chars)
        .collect();
    let detail_marks = marks.into_iter().filter(|at| *at < dir_chars).collect();
    Entry {
        pick: Pick::File(path.to_owned()),
        name: name.to_owned(),
        name_marks,
        detail: dir.to_owned(),
        detail_marks,
        group: String::new(),
        off: None,
    }
}

/// `src/ui/` and `button.rs` for `src/ui/button.rs`. The folder keeps its last slash.
pub fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(at) => path.split_at(at + 1),
        None => ("", path),
    }
}

/// The commands that match what was typed after the slash. The app's own come first.
pub fn slash_entries(
    query: &str,
    agent: Option<&AgentInfo>,
    in_thread: bool,
    can_plan: bool,
) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for (name, detail) in AppCommand::ALL {
        let command = match name {
            "new" if in_thread => AppCommand::New,
            "fork" if in_thread => AppCommand::Fork,
            "plan" => AppCommand::Plan,
            "model" => AppCommand::Model(None),
            _ => continue,
        };
        let off = (name == "plan" && !can_plan).then(|| {
            let who = agent.map_or("This agent", |agent| agent.name.as_str());
            format!("{who} has no plan mode")
        });
        all.push(Entry {
            pick: Pick::App(command),
            name: format!("/{name}"),
            name_marks: Vec::new(),
            detail: detail.to_owned(),
            detail_marks: Vec::new(),
            group: "RustyCrew".into(),
            off,
        });
    }
    if let Some(agent) = agent {
        for command in &agent.commands {
            // The app answers these itself.
            if AppCommand::ALL
                .iter()
                .any(|(name, _)| *name == command.name)
            {
                continue;
            }
            let hint = if command.argument_hint.is_empty() {
                String::new()
            } else {
                format!(" {}", command.argument_hint)
            };
            all.push(Entry {
                pick: Pick::Agent(command.name.clone()),
                name: format!("/{}{hint}", command.name),
                name_marks: Vec::new(),
                detail: command.description.clone(),
                detail_marks: Vec::new(),
                group: agent.name.clone(),
                off: None,
            });
        }
    }
    let mut found: Vec<Entry> = fuzzy::rank(query, all, |entry| {
        format!("{} {}", entry.name.trim_start_matches('/'), entry.detail)
    })
    .into_iter()
    .map(|(mut entry, found)| {
        // Marks are over `name` without its slash, then a space, then the detail.
        let name_len = entry.name.trim_start_matches('/').chars().count();
        entry.name_marks = found
            .chars
            .iter()
            .filter(|at| **at < name_len)
            .map(|at| at + 1)
            .collect();
        entry.detail_marks = found
            .chars
            .iter()
            .filter(|at| **at > name_len)
            .map(|at| at - name_len - 1)
            .collect();
        entry
    })
    .collect();
    found.truncate(COMMANDS_SHOWN);
    found
}

/// The next line that can be chosen, going round. Stays where it is when none can.
pub fn step(current: usize, enabled: &[bool], by: isize) -> usize {
    let len = enabled.len() as isize;
    if len == 0 {
        return 0;
    }
    (1..=len)
        .map(|n| (current as isize + n * by).rem_euclid(len) as usize)
        .find(|at| enabled[*at])
        .unwrap_or(current)
}

/// The line to start on: the first that can be chosen.
pub fn first_enabled(enabled: &[bool]) -> usize {
    enabled.iter().position(|on| *on).unwrap_or(0)
}

/// Files of the project that match a query, fetched as the user types.
#[derive(Clone, Copy)]
pub struct Files {
    pub found: RwSignal<Vec<String>>,
    pub loading: RwSignal<bool>,
    pub failed: RwSignal<Option<String>>,
    /// Number of the last search asked for. An older answer is dropped.
    latest: StoredValue<u64>,
}

impl Files {
    pub fn new() -> Self {
        Self {
            found: RwSignal::new(Vec::new()),
            loading: RwSignal::new(false),
            failed: RwSignal::new(None),
            latest: StoredValue::new(0),
        }
    }

    /// Forgets what was found and any search on its way.
    pub fn clear(&self) {
        self.latest.update_value(|latest| *latest += 1);
        self.found.set(Vec::new());
        self.loading.set(false);
        self.failed.set(None);
    }

    /// Searches after a short pause, so that fast typing makes one call.
    pub fn search(
        &self,
        app: App,
        project_id: ProjectId,
        thread_id: Option<ThreadId>,
        query: String,
    ) {
        let this = *self;
        this.latest.update_value(|latest| *latest += 1);
        let mine = this.latest.get_value();
        this.loading.set(true);
        spawn_local(async move {
            if !query.is_empty() {
                gloo_timers::future::TimeoutFuture::new(PAUSE_MS).await;
            }
            if this.latest.try_get_value() != Some(mine) {
                return;
            }
            let call = FilesSearch {
                project_id,
                thread_id,
                query,
                limit: FILES_SHOWN,
            };
            let answer = app.net.call(call).await;
            if this.latest.try_get_value() != Some(mine) {
                return;
            }
            match answer {
                Ok(paths) => {
                    let _ = this.found.try_set(paths);
                    let _ = this.failed.try_set(None);
                }
                Err(error) => {
                    let _ = this.found.try_set(Vec::new());
                    let _ = this.failed.try_set(Some(error.message));
                }
            }
            let _ = this.loading.try_set(false);
        });
    }
}

impl Default for Files {
    fn default() -> Self {
        Self::new()
    }
}

/// The list above the field. The field keeps the focus and handles the keys.
#[component]
pub fn Suggest(
    /// Names the list for screen readers.
    label: &'static str,
    /// Used to build the ids the field points to.
    id: u64,
    #[prop(into)] entries: Signal<Vec<Entry>>,
    /// Shown instead of the lines when there are none.
    #[prop(into)]
    empty: Signal<String>,
    #[prop(into)] loading: Signal<bool>,
    /// The line the keys are on.
    current: RwSignal<usize>,
    #[prop(into)] on_pick: Callback<usize>,
) -> impl IntoView {
    Effect::new(move || {
        let selector = format!("#suggest-{id}-{}", current.get());
        if let Ok(Some(line)) = document().query_selector(&selector) {
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Nearest);
            line.scroll_into_view_with_scroll_into_view_options(&options);
        }
    });
    let rows = move || {
        let mut group = String::new();
        entries
            .get()
            .into_iter()
            .enumerate()
            .map(|(at, entry)| {
                let heading = (entry.group != group && !entry.group.is_empty())
                    .then(|| entry.group.clone());
                group.clone_from(&entry.group);
                let disabled = entry.off.is_some();
                let why = entry.off.clone();
                view! {
                    {heading.map(|name| view! { <div class="menu-heading" role="presentation">{name}</div> })}
                    <div
                        class="menu-item suggest-item" role="option"
                        id=format!("suggest-{id}-{at}")
                        class:current=move || current.get() == at
                        class:disabled=disabled
                        aria-selected=move || if current.get() == at { "true" } else { "false" }
                        aria-disabled=disabled.then_some("true")
                        // The field must keep the focus.
                        on:mousedown=|event| event.prevent_default()
                        on:pointermove=move |_| {
                            if current.get_untracked() != at {
                                current.set(at);
                            }
                        }
                        on:click=move |_| on_pick.run(at)
                    >
                        <span class="suggest-name mono" dir="ltr">{marked(&entry.name, &entry.name_marks)}</span>
                        <span class="suggest-detail" dir="auto">
                            {marked(&entry.detail, &entry.detail_marks)}
                        </span>
                        {why.map(|why| view! { <small class="suggest-why">{why}</small> })}
                    </div>
                }
            })
            .collect_view()
    };
    view! {
        <div class="composer-menu layer-flat" data-layer="suggest" role="listbox" aria-label=label id=format!("suggest-{id}")>
            {rows}
            <Show when=move || entries.with(Vec::is_empty)>
                <p class="picker-empty" role="status">
                    {move || if loading.get() { "Searching".to_owned() } else { empty.get() }}
                </p>
            </Show>
        </div>
    }
}

/// Text with the matched characters wrapped in `<mark>`.
fn marked(text: &str, marks: &[usize]) -> impl IntoView + use<> {
    fuzzy::runs(text, marks)
        .into_iter()
        .map(|(run, hit)| {
            if hit {
                view! { <mark>{run}</mark> }.into_any()
            } else {
                run.into_any()
            }
        })
        .collect_view()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver, SlashCommand};

    fn agent(commands: &[(&str, &str, &str)]) -> AgentInfo {
        AgentInfo {
            id: "a".into(),
            name: "Claude Code".into(),
            driver: Driver::Claude,
            status: rustycrew_proto::AgentStatus::Ready,
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: commands
                .iter()
                .map(|(name, description, hint)| SlashCommand {
                    name: (*name).into(),
                    description: (*description).into(),
                    argument_hint: (*hint).into(),
                })
                .collect(),
            capabilities: Capabilities::default(),
        }
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn paths_split_into_folder_and_name() {
        assert_eq!(split_path("src/ui/button.rs"), ("src/ui/", "button.rs"));
        assert_eq!(split_path("Cargo.toml"), ("", "Cargo.toml"));
        assert_eq!(split_path("dir/"), ("dir/", ""));
        assert_eq!(split_path(""), ("", ""));
    }

    #[test]
    fn matches_are_shared_between_the_folder_and_the_name() {
        let entry = file_entry("src/ui/button.rs", "button");
        assert_eq!(entry.name, "button.rs");
        assert_eq!(entry.name_marks, [0, 1, 2, 3, 4, 5]);
        assert!(entry.detail_marks.is_empty());

        let entry = file_entry("src/ui/button.rs", "ui bu");
        assert_eq!(entry.detail_marks, [4, 5]);
        assert_eq!(entry.name_marks, [0, 1]);

        // Characters, not bytes, however wide they are.
        let entry = file_entry("été/🦀/lisez.md", "lis");
        assert_eq!(entry.detail, "été/🦀/");
        assert_eq!(entry.name_marks, [0, 1, 2]);

        let none = file_entry("a/b.rs", "zzz");
        assert!(none.name_marks.is_empty() && none.detail_marks.is_empty());
        assert!(file_entry("a/b.rs", "").name_marks.is_empty());
    }

    #[test]
    fn the_apps_commands_come_first_and_the_agents_follow() {
        let claude = agent(&[
            ("compact", "Free context", ""),
            ("review", "Review", "<pr>"),
        ]);
        let all = slash_entries("", Some(&claude), true, true);
        assert_eq!(
            names(&all),
            [
                "/new",
                "/fork",
                "/plan",
                "/model",
                "/compact",
                "/review <pr>"
            ]
        );
        assert_eq!(all[0].group, "RustyCrew");
        assert_eq!(all[4].group, "Claude Code");
    }

    #[test]
    fn the_start_screen_has_nothing_to_fork_or_leave() {
        let all = slash_entries("", None, false, true);
        assert_eq!(names(&all), ["/plan", "/model"]);
    }

    #[test]
    fn a_command_the_app_answers_hides_the_agents_namesake() {
        let claude = agent(&[("model", "Agent's own", ""), ("compact", "x", "")]);
        let all = slash_entries("", Some(&claude), true, true);
        assert_eq!(
            names(&all).iter().filter(|name| **name == "/model").count(),
            1
        );
        assert!(names(&all).contains(&"/compact"));
    }

    #[test]
    fn plan_is_explained_when_the_agent_has_none() {
        let claude = agent(&[]);
        let all = slash_entries("pl", Some(&claude), true, false);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].off.as_deref(), Some("Claude Code has no plan mode"));
        assert!(
            slash_entries("pl", None, true, false)[0]
                .off
                .as_deref()
                .is_some_and(|why| why.starts_with("This agent"))
        );
    }

    #[test]
    fn typing_narrows_the_commands_and_marks_the_letters() {
        let claude = agent(&[("compact", "Free context", ""), ("review", "Review", "")]);
        let found = slash_entries("com", Some(&claude), true, true);
        // Scattered letters match too, but the real word comes first.
        assert_eq!(names(&found)[0], "/compact");
        // After the slash, so one more than in `compact`.
        assert_eq!(found[0].name_marks, [1, 2, 3]);
        assert!(slash_entries("zzzz", Some(&claude), true, true).is_empty());
    }

    #[test]
    fn a_match_in_the_description_marks_the_description() {
        let claude = agent(&[("zap", "Frobnicate the cache", "")]);
        let found = slash_entries("frob", Some(&claude), true, true);
        assert_eq!(names(&found), ["/zap"]);
        assert!(found[0].name_marks.is_empty());
        assert_eq!(found[0].detail_marks, [0, 1, 2, 3]);
    }

    #[test]
    fn a_very_long_list_is_cut() {
        let many: Vec<(String, String, String)> = (0..200)
            .map(|n| (format!("skill-{n}"), String::new(), String::new()))
            .collect();
        let many: Vec<(&str, &str, &str)> = many
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        let found = slash_entries("", Some(&agent(&many)), true, true);
        assert_eq!(found.len(), COMMANDS_SHOWN);
    }

    #[test]
    fn the_keys_go_round_and_skip_what_cannot_be_chosen() {
        let enabled = [true, false, true, true];
        assert_eq!(step(0, &enabled, 1), 2);
        assert_eq!(step(3, &enabled, 1), 0);
        assert_eq!(step(0, &enabled, -1), 3);
        assert_eq!(step(2, &enabled, -1), 0);
        assert_eq!(step(1, &[false, false], 1), 1);
        assert_eq!(step(0, &[], 1), 0);
        assert_eq!(step(0, &[true], 1), 0);
        assert_eq!(first_enabled(&[false, true]), 1);
        assert_eq!(first_enabled(&[false]), 0);
        assert_eq!(first_enabled(&[]), 0);
    }
}

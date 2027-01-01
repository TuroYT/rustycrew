//! What the field offers while a word that starts with `@`, `/`, `$` or `#` is typed.

use super::field::Field;
use super::input::AppCommand;
use super::mentions::{self, Entry, FOUND_SHOWN, Lookup, Pick, Place, Suggest};
use super::text::{self, Token, Trigger};
use crate::app::use_app;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{FilesSearch, PrSearch, SkillsList};
use rustycrew_proto::{AgentInfo, PrSummary, ProjectId, Skill, ThreadId};

#[derive(Clone, Copy)]
pub struct Menu {
    field: Field,
    active: Memo<Option<Token>>,
    entries: Memo<Vec<Entry>>,
    pub open: Memo<bool>,
    pub current: RwSignal<usize>,
    /// The word the list was closed for.
    dismissed: RwSignal<Option<usize>>,
    empty: Signal<String>,
    pub id: u64,
    on_command: Callback<AppCommand>,
}

/// Where the lists come from.
#[derive(Clone, Copy)]
struct Sources {
    files: Lookup<String>,
    requests: Lookup<PrSummary>,
    skills: Lookup<Skill>,
}

impl Sources {
    /// What a trigger is waiting for, and what went wrong with it.
    fn state(&self, trigger: Trigger) -> (bool, Option<String>) {
        match trigger {
            Trigger::At => (self.files.loading.get(), self.files.failed.get()),
            Trigger::Hash => (self.requests.loading.get(), self.requests.failed.get()),
            Trigger::Dollar | Trigger::Slash => {
                (self.skills.loading.get(), self.skills.failed.get())
            }
        }
    }
}

impl Menu {
    pub fn new(
        field: Field,
        project: Signal<Option<ProjectId>>,
        thread_id: Option<ThreadId>,
        agent: Memo<Option<AgentInfo>>,
        // Nothing is offered then.
        off: Signal<bool>,
        on_command: Callback<AppCommand>,
    ) -> Self {
        let sources = Sources {
            files: Lookup::new(),
            requests: Lookup::new(),
            skills: Lookup::new(),
        };
        let dismissed = RwSignal::new(None::<usize>);
        let raw = Memo::new(move |_| {
            let selection = field.selection.get();
            if off.get() || !field.focused.get() || !selection.is_empty() {
                return None;
            }
            let token = field
                .text
                .with(|text| text::token_at(text, selection.start))?;
            // A mention that became a chip is finished.
            let typed = matches!(token.trigger, Trigger::Slash | Trigger::Hash)
                || field.typing.get() == Some(token.start);
            typed.then_some(token)
        });
        Effect::new(move |_| {
            if raw.get().is_none() {
                dismissed.set(None);
            }
        });
        let active = Memo::new(move |_| {
            let dismissed = dismissed.get();
            raw.get().filter(|token| dismissed != Some(token.start))
        });
        let place = match thread_id {
            None => Place::Start,
            Some(_) if use_app().commands.is_beside() => Place::Side,
            Some(_) => Place::Thread,
        };
        search(field, active, project, thread_id, agent, sources);
        let entries = Memo::new(move |_| {
            active
                .get()
                .map(|token| list(&token, agent, place, sources))
                .unwrap_or_default()
        });
        let open = Memo::new(move |_| match active.get() {
            None => false,
            Some(token) if token.trigger == Trigger::Slash => {
                entries.with(|entries| !entries.is_empty())
            }
            Some(_) => project.with(Option::is_some),
        });
        let current = RwSignal::new(0usize);
        Effect::new(move |_| {
            let first = entries.with(|entries| mentions::first_enabled(&enabled(entries)));
            current.set(first);
        });
        let empty = Signal::derive(move || {
            let Some(token) = active.get() else {
                return String::new();
            };
            let (loading, failed) = sources.state(token.trigger);
            mentions::nothing(token.trigger, &token.query, loading, failed.as_deref())
        });
        Self {
            field,
            active,
            entries,
            open,
            current,
            dismissed,
            empty,
            id: crate::ui::unique(),
            on_command,
        }
    }

    /// The keys of the list. True when it took the key.
    pub fn on_key(&self, event: &web_sys::KeyboardEvent) -> bool {
        if !self.open.get_untracked() {
            return false;
        }
        let enabled = self.entries.with_untracked(|entries| enabled(entries));
        let at = self.current.get_untracked();
        let plain = !(event.shift_key() || event.ctrl_key() || event.meta_key() || event.alt_key());
        match event.key().as_str() {
            "ArrowDown" if plain => self.current.set(mentions::step(at, &enabled, 1)),
            "ArrowUp" if plain => self.current.set(mentions::step(at, &enabled, -1)),
            // not translated
            "Enter" | "Tab" if plain && !event.is_composing() && enabled.contains(&true) => {
                self.pick(at);
            }
            "Escape" => self
                .dismissed
                .set(self.active.get_untracked().map(|token| token.start)),
            _ => return false,
        }
        event.prevent_default();
        event.stop_propagation();
        true
    }

    fn pick(&self, at: usize) {
        let entry = self
            .entries
            .with_untracked(|entries| entries.get(at).cloned());
        let (Some(entry), Some(token)) = (
            entry.filter(|entry| entry.off.is_none()),
            self.active.get_untracked(),
        ) else {
            return;
        };
        let after = self
            .field
            .text
            .with_untracked(|text| text.get(token.end..).unwrap_or_default().to_owned());
        let range = token.start..token.end;
        let write = |what: &str| {
            self.field
                .edit(range.clone(), &text::insertion(&after, what))
        };
        match entry.pick {
            Pick::File(path) => {
                self.field.know_path(&path);
                write(&text::mention(&path));
            }
            Pick::Skill(name) => write(&format!("${name}")),
            Pick::Text(written) => write(&written),
            Pick::App(command) => {
                self.field.edit(range, "");
                self.on_command.run(command);
            }
        }
    }
}

fn enabled(entries: &[Entry]) -> Vec<bool> {
    entries.iter().map(|entry| entry.off.is_none()).collect()
}

fn list(
    token: &Token,
    agent: Memo<Option<AgentInfo>>,
    place: Place,
    sources: Sources,
) -> Vec<Entry> {
    let query = &token.query;
    match token.trigger {
        Trigger::Slash => agent.with(|agent| {
            sources.skills.found.with(|skills| {
                mentions::slash_entries(query, agent.as_ref(), skills, place, token.first)
            })
        }),
        Trigger::Dollar => agent.with(|agent| {
            sources
                .skills
                .found
                .with(|skills| mentions::skill_entries(query, skills, agent.as_ref(), token.first))
        }),
        Trigger::At => sources.files.found.with(|paths| {
            paths
                .iter()
                .map(|path| mentions::file_entry(path, query))
                .collect()
        }),
        Trigger::Hash => sources
            .requests
            .found
            .with(|found| found.iter().map(mentions::pr_entry).collect()),
    }
}

/// Asks the server for what the word needs.
fn search(
    field: Field,
    active: Memo<Option<Token>>,
    project: Signal<Option<ProjectId>>,
    thread_id: Option<ThreadId>,
    agent: Memo<Option<AgentInfo>>,
    sources: Sources,
) {
    let app = use_app();
    Effect::new(move |_| {
        let query = active.with(|token| {
            token
                .as_ref()
                .filter(|token| token.trigger == Trigger::At)
                .map(|token| token.query.clone())
        });
        match (query, project.get_untracked()) {
            (Some(query), Some(project_id)) => {
                let call = FilesSearch {
                    project_id,
                    thread_id: thread_id.clone(),
                    query,
                    limit: FOUND_SHOWN,
                };
                sources.files.ask(app, call, true);
            }
            _ => sources.files.clear(),
        }
    });
    Effect::new(move |_| {
        let query = active.with(|token| {
            token
                .as_ref()
                .filter(|token| token.trigger == Trigger::Hash)
                .map(|token| token.query.clone())
        });
        match (query, project.get_untracked()) {
            (Some(query), Some(project_id)) => {
                let call = PrSearch {
                    project_id,
                    query,
                    limit: FOUND_SHOWN,
                };
                sources.requests.ask(app, call, true);
            }
            _ => sources.requests.clear(),
        }
    });
    // Skills are read once they matter, then only when the project or the agent changes.
    let matters = Memo::new(move |before: Option<&bool>| {
        before == Some(&true)
            || field.text.with(|text| text.contains('$'))
            || active.with(|token| {
                token
                    .as_ref()
                    .is_some_and(|token| matches!(token.trigger, Trigger::Slash | Trigger::Dollar))
            })
    });
    let agent_id = Memo::new(move |_| agent.with(|agent| agent.as_ref().map(|a| a.id.clone())));
    Effect::new(move |_| match (matters.get(), project.get()) {
        (true, Some(project_id)) => {
            let call = SkillsList {
                project_id,
                agent: agent_id.get(),
            };
            sources.skills.ask(app, call, false);
        }
        _ => sources.skills.clear(),
    });
    Effect::new(move |_| {
        let names = sources
            .skills
            .found
            .with(|skills| skills.iter().map(|skill| skill.name.clone()).collect());
        field.know_skills(names);
    });
}

/// The list, in the drawer over the composer.
#[component]
pub fn MenuList(menu: Menu) -> impl IntoView {
    let label = Signal::derive(move || {
        menu.active.with(|token| {
            token.as_ref().map_or(t!("Commands", "Commandes"), |token| {
                mentions::title(token.trigger)
            })
        })
    });
    view! {
        <Show when=move || menu.open.get()>
            <Suggest
                label id=menu.id entries=menu.entries empty=menu.empty current=menu.current
                on_pick=move |at| menu.pick(at)
            />
        </Show>
    }
}

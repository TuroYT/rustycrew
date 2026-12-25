//! The model of the next turn: the button in the composer and the panel it opens, with the
//! agents on a rail, their models, and the effort. Styles: `styles/composer.css`.

use super::config::{self, effective_model, model_group, status_note};
use super::effort::{self, EffortBars, Mark};
use super::focus_first;
use super::permissions::PermissionsButton;
use crate::app::{App, use_app};
use crate::fuzzy;
use crate::router::{Route, Section};
use crate::settings::save::change_settings;
use crate::ui::float::{Align, Side};
use crate::ui::{AgentLogo, Button, Glyph, Icon, Kind, Popover, Size, Switch};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::AgentsRefresh;
use rustycrew_proto::{AgentId, AgentInfo, AgentStatus, EffortInfo, FavoriteModel, RunConfig};
use std::collections::HashSet;

/// What the rail stands on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Tab {
    Favorites,
    Agent(AgentId),
}

/// Where the panel opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    Models,
    Efforts,
}

/// A model of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    agent: AgentId,
    /// `None` leaves the choice to the agent, which did not say what it chooses.
    model: Option<String>,
    name: String,
    /// The company, for an agent that offers the models of several.
    group: String,
    favorite: bool,
    /// Why it cannot be chosen.
    off: Option<String>,
}

fn rows_of(agent: &AgentInfo, favorites: &[FavoriteModel]) -> Vec<Row> {
    let off = (agent.status != AgentStatus::Ready).then(|| status_note(&agent.status).to_owned());
    let mut models: Vec<_> = agent.models.iter().collect();
    // Stable, so the order of the agent stays inside a group.
    models.sort_by_key(|model| model_group(&model.id));
    let unnamed_default = effective_model(agent, None).is_none().then(|| Row {
        agent: agent.id.clone(),
        model: None,
        name: "Default".into(),
        group: String::new(),
        favorite: false,
        off: off.clone(),
    });
    let models = models.into_iter().map(|model| Row {
        agent: agent.id.clone(),
        model: Some(model.id.clone()),
        name: model.name.clone(),
        group: model_group(&model.id).to_owned(),
        favorite: favorites
            .iter()
            .any(|star| star.agent == agent.id && star.model == model.id),
        off: off.clone(),
    });
    unnamed_default.into_iter().chain(models).collect()
}

/// The models to show. A search looks through those of every agent.
fn rows(agents: &[AgentInfo], tab: &Tab, query: &str, favorites: &[FavoriteModel]) -> Vec<Row> {
    let all = || agents.iter().flat_map(|agent| rows_of(agent, favorites));
    if !query.trim().is_empty() {
        return fuzzy::rank(query.trim(), all(), |row| {
            format!("{} {}", row.name, row.model.as_deref().unwrap_or_default())
        })
        .into_iter()
        .map(|(row, _)| Row {
            group: String::new(),
            ..row
        })
        .collect();
    }
    match tab {
        Tab::Favorites => {
            let all: Vec<Row> = all().collect();
            let find = |star: &FavoriteModel| {
                let same =
                    |row: &&Row| row.agent == star.agent && row.model.as_ref() == Some(&star.model);
                all.iter().find(same).cloned()
            };
            favorites
                .iter()
                .filter_map(find)
                .map(|row| Row {
                    group: String::new(),
                    ..row
                })
                .collect()
        }
        Tab::Agent(id) => agents
            .iter()
            .find(|agent| agent.id == *id)
            .map(|agent| rows_of(agent, favorites))
            .unwrap_or_default(),
    }
}

/// The list as it is drawn: a heading before each group, and nothing under a closed one.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Line {
    Group {
        name: String,
        count: usize,
        open: bool,
    },
    Model(Row),
}

fn lines(rows: Vec<Row>, closed: &HashSet<String>) -> Vec<Line> {
    let mut out = Vec::new();
    let mut group = String::new();
    for row in &rows {
        if row.group != group {
            group.clone_from(&row.group);
            out.push(Line::Group {
                count: rows.iter().filter(|other| other.group == group).count(),
                open: !closed.contains(&group),
                name: group.clone(),
            });
        }
        if !closed.contains(&group) {
            out.push(Line::Model(row.clone()));
        }
    }
    out
}

/// Whether this row is what the next turn uses.
fn is_chosen(row: &Row, config: &RunConfig, default: Option<&str>) -> bool {
    row.agent == config.agent && row.model.as_deref() == config.model.as_deref().or(default)
}

fn toggle_favorite(app: App, row: &Row) {
    let Some(model) = row.model.clone() else {
        return;
    };
    let star = FavoriteModel {
        agent: row.agent.clone(),
        model,
    };
    let saved = change_settings(app, |settings| {
        let stars = &mut settings.favorite_models;
        match stars.iter().position(|known| *known == star) {
            Some(at) => {
                stars.remove(at);
            }
            None => stars.push(star),
        }
    });
    spawn_local(async move {
        match saved.await {
            Ok(settings) => app.shell.settings.set(settings),
            Err(error) => app.ui.toasts.error(error.message),
        }
    });
}

/// The next one in a list, going round.
fn around(at: usize, count: usize, by: isize) -> usize {
    let count = count.max(1) as isize;
    (at as isize + by).rem_euclid(count) as usize
}

#[derive(Clone, Copy)]
struct Picker {
    app: App,
    agent: Memo<Option<AgentInfo>>,
    config: Signal<RunConfig>,
    on_change: Callback<RunConfig>,
}

impl Picker {
    fn efforts(self) -> Vec<EffortInfo> {
        let model = self.config.with(|config| config.model.clone());
        self.agent.with(|agent| {
            agent
                .as_ref()
                .and_then(|agent| effective_model(agent, model.as_deref()))
                .map(|model| model.efforts.clone())
                .unwrap_or_default()
        })
    }

    fn choose(self, row: &Row) {
        let Some(agent) = self.app.shell.agent_untracked(&row.agent) else {
            return;
        };
        let now = self.config.get_untracked();
        let now = if now.agent == agent.id {
            now
        } else {
            config::with_agent(&now, &agent)
        };
        self.on_change
            .run(config::with_model(&now, &agent, row.model.clone()));
    }

    fn choose_effort(self, effort: String) {
        self.on_change.run(RunConfig {
            effort: Some(effort),
            ..self.config.get_untracked()
        });
    }

    fn set_plan(self, plan: bool) {
        self.on_change.run(RunConfig {
            plan,
            ..self.config.get_untracked()
        });
    }

    fn can_plan(self) -> bool {
        self.agent
            .with(|agent| agent.as_ref().is_some_and(|agent| agent.capabilities.plan))
    }

    /// One step of effort, said in a word since the panel is closed.
    fn shift(self, by: isize) {
        let efforts = untrack(|| self.efforts());
        let chosen = self.config.with_untracked(|config| config.effort.clone());
        let toasts = self.app.ui.toasts;
        if efforts.is_empty() {
            toasts.info("This model has no effort levels.");
            return;
        }
        if let Some(next) = effort::shift(&efforts, chosen.as_deref(), by) {
            let label = efforts.iter().find(|effort| effort.id == next);
            let label = label.map_or(next.clone(), |effort| effort.label.clone());
            toasts.info(format!("Effort: {label}"));
            self.choose_effort(next);
        }
    }

    fn toggle_plan(self) {
        let toasts = self.app.ui.toasts;
        if !untrack(|| self.can_plan()) {
            toasts.info("This agent has no plan mode.");
            return;
        }
        let plan = !self.config.with_untracked(|config| config.plan);
        self.set_plan(plan);
        toasts.info(if plan { "Plan first" } else { "Plan mode off" });
    }
}

/// Logo, model and effort. Opens the panel, and answers the shortcuts about the model.
#[component]
pub fn ModelButton(
    agent: Memo<Option<AgentInfo>>,
    #[prop(into)] config: Signal<RunConfig>,
    on_change: Callback<RunConfig>,
) -> impl IntoView {
    let app = use_app();
    let picker = Picker {
        app,
        agent,
        config,
        on_change,
    };
    let opener = RwSignal::new(false);
    let start = StoredValue::new(Start::Models);
    let open_at = move |at: Start| {
        move || {
            start.set_value(at);
            opener.set(true);
        }
    };
    let commands = app.commands;
    commands.on("composer.model", open_at(Start::Models));
    commands.on("composer.effort", open_at(Start::Efforts));
    commands.on("composer.effort_lower", move || picker.shift(-1));
    commands.on("composer.effort_raise", move || picker.shift(1));
    commands.on("composer.plan", move || picker.toggle_plan());

    let model = Memo::new(move |_| {
        let chosen = config.with(|config| config.model.clone());
        agent.with(|agent| {
            let known = agent
                .as_ref()
                .and_then(|agent| effective_model(agent, chosen.as_deref()));
            match (known, chosen, agent) {
                (Some(model), ..) => model.name.clone(),
                (None, Some(id), _) => id,
                (None, None, Some(agent)) => agent.name.clone(),
                (None, None, None) => "Choose a model".to_owned(),
            }
        })
    });
    let mark = Memo::new(move |_| {
        let display = app.prefs.with(|prefs| prefs.effort_display);
        let chosen = config.with(|config| config.effort.clone());
        effort::mark(&picker.efforts(), chosen.as_deref(), display)
    });
    let level = Memo::new(move |_| {
        let chosen = config.with(|config| config.effort.clone());
        let efforts = picker.efforts();
        effort::current(&efforts, chosen.as_deref()).map(|effort| effort.label.clone())
    });
    let tip = Signal::derive(move || {
        let parts = [
            Some(model.get()),
            level.get(),
            config
                .with(|config| config.plan)
                .then(|| "Plan first".to_owned()),
            commands.shortcut("composer.model"),
        ];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        parts.join(" · ")
    });
    view! {
        <Popover
            label=Signal::derive(move || format!("Model: {}", model.get()))
            class="control control-model" side=Side::Above align=Align::Start
            panel="model-panel" opener tip
            disabled=Signal::derive(move || !app.shell.full_access())
            on_toggle=move |open: bool| {
                app.ui.model_picker.set(open);
                if open {
                    app.run(AgentsRefresh {});
                }
            }
            content=move |close| {
                let at = start.try_update_value(|at| std::mem::replace(at, Start::Models));
                view! { <Panel picker start=at.unwrap_or(Start::Models) close/> }.into_any()
            }
        >
            <AgentLogo agent/>
            <span class="control-label">{move || model.get()}</span>
            {move || mark.get().map(|mark| match mark {
                Mark::Word(word) => view! { <span class="control-effort">{word}</span> }.into_any(),
                Mark::Bars { count, filled } => {
                    view! { <span class="control-effort"><EffortBars count filled/></span> }.into_any()
                }
            })}
            {move || config.with(|config| config.plan).then(|| view! {
                <span class="control-effort">"Plan"</span>
            })}
        </Popover>
    }
}

#[component]
fn Panel(picker: Picker, start: Start, close: Callback<()>) -> impl IntoView {
    let app = picker.app;
    let current = picker.config.with_untracked(|config| config.agent.clone());
    let tab = RwSignal::new(Tab::Agent(current));
    let query = RwSignal::new(String::new());
    let search = NodeRef::<html::Input>::new();
    let agents = Memo::new(move |_| {
        app.shell.agents.with(|agents| {
            let shown = |agent: &&AgentInfo| agent.status != AgentStatus::Disabled;
            agents.iter().filter(shown).cloned().collect::<Vec<_>>()
        })
    });
    let tabs = Memo::new(move |_| {
        let agents = agents.get();
        let agents = agents.into_iter().map(|agent| Tab::Agent(agent.id));
        std::iter::once(Tab::Favorites)
            .chain(agents)
            .collect::<Vec<_>>()
    });
    let turn = move |by: isize| {
        let tabs = tabs.get_untracked();
        let at = tabs.iter().position(|one| *one == tab.get_untracked());
        let next = around(at.unwrap_or_default(), tabs.len(), by);
        if let Some(next) = tabs.get(next) {
            query.set(String::new());
            tab.set(next.clone());
        }
    };
    let to_search = move || crate::ui::refocus(search.get_untracked().as_deref());
    // Once the choice is on screen: the levels of a new model take a moment to come.
    let to_efforts = move || {
        request_animation_frame(move || {
            focus_first(".model-levels [aria-checked=true], .model-levels [role=radio]");
        });
    };
    if start == Start::Efforts {
        set_timeout(
            move || focus_first(".model-levels [aria-checked=true], .model-levels [role=radio]"),
            std::time::Duration::ZERO,
        );
    }
    let on_key = move |event: web_sys::KeyboardEvent| {
        let primary = if app.commands.is_mac() {
            event.meta_key()
        } else {
            event.ctrl_key()
        };
        let by = match event.key().as_str() {
            "ArrowDown" => 1,
            "ArrowUp" => -1,
            _ => return,
        };
        if primary && event.shift_key() {
            event.prevent_default();
            event.stop_propagation();
            turn(by);
        }
    };
    let pick = Callback::new(move |row: Row| {
        picker.choose(&row);
        if untrack(|| picker.efforts()).is_empty() {
            close.run(());
        } else {
            to_efforts();
        }
    });
    let to_rail = Callback::new(move |()| focus_first(".model-rail [aria-selected=true]"));
    let on_efforts = Callback::new(move |()| to_efforts());
    let back = Callback::new(move |()| to_search());
    let has_column = Memo::new(move |_| !picker.efforts().is_empty() || picker.can_plan());
    view! {
        <div class="model-picker" on:keydown=on_key>
            <Rail app agents tab tabs on_turn=turn on_right=back/>
            <Models picker agents tab query search on_pick=pick on_left=to_rail on_right=on_efforts/>
            <Show when=move || has_column.get()>
                <Efforts picker on_left=back/>
            </Show>
            <footer class="model-foot">
                <PermissionsButton
                    agent=picker.agent config=picker.config on_change=picker.on_change
                    class="control control-xs" chevron=true
                />
            </footer>
        </div>
    }
}

#[component]
fn Rail(
    app: App,
    agents: Memo<Vec<AgentInfo>>,
    tab: RwSignal<Tab>,
    tabs: Memo<Vec<Tab>>,
    on_turn: impl Fn(isize) + Copy + Send + Sync + 'static,
    on_right: Callback<()>,
) -> impl IntoView {
    let on_key = move |event: web_sys::KeyboardEvent| {
        let by = match event.key().as_str() {
            "ArrowDown" => 1,
            "ArrowUp" => -1,
            "ArrowRight" => {
                event.prevent_default();
                on_right.run(());
                return;
            }
            _ => return,
        };
        if event.ctrl_key() || event.meta_key() {
            return;
        }
        event.prevent_default();
        on_turn(by);
        request_animation_frame(|| focus_first(".model-rail [aria-selected=true]"));
    };
    let place = move || {
        let at = tabs.with(|tabs| tabs.iter().position(|one| *one == tab.get()));
        at.unwrap_or_default().to_string()
    };
    let button = move |own: Tab, label: String, face: AnyView| {
        let mine = own.clone();
        let is_on = Memo::new(move |_| tab.get() == mine);
        view! {
            <button
                type="button" role="tab" aria-label=label.clone() data-tip=label
                aria-selected=move || if is_on.get() { "true" } else { "false" }
                tabindex=move || if is_on.get() { "0" } else { "-1" }
                on:click=move |_| tab.set(own.clone())
            >{face}</button>
        }
    };
    view! {
        <div class="model-rail">
            <div role="tablist" aria-label="Agents" aria-orientation="vertical" on:keydown=on_key style:--at=place>
                <span class="model-rail-mark" aria-hidden="true"></span>
                {button(Tab::Favorites, "Favorites".into(), view! { <Glyph icon=Icon::Star/> }.into_any())}
                <For each=move || agents.get() key=|agent| (agent.id.clone(), status_note(&agent.status)) let:agent>
                    {
                        let note = status_note(&agent.status);
                        let label = if note.is_empty() {
                            agent.name.clone()
                        } else {
                            format!("{} · {note}", agent.name)
                        };
                        let id = agent.id.clone();
                        let agent = Some(agent);
                        button(
                            Tab::Agent(id), label,
                            view! { <AgentLogo agent=Signal::derive(move || agent.clone())/> }.into_any(),
                        )
                    }
                </For>
            </div>
            <button
                type="button" class="model-add" aria-label="Add an agent" data-tip="Add an agent"
                on:click=move |_| app.router.go(Route::Settings(Section::Providers))
            >
                <Glyph icon=Icon::Plus/>
            </button>
        </div>
    }
}

#[component]
fn Models(
    picker: Picker,
    agents: Memo<Vec<AgentInfo>>,
    tab: RwSignal<Tab>,
    query: RwSignal<String>,
    search: NodeRef<html::Input>,
    on_pick: Callback<Row>,
    on_left: Callback<()>,
    on_right: Callback<()>,
) -> impl IntoView {
    let app = picker.app;
    let closed = RwSignal::new(HashSet::<String>::new());
    let lines = Memo::new(move |_| {
        let rows = app.shell.settings.with(|settings| {
            agents.with(|agents| {
                query.with(|query| rows(agents, &tab.get(), query, &settings.favorite_models))
            })
        });
        closed.with(|closed| lines(rows, closed))
    });
    let default = Memo::new(move |_| {
        picker
            .agent
            .with(|agent| agent.as_ref().and_then(|agent| agent.default_model.clone()))
    });
    let chosen = move |row: &Row| {
        picker
            .config
            .with(|config| default.with(|default| is_chosen(row, config, default.as_deref())))
    };
    let at = RwSignal::new(0usize);
    // A new list starts on the model in use, a search on its best result.
    Effect::new(move |_| {
        let searched = query.with(|query| !query.is_empty());
        tab.track();
        let start = lines.with(|lines| {
            let same = |line: &Line| matches!(line, Line::Model(row) if untrack(|| chosen(row)));
            let first = lines.iter().position(|line| matches!(line, Line::Model(_)));
            let own = lines.iter().position(same).filter(|_| !searched);
            own.or(first).unwrap_or_default()
        });
        at.set(start);
    });
    let id = crate::ui::unique();
    Effect::new(move |_| {
        let row = format!("model-{id}-{}", at.get());
        request_animation_frame(move || {
            if let Some(row) = document().get_element_by_id(&row) {
                crate::ui::scroll_to(&row);
            }
        });
    });
    let toggle_group = move |name: &str| {
        closed.update(|closed| {
            if !closed.remove(name) {
                closed.insert(name.to_owned());
            }
        });
    };
    let press = move |line: Line| match line {
        Line::Group { name, .. } => toggle_group(&name),
        Line::Model(row) if row.off.is_none() => on_pick.run(row),
        Line::Model(_) => {}
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.is_composing() || event.ctrl_key() || event.meta_key() || event.alt_key() {
            return;
        }
        let count = lines.with_untracked(Vec::len);
        let current = || lines.with_untracked(|lines| lines.get(at.get_untracked()).cloned());
        let blank = query.with_untracked(String::is_empty);
        let at_end = search.get_untracked().is_some_and(|field| {
            let end = field.value().encode_utf16().count() as u32;
            field.selection_start().ok().flatten() == Some(end)
        });
        match event.key().as_str() {
            "ArrowDown" => at.update(|at| *at = around(*at, count, 1)),
            "ArrowUp" => at.update(|at| *at = around(*at, count, -1)),
            "Enter" => current().into_iter().for_each(press),
            "ArrowLeft" if blank => on_left.run(()),
            "Tab" if event.shift_key() => on_left.run(()),
            "ArrowRight" if at_end => {
                let row = match current() {
                    Some(Line::Model(row)) if row.off.is_none() => Some(row),
                    _ => None,
                };
                match row.filter(|row| !untrack(|| chosen(row))) {
                    Some(row) => picker.choose(&row),
                    None if untrack(|| picker.efforts()).is_empty() => return,
                    None => {}
                }
                on_right.run(());
            }
            _ => return,
        }
        event.prevent_default();
    };
    let setup = move || {
        let Tab::Agent(id) = tab.get() else {
            return None;
        };
        agents.with(|agents| {
            let agent = agents.iter().find(|agent| agent.id == id)?;
            (agent.status != AgentStatus::Ready).then(|| agent.clone())
        })
    };
    let nothing = move || {
        if query.with(|query| !query.trim().is_empty()) {
            return "No models found";
        }
        match tab.get() {
            Tab::Favorites => "No favorites yet",
            Tab::Agent(_) => "No models found",
        }
    };
    let rows = move || {
        lines
            .get()
            .into_iter()
            .enumerate()
            .map(|(place, line)| {
                let own = line.clone();
                let is_current = Memo::new(move |_| at.get() == place);
                let class = match &line {
                    Line::Group { .. } => "model-row model-group",
                    Line::Model(_) => "model-row",
                };
                let is_on = match &line {
                    Line::Model(row) => {
                        let row = row.clone();
                        Signal::derive(move || chosen(&row))
                    }
                    Line::Group { .. } => Signal::stored(false),
                };
                let off = match &line {
                    Line::Model(row) => row.off.clone(),
                    Line::Group { .. } => None,
                };
                let is_off = off.is_some();
                view! {
                    <div
                        class=class role="option" id=format!("model-{id}-{place}")
                        class:current=is_current
                        aria-selected=move || if is_on.get() { "true" } else { "false" }
                        aria-disabled=is_off.then_some("true")
                        data-tip=off
                        on:mousedown=|event| event.prevent_default()
                        on:pointermove=move |_| {
                            if at.get_untracked() != place {
                                at.set(place);
                            }
                        }
                        on:click=move |_| press(own.clone())
                    >
                        {match line {
                            Line::Group { name, count, open } => {
                                let models = if count == 1 { "1 model".to_owned() } else { format!("{count} models") };
                                view! {
                                    <span class="model-name">{name}</span>
                                    <small>{models}</small>
                                    <span class="model-fold" class:open=open><Glyph icon=Icon::ChevronRight/></span>
                                }.into_any()
                            }
                            Line::Model(row) => view! { <ModelLine app row is_on/> }.into_any(),
                        }}
                    </div>
                }
            })
            .collect_view()
    };
    view! {
        <div class="model-list">
            <div class="model-search">
                <Glyph icon=Icon::Search/>
                <input
                    type="text" placeholder="Search models..." aria-label="Search models" autocomplete="off"
                    spellcheck="false" autofocus=true role="combobox" aria-expanded="true"
                    aria-controls=format!("models-{id}")
                    aria-activedescendant=move || format!("model-{id}-{}", at.get())
                    node_ref=search bind:value=query on:keydown=on_key
                />
            </div>
            <div class="model-rows" role="listbox" aria-label="Models" id=format!("models-{id}")>
                {rows}
                <Show when=move || lines.with(Vec::is_empty)>
                    <p class="picker-empty" role="status">{nothing}</p>
                </Show>
            </div>
            {move || setup().map(|agent| {
                let hint = match &agent.status {
                    AgentStatus::Missing { hint } | AgentStatus::SignedOut { hint } => hint.clone(),
                    AgentStatus::Error { message } => message.clone(),
                    _ => String::new(),
                };
                view! {
                    <div class="model-setup">
                        <strong>{format!("{}: {}", agent.name, status_note(&agent.status).to_lowercase())}</strong>
                        {(!hint.trim().is_empty()).then_some(view! { <p>{hint}</p> })}
                        <Button
                            size=Size::Xs kind=Kind::Outline
                            on:click=move |_| app.router.go(Route::Settings(Section::Providers))
                        >"Agent settings"</Button>
                    </div>
                }
            })}
        </div>
    }
}

#[component]
fn ModelLine(app: App, row: Row, is_on: Signal<bool>) -> impl IntoView {
    let agent = app.shell.agent_untracked(&row.agent);
    let favorite = row.favorite;
    let can_star = row.model.is_some();
    let label = if favorite {
        "Remove from favorites"
    } else {
        "Add to favorites"
    };
    let unavailable = row.off.is_some();
    let name = row.name.clone();
    view! {
        <AgentLogo agent=Signal::derive(move || agent.clone())/>
        <span class="model-name" dir="auto">{name}</span>
        <Show when=move || is_on.get()><span class="model-check"><Glyph icon=Icon::Check/></span></Show>
        {unavailable.then(|| view! { <small>"Unavailable"</small> })}
        {can_star.then(|| view! {
            <button
                type="button" class="model-star" class:starred=favorite tabindex="-1"
                aria-label=label data-tip=label
                on:click=move |event| {
                    event.stop_propagation();
                    toggle_favorite(app, &row);
                }
            >
                <Glyph icon=Icon::Star/>
            </button>
        })}
    }
}

/// The levels of the model, and whether the agent plans first.
#[component]
fn Efforts(picker: Picker, on_left: Callback<()>) -> impl IntoView {
    let levels = Memo::new(move |_| picker.efforts());
    let name = move || {
        let model = picker.config.with(|config| config.model.clone());
        picker.agent.with(|agent| {
            let agent = agent.as_ref()?;
            effective_model(agent, model.as_deref()).map(|model| model.name.clone())
        })
    };
    let chosen = Memo::new(move |_| {
        let own = picker.config.with(|config| config.effort.clone());
        levels.with(|levels| effort::current(levels, own.as_deref()).map(|now| now.id.clone()))
    });
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.ctrl_key() || event.meta_key() || event.alt_key() {
            return;
        }
        let key = event.key();
        match key.as_str() {
            "ArrowDown" => crate::ui::step_focus(".model-levels [role=radio]", 1),
            "ArrowUp" => crate::ui::step_focus(".model-levels [role=radio]", -1),
            "ArrowLeft" => on_left.run(()),
            _ if key.chars().count() == 1 && key != " " => {
                let letter = key.to_lowercase();
                let found = levels.with_untracked(|levels| {
                    levels
                        .iter()
                        .position(|level| level.label.to_lowercase().starts_with(&letter))
                });
                let Some(at) = found else { return };
                focus_first(&format!(".model-levels [data-at=\"{at}\"]"));
            }
            _ => return,
        }
        event.prevent_default();
    };
    view! {
        <div class="model-column">
            <header>
                <span>{move || if levels.with(Vec::is_empty) { "Options" } else { "Effort" }}</span>
                <span class="model-of" dir="auto">{name}</span>
            </header>
            <div class="model-levels" role="radiogroup" aria-label="Effort" on:keydown=on_key>
                {move || levels.get().into_iter().enumerate().map(|(at, level)| {
                    let id = level.id.clone();
                    let is_on = {
                        let id = id.clone();
                        Memo::new(move |_| chosen.with(|chosen| chosen.as_ref() == Some(&id)))
                    };
                    view! {
                        <button
                            type="button" class="model-row" role="radio" data-at=at.to_string()
                            aria-checked=move || if is_on.get() { "true" } else { "false" }
                            tabindex=move || {
                                let first = at == 0 && chosen.with(Option::is_none);
                                if is_on.get() || first { "0" } else { "-1" }
                            }
                            data-tip=level.description.clone()
                            on:click=move |_| picker.choose_effort(id.clone())
                        >
                            <span class="model-name">{level.label.clone()}</span>
                            {level.default.then(|| view! { <small>"Default"</small> })}
                            <Show when=move || is_on.get()>
                                <span class="model-check"><Glyph icon=Icon::Check/></span>
                            </Show>
                        </button>
                    }
                }).collect_view()}
                <Show when=move || levels.with(Vec::is_empty)>
                    <p class="picker-empty">"No effort levels"</p>
                </Show>
            </div>
            <Show when=move || picker.can_plan()>
                <div class="model-plan">
                    <Switch
                        label="Plan first"
                        checked=Signal::derive(move || picker.config.with(|config| config.plan))
                        on_change=move |plan: bool| picker.set_plan(plan)
                    />
                </div>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver, ModelInfo};

    fn agent(id: &str, models: &[&str], default: Option<&str>) -> AgentInfo {
        AgentInfo {
            id: id.into(),
            name: id.to_uppercase(),
            driver: Driver::Claude,
            status: AgentStatus::Ready,
            version: None,
            models: models
                .iter()
                .map(|model| ModelInfo {
                    id: (*model).into(),
                    name: model.to_uppercase(),
                    description: None,
                    efforts: Vec::new(),
                    context_window: None,
                })
                .collect(),
            default_model: default.map(Into::into),
            commands: Vec::new(),
            capabilities: Capabilities::default(),
        }
    }

    fn star(agent: &str, model: &str) -> FavoriteModel {
        FavoriteModel {
            agent: agent.into(),
            model: model.into(),
        }
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.name.as_str()).collect()
    }

    #[test]
    fn a_tab_shows_the_models_of_its_agent() {
        let agents = [agent("a", &["x", "y"], Some("y")), agent("b", &["z"], None)];
        let of = |id: &str| rows(&agents, &Tab::Agent(id.into()), "", &[]);
        assert_eq!(names(&of("a")), ["X", "Y"]);
        // The agent does not say what it runs by default: that is a choice of its own.
        assert_eq!(names(&of("b")), ["Default", "Z"]);
        assert!(of("gone").is_empty());
    }

    #[test]
    fn favorites_keep_their_order_and_lose_what_is_gone() {
        let agents = [agent("a", &["x", "y"], Some("x")), agent("b", &["z"], None)];
        let stars = [star("b", "z"), star("a", "gone"), star("a", "x")];
        let found = rows(&agents, &Tab::Favorites, "", &stars);
        assert_eq!(names(&found), ["Z", "X"]);
        assert!(found.iter().all(|row| row.favorite));
        assert!(rows(&agents, &Tab::Favorites, "", &[]).is_empty());
    }

    #[test]
    fn a_search_looks_everywhere_whatever_the_tab() {
        let agents = [
            agent("a", &["opus"], Some("opus")),
            agent("b", &["co/opal"], None),
        ];
        let found = rows(&agents, &Tab::Favorites, " op ", &[]);
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|row| row.group.is_empty()));
        assert!(rows(&agents, &Tab::Favorites, "zzz", &[]).is_empty());
    }

    #[test]
    fn an_agent_that_is_not_ready_shows_why_its_models_are_off() {
        let mut off = agent("a", &["x"], Some("x"));
        off.status = AgentStatus::SignedOut {
            hint: String::new(),
        };
        let found = rows(&[off], &Tab::Agent("a".into()), "", &[]);
        assert_eq!(found[0].off.as_deref(), Some("Signed out"));
    }

    #[test]
    fn four_hundred_models_come_in_groups_that_fold() {
        let ids: Vec<String> = (0..400)
            .map(|n| format!("{}/m{n}", ["meta", "google"][n % 2]))
            .collect();
        let mut models: Vec<&str> = ids.iter().map(String::as_str).collect();
        models.push("local");
        let agents = [agent("a", &models, Some("local"))];
        let all = rows(&agents, &Tab::Agent("a".into()), "", &[]);
        let open = lines(all.clone(), &HashSet::new());
        assert_eq!(open.len(), 403);
        assert!(matches!(&open[0], Line::Model(row) if row.name == "LOCAL"));
        assert_eq!(
            open[1],
            Line::Group {
                name: "google".into(),
                count: 200,
                open: true
            }
        );
        // Each group keeps the order of the agent.
        assert!(matches!(&open[2], Line::Model(row) if row.name == "GOOGLE/M1"));
        let folded = lines(all, &HashSet::from(["google".to_owned()]));
        assert_eq!(folded.len(), 203);
        assert!(lines(Vec::new(), &HashSet::new()).is_empty());
    }

    #[test]
    fn the_model_in_use_is_marked_even_when_it_is_the_default() {
        let agents = [agent("a", &["x", "y"], Some("y"))];
        let found = rows(&agents, &Tab::Agent("a".into()), "", &[]);
        let mut config = RunConfig {
            agent: "a".into(),
            model: None,
            effort: None,
            mode: rustycrew_proto::PermissionMode::Auto,
            plan: false,
        };
        assert!(!is_chosen(&found[0], &config, Some("y")));
        assert!(is_chosen(&found[1], &config, Some("y")));
        config.model = Some("x".into());
        assert!(is_chosen(&found[0], &config, Some("y")));
        config.agent = "b".into();
        assert!(!is_chosen(&found[0], &config, Some("y")));
    }

    #[test]
    fn a_list_goes_round_and_an_empty_one_stays() {
        assert_eq!(around(0, 3, -1), 2);
        assert_eq!(around(2, 3, 1), 0);
        assert_eq!(around(0, 0, 1), 0);
    }
}

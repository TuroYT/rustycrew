//! Agent, model, effort, permission mode and plan. Styles: `styles/composer.css`.
//!
//! What can be chosen comes from `Capabilities` and `ModelInfo`, never from an agent's
//! name: a choice the agent lacks is left out, and the next-best one is explained.

use crate::app::use_app;
use crate::fuzzy;
use crate::ui::{Glyph, Icon, Select, SelectOption};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::{AgentInfo, AgentStatus, ModelInfo, PermissionMode, RunConfig, Settings};
use wasm_bindgen::JsCast;

pub fn status_note(status: &AgentStatus) -> &'static str {
    match status {
        AgentStatus::Ready => "",
        AgentStatus::Checking => "Checking",
        AgentStatus::Missing { .. } => "Not installed",
        AgentStatus::SignedOut { .. } => "Signed out",
        AgentStatus::Error { .. } => "Does not start",
        AgentStatus::Disabled => "Turned off",
    }
}

/// Agents, those that cannot work now greyed out with the reason.
pub fn agent_options(agents: &[AgentInfo]) -> Vec<SelectOption> {
    agents
        .iter()
        .map(|agent| SelectOption {
            hint: status_note(&agent.status).into(),
            disabled: agent.status != AgentStatus::Ready,
            ..SelectOption::new(agent.id.as_str(), &agent.name)
        })
        .collect()
}

/// The company part of an id such as `anthropic/claude-sonnet`, to group a long list.
pub fn model_group(id: &str) -> &str {
    id.split_once('/')
        .map(|(group, _)| group)
        .filter(|group| !group.is_empty())
        .unwrap_or_default()
}

fn model_hint(model: &ModelInfo) -> String {
    let window = model
        .context_window
        .map(|tokens| format!("{} tokens", crate::composer::meter::compact(tokens)));
    let id = (model.id != model.name).then(|| model.id.clone());
    [id, window]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

/// "Default" first, then the models, grouped by the company part of their id when they have
/// one. Ungrouped models come before the groups, which keep the order of the agent.
pub fn model_options(agent: &AgentInfo) -> Vec<SelectOption> {
    let default_name = agent
        .default_model
        .as_deref()
        .and_then(|id| agent.models.iter().find(|model| model.id == id))
        .map_or_else(|| "the agent picks".to_owned(), |model| model.name.clone());
    let mut options = vec![SelectOption {
        hint: format!("Currently {default_name}"),
        ..SelectOption::new("", "Default")
    }];
    let mut models: Vec<&ModelInfo> = agent.models.iter().collect();
    // Stable, so inside a group the agent's own order stays.
    models.sort_by_key(|model| model_group(&model.id));
    options.extend(models.into_iter().map(|model| SelectOption {
        hint: model_hint(model),
        group: model_group(&model.id).to_owned(),
        ..SelectOption::new(&model.id, &model.name)
    }));
    options
}

/// The model a turn will use: the one chosen, else the agent's own.
pub fn effective_model<'a>(agent: &'a AgentInfo, chosen: Option<&str>) -> Option<&'a ModelInfo> {
    let id = chosen.or(agent.default_model.as_deref())?;
    agent.models.iter().find(|model| model.id == id)
}

/// `high` becomes `High`, `xhigh` becomes `Extra high`.
pub fn effort_label(effort: &str) -> String {
    let spaced = match effort {
        "xhigh" => "extra high".to_owned(),
        other => other.replace(['_', '-'], " "),
    };
    let mut chars = spaced.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub fn effort_options(efforts: &[String]) -> Vec<SelectOption> {
    let default = SelectOption {
        hint: "What the agent chooses".into(),
        ..SelectOption::new("", "Default")
    };
    std::iter::once(default)
        .chain(
            efforts
                .iter()
                .map(|effort| SelectOption::new(effort, effort_label(effort))),
        )
        .collect()
}

pub fn mode_options(modes: &[PermissionMode]) -> Vec<SelectOption> {
    modes
        .iter()
        .map(|mode| SelectOption {
            hint: mode.hint().into(),
            ..SelectOption::new(slug(*mode), mode.label())
        })
        .collect()
}

pub fn slug(mode: PermissionMode) -> String {
    format!("{mode:?}")
}

pub fn mode_of(slug_text: &str) -> Option<PermissionMode> {
    PermissionMode::ALL
        .into_iter()
        .find(|mode| slug(*mode) == slug_text)
}

/// The mode a turn will run in: the one chosen when the agent has it, else the safest one
/// it has.
pub fn effective_mode(config: &RunConfig, agent: &AgentInfo) -> PermissionMode {
    let modes = &agent.capabilities.modes;
    if modes.is_empty() || modes.contains(&config.mode) {
        config.mode
    } else if modes.contains(&PermissionMode::Supervised) {
        PermissionMode::Supervised
    } else {
        modes[0]
    }
}

/// Puts a config in line with what an agent can do: a model, effort, mode or plan it does
/// not have is replaced by the default one.
pub fn settle(mut config: RunConfig, agent: &AgentInfo) -> RunConfig {
    if !agent.models.is_empty()
        && config
            .model
            .as_ref()
            .is_some_and(|id| agent.models.iter().all(|model| model.id != *id))
    {
        config.model = None;
    }
    let efforts = effective_model(agent, config.model.as_deref())
        .map(|model| model.efforts.clone())
        .unwrap_or_default();
    if config.effort.as_ref().is_some_and(|e| !efforts.contains(e)) {
        config.effort = None;
    }
    config.mode = effective_mode(&config, agent);
    config.plan &= agent.capabilities.plan;
    config
}

/// The same choices on another agent: its own model, the mode and plan if it has them.
pub fn with_agent(config: &RunConfig, agent: &AgentInfo) -> RunConfig {
    settle(
        RunConfig {
            agent: agent.id.clone(),
            model: None,
            effort: None,
            ..config.clone()
        },
        agent,
    )
}

pub fn with_model(config: &RunConfig, agent: &AgentInfo, model: Option<String>) -> RunConfig {
    settle(
        RunConfig {
            model,
            ..config.clone()
        },
        agent,
    )
}

/// The config of a new thread: what the project asks for, else what was used last, else the
/// server's default. Falls back to the first agent that is ready when that one is not.
pub fn initial_config(
    project: Option<&RunConfig>,
    last: Option<&RunConfig>,
    settings: &Settings,
    agents: &[AgentInfo],
) -> RunConfig {
    let wanted = [project, last]
        .into_iter()
        .flatten()
        .find(|config| {
            agents
                .iter()
                .any(|agent| agent.id == config.agent && agent.status == AgentStatus::Ready)
        })
        .unwrap_or(&settings.default_config);
    let agent = agents
        .iter()
        .find(|agent| agent.id == wanted.agent && agent.status == AgentStatus::Ready)
        .or_else(|| {
            agents
                .iter()
                .find(|agent| agent.status == AgentStatus::Ready)
        });
    match agent {
        Some(agent) if agent.id == wanted.agent => settle(wanted.clone(), agent),
        Some(agent) => with_agent(wanted, agent),
        None => wanted.clone(),
    }
}

/// The model `/model name` means: an exact id or name, else the best fuzzy match.
pub fn find_model<'a>(agent: &'a AgentInfo, query: &str) -> Option<&'a ModelInfo> {
    let query = query.trim();
    let exact = agent.models.iter().find(|model| {
        model.id.eq_ignore_ascii_case(query) || model.name.eq_ignore_ascii_case(query)
    });
    exact.or_else(|| {
        fuzzy::rank(query, agent.models.iter(), |model| {
            format!("{} {}", model.name, model.id)
        })
        .into_iter()
        .next()
        .map(|(model, _)| model)
    })
}

/// The choices of the next turn, as a row of pickers.
#[component]
pub fn Pickers(
    /// What the next turn will use.
    #[prop(into)]
    config: Signal<RunConfig>,
    /// Called with the whole new config when something is chosen.
    #[prop(into)]
    on_change: Callback<RunConfig>,
) -> impl IntoView {
    let app = use_app();
    let agent = Memo::new(move |_| {
        let id = config.with(|config| config.agent.clone());
        app.shell.agent(&id)
    });
    let agents = app.shell.agents;
    let agent_choices = Signal::derive(move || agents.with(|list| agent_options(list)));
    let model_choices = Signal::derive(move || {
        agent
            .get()
            .map(|agent| model_options(&agent))
            .unwrap_or_default()
    });
    let efforts = Memo::new(move |_| {
        let agent = agent.get()?;
        let model = effective_model(&agent, config.with(|c| c.model.clone()).as_deref())?;
        Some(model.efforts.clone()).filter(|efforts| !efforts.is_empty())
    });
    let modes = Memo::new(move |_| {
        agent
            .get()
            .map(|agent| agent.capabilities.modes)
            .unwrap_or_default()
    });
    let can_plan = Memo::new(move |_| agent.get().is_some_and(|a| a.capabilities.plan));
    let mode_value = Signal::derive(move || {
        let config = config.get();
        agent
            .get()
            .map_or(config.mode, |agent| effective_mode(&config, &agent))
    });

    let change_agent = move |id: String| {
        let found =
            agents.with_untracked(|list| list.iter().find(|a| a.id.as_str() == id).cloned());
        if let Some(found) = found {
            on_change.run(with_agent(&config.get_untracked(), &found));
        }
    };
    let change_model = move |id: String| {
        if let Some(agent) = agent.get_untracked() {
            let model = Some(id).filter(|id| !id.is_empty());
            on_change.run(with_model(&config.get_untracked(), &agent, model));
        }
    };
    let change_effort = move |effort: String| {
        let mut next = config.get_untracked();
        next.effort = Some(effort).filter(|effort| !effort.is_empty());
        on_change.run(next);
    };
    let change_mode = move |picked: String| {
        if let Some(mode) = mode_of(&picked) {
            let mut next = config.get_untracked();
            next.mode = mode;
            on_change.run(next);
        }
    };
    let toggle_plan = move || {
        if can_plan.get_untracked() {
            let mut next = config.get_untracked();
            next.plan = !next.plan;
            on_change.run(next);
        }
    };

    let model_box = NodeRef::<html::Span>::new();
    let mode_box = NodeRef::<html::Span>::new();
    let open = |holder: NodeRef<html::Span>| {
        move || {
            let button = holder
                .get_untracked()
                .and_then(|holder| holder.query_selector("button").ok().flatten())
                .and_then(|button| button.dyn_into::<web_sys::HtmlElement>().ok());
            if let Some(button) = button {
                button.click();
            }
        }
    };
    app.commands.on("composer.model", open(model_box));
    app.commands.on("composer.permissions", open(mode_box));
    app.commands.on("composer.plan", move || {
        if can_plan.get_untracked() {
            toggle_plan();
            let on = config.get_untracked().plan;
            app.ui
                .toasts
                .info(if on { "Plan first" } else { "Plan mode off" });
        } else {
            app.ui.toasts.info("This agent has no plan mode");
        }
    });

    view! {
        <span class="composer-picker" data-picker="agent">
            <Select
                label="Agent" quiet=true icon=Icon::Agent placeholder="Agent"
                options=agent_choices
                value=Signal::derive(move || config.with(|c| c.agent.to_string()))
                on_change=change_agent
            />
        </span>
        <span class="composer-picker" data-picker="model" node_ref=model_box>
            <Select
                label="Model" quiet=true placeholder="Model"
                options=model_choices
                value=Signal::derive(move || config.with(|c| c.model.clone().unwrap_or_default()))
                on_change=change_model
            />
        </span>
        {move || efforts.get().map(|efforts| view! {
            <span class="composer-picker" data-picker="effort">
                <Select
                    label="Effort" quiet=true icon=Icon::Speed
                    options=effort_options(&efforts)
                    value=Signal::derive(move || config.with(|c| c.effort.clone().unwrap_or_default()))
                    on_change=change_effort
                />
            </span>
        })}
        {move || (!modes.with(Vec::is_empty)).then(|| view! {
            <span class="composer-picker" data-picker="mode" node_ref=mode_box>
                <Select
                    label="Permission mode" quiet=true icon=Icon::Shield
                    options=Signal::derive(move || mode_options(&modes.get()))
                    value=Signal::derive(move || slug(mode_value.get()))
                    on_change=change_mode
                />
            </span>
        })}
        {move || can_plan.get().then(|| view! {
            <button
                type="button" class="button button-quiet composer-plan"
                aria-pressed=move || if config.with(|c| c.plan) { "true" } else { "false" }
                data-tip="Plan first: the agent proposes a plan and changes nothing until you approve it"
                data-tip-keys=move || app.commands.shortcut("composer.plan")
                on:click=move |_| toggle_plan()
            >
                <Glyph icon=Icon::Steps/>
                "Plan"
            </button>
        })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver};

    fn model(id: &str, name: &str, efforts: &[&str]) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            name: name.into(),
            description: None,
            efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
            context_window: None,
        }
    }

    fn agent(id: &str, status: AgentStatus, models: Vec<ModelInfo>) -> AgentInfo {
        AgentInfo {
            id: id.into(),
            name: id.to_uppercase(),
            driver: Driver::Claude,
            status,
            version: None,
            models,
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities {
                plan: true,
                modes: PermissionMode::ALL.to_vec(),
                ..Capabilities::default()
            },
        }
    }

    fn config(agent: &str) -> RunConfig {
        RunConfig {
            agent: agent.into(),
            model: None,
            effort: None,
            mode: PermissionMode::Supervised,
            plan: false,
        }
    }

    #[test]
    fn efforts_read_as_words() {
        assert_eq!(effort_label("high"), "High");
        assert_eq!(effort_label("xhigh"), "Extra high");
        assert_eq!(effort_label("very_low"), "Very low");
        assert_eq!(effort_label(""), "");
        assert_eq!(effort_label("été"), "Été");
    }

    #[test]
    fn agents_that_cannot_work_are_listed_but_greyed_out() {
        let agents = [
            agent("a", AgentStatus::Ready, vec![]),
            agent(
                "b",
                AgentStatus::Missing {
                    hint: String::new(),
                },
                vec![],
            ),
            agent(
                "c",
                AgentStatus::SignedOut {
                    hint: String::new(),
                },
                vec![],
            ),
        ];
        let options = agent_options(&agents);
        let seen: Vec<_> = options
            .iter()
            .map(|o| (o.hint.as_str(), o.disabled))
            .collect();
        assert_eq!(
            seen,
            [("", false), ("Not installed", true), ("Signed out", true)]
        );
    }

    #[test]
    fn four_hundred_models_come_grouped_and_in_their_own_order() {
        let mut models = Vec::new();
        for n in 0..400 {
            let company = ["anthropic", "openai", "google", "meta"][n % 4];
            models.push(model(
                &format!("{company}/m{n}"),
                &format!("Model {n}"),
                &[],
            ));
        }
        models.push(model("local", "Local", &[]));
        let options = model_options(&agent("a", AgentStatus::Ready, models));
        assert_eq!(options.len(), 402);
        assert_eq!(options[0].value, "");
        // Ungrouped first, then each company together, the agent's order inside.
        assert_eq!(options[1].value, "local");
        assert_eq!(options[1].group, "");
        let groups: Vec<&str> = options[2..].iter().map(|o| o.group.as_str()).collect();
        let mut changes = groups.clone();
        changes.dedup();
        assert_eq!(changes, ["anthropic", "google", "meta", "openai"]);
        assert_eq!(options[2].value, "anthropic/m0");
        assert_eq!(options[3].value, "anthropic/m4");
    }

    #[test]
    fn the_default_option_names_what_it_stands_for() {
        let mut claude = agent("a", AgentStatus::Ready, vec![model("s", "Sonnet", &[])]);
        claude.default_model = Some("s".into());
        assert_eq!(model_options(&claude)[0].hint, "Currently Sonnet");
        claude.default_model = None;
        assert_eq!(model_options(&claude)[0].hint, "Currently the agent picks");
        // An id that is not listed does not break it.
        claude.default_model = Some("ghost".into());
        assert_eq!(model_options(&claude)[0].hint, "Currently the agent picks");
    }

    #[test]
    fn model_hints_show_the_id_and_the_window() {
        let mut sonnet = model("sonnet-4", "Sonnet", &[]);
        sonnet.context_window = Some(200_000);
        assert_eq!(model_hint(&sonnet), "sonnet-4, 200k tokens");
        let plain = model("same", "same", &[]);
        assert_eq!(model_hint(&plain), "");
        assert_eq!(model_group("/x"), "");
        assert_eq!(model_group("a/b/c"), "a");
        assert_eq!(model_group("plain"), "");
    }

    #[test]
    fn a_new_agent_resets_what_does_not_carry_over() {
        let sonnet = model("sonnet", "Sonnet", &["low", "high"]);
        let first = agent("a", AgentStatus::Ready, vec![sonnet]);
        let mut second = agent("b", AgentStatus::Ready, vec![model("gpt", "GPT", &[])]);
        second.capabilities.plan = false;
        second.capabilities.modes = vec![PermissionMode::AcceptEdits, PermissionMode::FullAccess];
        let chosen = RunConfig {
            model: Some("sonnet".into()),
            effort: Some("high".into()),
            mode: PermissionMode::Auto,
            plan: true,
            ..config("a")
        };
        let moved = with_agent(&chosen, &second);
        assert_eq!(moved.agent.as_str(), "b");
        assert_eq!((moved.model, moved.effort), (None, None));
        // Supervised is not offered, so the first offered mode is used.
        assert_eq!(moved.mode, PermissionMode::AcceptEdits);
        assert!(!moved.plan);
        // The same agent keeps everything it has.
        assert_eq!(settle(chosen.clone(), &first), chosen);
    }

    #[test]
    fn a_model_without_the_effort_drops_it() {
        let a = agent(
            "a",
            AgentStatus::Ready,
            vec![model("s", "S", &["low", "high"]), model("h", "H", &[])],
        );
        let chosen = RunConfig {
            model: Some("s".into()),
            effort: Some("high".into()),
            ..config("a")
        };
        assert_eq!(
            with_model(&chosen, &a, Some("s".into())).effort.as_deref(),
            Some("high")
        );
        assert_eq!(with_model(&chosen, &a, Some("h".into())).effort, None);
        // An unknown model is dropped when the agent lists its models.
        assert_eq!(with_model(&chosen, &a, Some("ghost".into())).model, None);
        // When it lists none, the id is trusted.
        let bare = agent("b", AgentStatus::Ready, vec![]);
        assert_eq!(
            with_model(&config("b"), &bare, Some("x".into()))
                .model
                .as_deref(),
            Some("x")
        );
    }

    #[test]
    fn the_default_model_decides_which_efforts_exist() {
        let mut a = agent("a", AgentStatus::Ready, vec![model("s", "S", &["low"])]);
        a.default_model = Some("s".into());
        assert_eq!(effective_model(&a, None).unwrap().id, "s");
        assert!(effective_model(&a, Some("ghost")).is_none());
        let kept = settle(
            RunConfig {
                effort: Some("low".into()),
                ..config("a")
            },
            &a,
        );
        assert_eq!(kept.effort.as_deref(), Some("low"));
    }

    #[test]
    fn a_mode_the_agent_lacks_falls_back_to_supervised() {
        let mut a = agent("a", AgentStatus::Ready, vec![]);
        a.capabilities.modes = vec![PermissionMode::Supervised, PermissionMode::AcceptEdits];
        let wanted = RunConfig {
            mode: PermissionMode::FullAccess,
            ..config("a")
        };
        assert_eq!(effective_mode(&wanted, &a), PermissionMode::Supervised);
        // No modes at all: nothing to correct.
        a.capabilities.modes.clear();
        assert_eq!(effective_mode(&wanted, &a), PermissionMode::FullAccess);
    }

    #[test]
    fn a_new_thread_starts_from_the_project_then_the_last_choice() {
        let settings = Settings::default();
        let agents = [
            agent("claude", AgentStatus::Ready, vec![]),
            agent("codex", AgentStatus::Ready, vec![]),
            agent("gone", AgentStatus::Disabled, vec![]),
        ];
        let project = config("codex");
        let last = config("claude");
        let pick = |p: Option<&RunConfig>, l: Option<&RunConfig>| {
            initial_config(p, l, &settings, &agents).agent.to_string()
        };
        assert_eq!(pick(Some(&project), Some(&last)), "codex");
        assert_eq!(pick(None, Some(&last)), "claude");
        assert_eq!(pick(None, None), "claude");
        // A choice that cannot work now is skipped.
        let broken = config("gone");
        assert_eq!(pick(Some(&broken), Some(&project)), "codex");
        assert_eq!(pick(Some(&broken), None), "claude");
    }

    #[test]
    fn with_no_agent_ready_the_default_stays_so_the_notice_can_explain() {
        let settings = Settings::default();
        let down = [agent(
            "claude",
            AgentStatus::Missing {
                hint: String::new(),
            },
            vec![],
        )];
        let got = initial_config(None, None, &settings, &down);
        assert_eq!(got.agent.as_str(), "claude");
        assert_eq!(
            initial_config(None, None, &settings, &[]),
            settings.default_config
        );
        // Only another agent is ready: use it.
        let other = [
            agent(
                "claude",
                AgentStatus::SignedOut {
                    hint: String::new(),
                },
                vec![],
            ),
            agent("codex", AgentStatus::Ready, vec![]),
        ];
        assert_eq!(
            initial_config(None, None, &settings, &other).agent.as_str(),
            "codex"
        );
    }

    #[test]
    fn a_typed_model_name_finds_its_model() {
        let a = agent(
            "a",
            AgentStatus::Ready,
            vec![
                model("claude-opus-4", "Opus 4", &[]),
                model("claude-sonnet-4", "Sonnet 4", &[]),
            ],
        );
        assert_eq!(find_model(&a, "sonnet 4").unwrap().id, "claude-sonnet-4");
        assert_eq!(find_model(&a, " OPUS ").unwrap().id, "claude-opus-4");
        assert_eq!(
            find_model(&a, "claude-sonnet-4").unwrap().id,
            "claude-sonnet-4"
        );
        assert!(find_model(&a, "gemini").is_none());
        assert!(find_model(&agent("b", AgentStatus::Ready, vec![]), "x").is_none());
    }
}

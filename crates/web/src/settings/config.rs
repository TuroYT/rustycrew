//! Picking an agent, a model and a permission mode: the defaults of new threads, of a
//! project, and of a schedule that starts threads.

use crate::app::use_app;
use crate::ui::{Segmented, Select, SelectOption, Switch};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{
    AgentId, AgentInfo, AgentSettings, AgentStatus, EffortInfo, PermissionMode, RunConfig,
};
use std::collections::BTreeMap;

/// The value that stands for "let the agent pick".
const AGENT_CHOICE: &str = "";

/// Agents that can start a thread, plus `current` so that a choice that has since been
/// disabled stays visible instead of silently changing.
pub fn agent_options(agents: &[AgentInfo], current: Option<&AgentId>) -> Vec<SelectOption> {
    let mut options: Vec<SelectOption> = agents
        .iter()
        .filter(|agent| {
            Some(&agent.id) == current
                || !matches!(
                    agent.status,
                    AgentStatus::Disabled | AgentStatus::Missing { .. }
                )
        })
        .map(|agent| SelectOption::new(agent.id.as_str(), agent.name.clone()))
        .collect();
    if let Some(current) = current.filter(|c| !options.iter().any(|o| o.value == c.as_str())) {
        options.push(SelectOption::new(current.as_str(), current.as_str()));
    }
    options
}

/// The models an agent lists, then those added in its settings, then the agent's own pick.
pub fn model_options(
    agent: Option<&AgentInfo>,
    settings: &BTreeMap<AgentId, AgentSettings>,
    current: Option<&str>,
) -> Vec<SelectOption> {
    let mut options = vec![SelectOption::new(
        AGENT_CHOICE,
        t!("Agent's default", "Choix de l’agent"),
    )];
    if let Some(agent) = agent {
        for model in &agent.models {
            let mut option = SelectOption::new(model.id.clone(), model.name.clone());
            option.hint = model.description.clone().unwrap_or_default();
            options.push(option);
        }
        let extra = settings.get(&agent.id).map(|s| s.extra_models.as_slice());
        for id in extra.unwrap_or_default() {
            if !options.iter().any(|option| option.value == *id) {
                options.push(SelectOption::new(id.clone(), id.clone()));
            }
        }
    }
    if let Some(current) = current.filter(|c| !options.iter().any(|o| o.value == *c)) {
        // Chosen under another name, such as `opus`.
        let known = agent.and_then(|agent| agent.model(current));
        let name = known.map_or(current, |model| &model.name);
        options.push(SelectOption::new(current, name));
    }
    options
}

/// The modes an agent offers. All of them when it says nothing.
pub fn modes_for(agent: Option<&AgentInfo>) -> Vec<PermissionMode> {
    match agent.map(|agent| &agent.capabilities.modes) {
        Some(modes) if !modes.is_empty() => PermissionMode::ALL
            .into_iter()
            .filter(|mode| modes.contains(mode))
            .collect(),
        _ => PermissionMode::ALL.to_vec(),
    }
}

/// The configuration after switching to `agent`: its model and effort belong to the
/// previous agent and go, a mode it lacks becomes the safest one, plan mode only stays
/// if the agent has it.
pub fn switch_agent(config: &RunConfig, agent: &AgentInfo) -> RunConfig {
    let modes = modes_for(Some(agent));
    RunConfig {
        agent: agent.id.clone(),
        model: None,
        effort: None,
        mode: if modes.contains(&config.mode) {
            config.mode
        } else {
            PermissionMode::Supervised
        },
        plan: config.plan && agent.capabilities.plan,
        options: Default::default(),
    }
}

/// Reasoning levels of the chosen model.
pub fn efforts_of(agent: Option<&AgentInfo>, model: Option<&str>) -> Vec<EffortInfo> {
    agent.map(|agent| agent.efforts(model)).unwrap_or_default()
}

fn mode_choices(modes: &[PermissionMode]) -> Vec<(PermissionMode, &'static str)> {
    modes.iter().map(|&mode| (mode, mode.label())).collect()
}

/// Agent, model, reasoning effort, permission mode and plan mode of one `RunConfig`.
#[component]
pub fn ConfigPicker(
    #[prop(into)] value: Signal<RunConfig>,
    #[prop(into)] on_change: Callback<RunConfig>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let app = use_app();
    let agent = Memo::new(move |_| value.with(|config| app.shell.agent(&config.agent)));
    let agents = Signal::derive(move || {
        let current = value.with(|config| config.agent.clone());
        app.shell
            .agents
            .with(|agents| agent_options(agents, Some(&current)))
    });
    let models = Signal::derive(move || {
        let current = value.with(|config| config.model.clone());
        agent.with(|agent| {
            app.shell.settings.with(|settings| {
                model_options(agent.as_ref(), &settings.agents, current.as_deref())
            })
        })
    });
    let efforts = Memo::new(move |_| {
        value.with(|config| agent.with(|agent| efforts_of(agent.as_ref(), config.model.as_deref())))
    });
    let pick_agent = move |id: String| {
        let current = value.get_untracked();
        let id = AgentId::new(id);
        let next = match app.shell.agent_untracked(&id) {
            Some(agent) => switch_agent(&current, &agent),
            None => RunConfig {
                agent: id,
                ..current
            },
        };
        on_change.run(next);
    };
    let pick_model = move |model: String| {
        let mut next = value.get_untracked();
        next.model = (!model.is_empty()).then_some(model);
        next.effort = None;
        next.options.clear();
        on_change.run(next);
    };
    let pick_effort = move |effort: String| {
        let mut next = value.get_untracked();
        next.effort = (!effort.is_empty()).then_some(effort);
        on_change.run(next);
    };
    view! {
        <div class="config-picker">
            <div class="config-row">
                <span class="setting-label">{t!("Agent", "Agent")}</span>
                <Select
                    options=agents label={t!("Agent", "Agent")} disabled
                    value=Signal::derive(move || value.with(|c| c.agent.to_string()))
                    on_change=pick_agent
                />
            </div>
            <div class="config-row">
                <span class="setting-label">{t!("Model", "Modèle")}</span>
                <Select
                    options=models label={t!("Model", "Modèle")} disabled
                    value=Signal::derive(move || value.with(|c| c.model.clone().unwrap_or_default()))
                    on_change=pick_model
                />
            </div>
            <Show when=move || !efforts.with(Vec::is_empty)>
                <div class="config-row">
                    <span class="setting-label">{t!("Reasoning effort", "Effort de raisonnement")}</span>
                    <Select
                        label={t!("Reasoning effort", "Effort de raisonnement")} disabled
                        options=Signal::derive(move || {
                            let mut options = vec![SelectOption::new("", t!("Model's default", "Choix du modèle"))];
                            options.extend(efforts.get().into_iter().map(|e| SelectOption::new(e.id, e.label)));
                            options
                        })
                        value=Signal::derive(move || value.with(|c| c.effort.clone().unwrap_or_default()))
                        on_change=pick_effort
                    />
                </div>
            </Show>
            <div class="config-row">
                <div>
                    <span class="setting-label">{t!("Permissions", "Autorisations")}</span>
                    <p class="note">{move || value.with(|c| c.mode).hint()}</p>
                </div>
                // Rebuilt when the agent changes, since each agent offers its own modes.
                {move || {
                    let modes = agent.with(|agent| modes_for(agent.as_ref()));
                    view! {
                        <Segmented
                            label={t!("Permissions", "Autorisations")} options=mode_choices(&modes) disabled
                            value=Signal::derive(move || value.with(|c| c.mode))
                            on_change=move |mode| {
                                let mut next = value.get_untracked();
                                next.mode = mode;
                                on_change.run(next);
                            }
                        />
                    }
                }}
            </div>
            <Show when=move || agent.with(|a| a.as_ref().is_some_and(|a| a.capabilities.plan))>
                <Switch
                    label={t!("Plan first", "Planifier d’abord")} hint={t!("The agent proposes a plan and changes nothing until you approve it.", "L’agent propose un plan et ne change rien tant que vous ne l’avez pas approuvé.")}
                    checked=Signal::derive(move || value.with(|c| c.plan)) disabled
                    on_change=move |plan| {
                        let mut next = value.get_untracked();
                        next.plan = plan;
                        on_change.run(next);
                    }
                />
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver, ModelInfo};

    fn agent(id: &str, status: AgentStatus, modes: Vec<PermissionMode>, plan: bool) -> AgentInfo {
        AgentInfo {
            id: id.into(),
            name: id.to_uppercase(),
            driver: Driver::Acp,
            status,
            version: None,
            models: vec![ModelInfo {
                id: "m1".into(),
                name: "M1".into(),
                description: None,
                efforts: vec![EffortInfo::new("low"), EffortInfo::new("high")],
                aliases: Vec::new(),
                legacy: false,
                options: Vec::new(),
            }],
            default_model: Some("m1".into()),
            commands: vec![],
            capabilities: Capabilities {
                modes,
                plan,
                ..Capabilities::default()
            },
        }
    }

    fn config(agent: &str, mode: PermissionMode) -> RunConfig {
        RunConfig {
            agent: agent.into(),
            model: Some("m1".into()),
            effort: Some("high".into()),
            mode,
            plan: true,
            options: Default::default(),
        }
    }

    #[test]
    fn unusable_agents_are_hidden_unless_chosen() {
        let missing = AgentStatus::Missing {
            hint: String::new(),
        };
        let agents = [
            agent("a", AgentStatus::Ready, vec![], false),
            agent("b", missing.clone(), vec![], false),
            agent("c", AgentStatus::Disabled, vec![], false),
            agent(
                "d",
                AgentStatus::SignedOut {
                    hint: String::new(),
                },
                vec![],
                false,
            ),
        ];
        let ids = |current: &str| -> Vec<String> {
            agent_options(&agents, Some(&current.into()))
                .into_iter()
                .map(|o| o.value)
                .collect()
        };
        assert_eq!(ids("a"), ["a", "d"]);
        assert_eq!(ids("b"), ["a", "b", "d"]);
        assert_eq!(ids("gone"), ["a", "d", "gone"]);
        assert_eq!(agent_options(&[], Some(&"x".into())).len(), 1);
        let without = agent_options(&agents, None);
        assert_eq!(without.len(), 2);
    }

    #[test]
    fn models_come_from_the_agent_then_its_settings_and_keep_the_current_one() {
        let info = agent("a", AgentStatus::Ready, vec![], false);
        let mut settings = BTreeMap::new();
        settings.insert(
            AgentId::new("a"),
            AgentSettings {
                extra_models: vec!["x1".into(), "m1".into()],
                ..AgentSettings::default()
            },
        );
        let values = |current: Option<&str>| -> Vec<String> {
            model_options(Some(&info), &settings, current)
                .into_iter()
                .map(|o| o.value)
                .collect()
        };
        assert_eq!(values(None), ["", "m1", "x1"]);
        assert_eq!(values(Some("x1")), ["", "m1", "x1"]);
        assert_eq!(values(Some("old")), ["", "m1", "x1", "old"]);
        assert_eq!(model_options(None, &settings, None).len(), 1);
    }

    #[test]
    fn switching_agent_drops_what_belonged_to_the_old_one() {
        let limited = agent(
            "b",
            AgentStatus::Ready,
            vec![PermissionMode::Supervised],
            false,
        );
        let next = switch_agent(&config("a", PermissionMode::FullAccess), &limited);
        assert_eq!(next.agent.as_str(), "b");
        assert_eq!((next.model, next.effort), (None, None));
        assert_eq!(next.mode, PermissionMode::Supervised);
        assert!(!next.plan);
        let open = agent("c", AgentStatus::Ready, vec![], true);
        let kept = switch_agent(&config("a", PermissionMode::Auto), &open);
        assert_eq!(kept.mode, PermissionMode::Auto);
        assert!(kept.plan);
    }

    #[test]
    fn modes_follow_the_agent_in_catalog_order() {
        let both = vec![PermissionMode::Auto, PermissionMode::Supervised];
        let info = agent("a", AgentStatus::Ready, both, false);
        assert_eq!(
            modes_for(Some(&info)),
            [PermissionMode::Supervised, PermissionMode::Auto]
        );
        assert_eq!(modes_for(None).len(), 4);
    }

    #[test]
    fn efforts_use_the_chosen_model_or_the_agents_default() {
        let info = agent("a", AgentStatus::Ready, vec![], false);
        let ids = |model| -> Vec<String> {
            let efforts = efforts_of(Some(&info), model).into_iter();
            efforts.map(|effort| effort.id).collect()
        };
        assert_eq!(ids(None), ["low", "high"]);
        assert_eq!(ids(Some("m1")), ["low", "high"]);
        assert_eq!(ids(Some("other")), ["low", "high"], "it may have them");
        assert!(efforts_of(None, None).is_empty());
    }
}

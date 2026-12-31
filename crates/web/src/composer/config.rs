//! What the next turn uses: agent, model, effort, permission mode and plan.
//!
//! What can be chosen comes from `Capabilities` and `ModelInfo`, never from an agent's name.

use crate::fuzzy;
use rustycrew_i18n::{common, t};
use rustycrew_proto::{
    AgentInfo, AgentStatus, ModelInfo, ModelOption, PermissionMode, RunConfig, Settings,
};

pub fn status_note(status: &AgentStatus) -> &'static str {
    match status {
        AgentStatus::Ready => "",
        AgentStatus::Checking => t!("Checking", "Vérification"),
        AgentStatus::Missing { .. } => t!("Not installed", "Non installé"),
        AgentStatus::SignedOut { .. } => t!("Signed out", "Déconnecté"),
        AgentStatus::Error { .. } => t!("Does not start", "Ne démarre pas"),
        AgentStatus::Disabled => t!("Turned off", "Désactivé"),
        AgentStatus::Unknown => common::UNKNOWN_STATE.get(),
    }
}

/// The company part of an id such as `anthropic/claude-sonnet`, to group a long list.
pub fn model_group(id: &str) -> &str {
    id.split_once('/')
        .map(|(group, _)| group)
        .filter(|group| !group.is_empty())
        .unwrap_or_default()
}

/// The model a turn will use: the one chosen, else the agent's own.
pub fn effective_model<'a>(agent: &'a AgentInfo, chosen: Option<&str>) -> Option<&'a ModelInfo> {
    agent.model(chosen.or(agent.default_model.as_deref())?)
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

/// Puts a config in line with what an agent can do: an effort, option, mode or plan it does
/// not have is replaced by the default one, and another name of a model by its own. A model
/// that is not listed stays, since the agent may still run it.
pub fn settle(mut config: RunConfig, agent: &AgentInfo) -> RunConfig {
    if let Some(known) = config.model.as_deref().and_then(|id| agent.model(id)) {
        config.model = Some(known.id.clone());
    }
    let model = effective_model(agent, config.model.as_deref());
    let efforts = agent.efforts(config.model.as_deref());
    config
        .effort
        .take_if(|chosen| efforts.iter().all(|effort| effort.id != *chosen));
    let options = model.map_or(&[][..], |model| &model.options);
    config.options.retain(|id, value| {
        let option = options.iter().find(|option| option.id == *id);
        option.is_some_and(|option| option.accepts(value))
    });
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
            options: Default::default(),
            ..config.clone()
        },
        agent,
    )
}

/// The same with another value for an option of the model.
pub fn with_option(config: &RunConfig, option: &ModelOption, value: String) -> RunConfig {
    let mut config = config.clone();
    if value == option.default {
        config.options.remove(&option.id);
    } else {
        config.options.insert(option.id.clone(), value);
    }
    config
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
    let named = |model: &&ModelInfo| model.name.eq_ignore_ascii_case(query);
    let exact = agent
        .model(query)
        .or_else(|| agent.models.iter().find(named));
    exact.or_else(|| {
        fuzzy::rank(query, agent.models.iter(), |model| {
            format!("{} {}", model.name, model.id)
        })
        .into_iter()
        .next()
        .map(|(model, _)| model)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver, EffortInfo};

    fn model(id: &str, name: &str, efforts: &[&str]) -> ModelInfo {
        ModelInfo {
            name: name.into(),
            efforts: efforts.iter().copied().map(EffortInfo::new).collect(),
            ..ModelInfo::new(id)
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
            options: Default::default(),
        }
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
    fn only_options_of_the_model_are_kept() {
        let switch = ModelOption {
            id: "fast".into(),
            label: "Fast".into(),
            description: None,
            choices: Vec::new(),
            default: ModelOption::OFF.into(),
        };
        let mut quick = model("quick", "Quick", &[]);
        quick.options.push(switch.clone());
        quick.aliases.push("q".into());
        let a = agent("a", AgentStatus::Ready, vec![quick, model("s", "S", &[])]);
        let on = with_option(&config("a"), &switch, ModelOption::ON.into());
        let kept = with_model(&on, &a, Some("q".into()));
        assert_eq!(kept.model.as_deref(), Some("quick"), "by its own id");
        assert_eq!(kept.options, on.options);
        assert!(with_model(&on, &a, Some("s".into())).options.is_empty());
        let wrong = with_option(&config("a"), &switch, "maybe".into());
        let settled = with_model(&wrong, &a, Some("quick".into()));
        assert!(settled.options.is_empty());
        // The default needs no word.
        assert_eq!(with_option(&on, &switch, "off".into()), config("a"));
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
        // An unknown model stays, with a level that the others have.
        let ghost = with_model(&chosen, &a, Some("ghost".into()));
        assert_eq!(ghost.model.as_deref(), Some("ghost"));
        assert_eq!(ghost.effort.as_deref(), Some("high"));
        let gone = RunConfig {
            effort: Some("ultrathink".into()),
            ..chosen
        };
        assert_eq!(with_model(&gone, &a, Some("ghost".into())).effort, None);
        assert_eq!(with_model(&gone, &a, Some("s".into())).effort, None);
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
    fn an_effort_stays_when_nobody_knows_the_default_model() {
        let listed = vec![model("s", "S", &["low", "high"])];
        let mut a = agent("a", AgentStatus::Ready, listed);
        let chosen = |effort: &str| RunConfig {
            effort: Some(effort.into()),
            ..config("a")
        };
        for default in [None, Some("house-big[1m]".to_owned())] {
            a.default_model = default;
            assert_eq!(settle(chosen("high"), &a), chosen("high"));
            assert_eq!(settle(chosen("gone"), &a).effort, None);
        }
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

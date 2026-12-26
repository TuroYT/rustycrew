//! What the next turn uses: agent, model, effort, permission mode and plan.
//!
//! What can be chosen comes from `Capabilities` and `ModelInfo`, never from an agent's name.

use crate::fuzzy;
use rustycrew_proto::{AgentInfo, AgentStatus, ModelInfo, PermissionMode, RunConfig, Settings};

pub fn status_note(status: &AgentStatus) -> &'static str {
    match status {
        AgentStatus::Ready => "",
        AgentStatus::Checking => "Checking",
        AgentStatus::Missing { .. } => "Not installed",
        AgentStatus::SignedOut { .. } => "Signed out",
        AgentStatus::Error { .. } => "Does not start",
        AgentStatus::Disabled => "Turned off",
        AgentStatus::Unknown => "Unknown state",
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
    let id = chosen.or(agent.default_model.as_deref())?;
    agent.models.iter().find(|model| model.id == id)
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
    if config
        .effort
        .as_ref()
        .is_some_and(|chosen| efforts.iter().all(|e| e.id != *chosen))
    {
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

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver, EffortInfo};

    fn model(id: &str, name: &str, efforts: &[&str]) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            name: name.into(),
            description: None,
            efforts: efforts.iter().copied().map(EffortInfo::new).collect(),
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

//! The agents this server can run: built-in ones merged with the user's settings.

use crate::Shared;
use futures_util::{Stream, StreamExt, stream::FuturesUnordered};
use rustycrew_agents::{Launch, capabilities, probe::Probe};
use rustycrew_proto::*;
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

struct BuiltIn {
    id: &'static str,
    name: &'static str,
    driver: Driver,
    command: &'static str,
    args: &'static [&'static str],
}

/// Listed in this order, before the user's own agents.
const BUILT_IN: [BuiltIn; 4] = [
    BuiltIn {
        id: "claude",
        name: "Claude Code",
        driver: Driver::Claude,
        command: "claude",
        args: &[],
    },
    BuiltIn {
        id: "codex",
        name: "Codex",
        driver: Driver::Codex,
        command: "codex",
        args: &[],
    },
    BuiltIn {
        id: "opencode",
        name: "OpenCode",
        driver: Driver::Acp,
        command: "opencode",
        args: &["acp"],
    },
    BuiltIn {
        id: "gemini",
        name: "Gemini CLI",
        driver: Driver::Acp,
        command: "gemini",
        args: &["--acp"],
    },
];

pub struct Catalog {
    agents: Mutex<Vec<Agent>>,
    /// Refreshes run one after the other, so the last settings always win.
    refreshing: tokio::sync::Mutex<()>,
}

/// An agent as the settings describe it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Definition {
    id: AgentId,
    name: String,
    driver: Driver,
    command: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    extra_models: Vec<String>,
    enabled: bool,
    /// Why it cannot run as configured.
    problem: Option<&'static str>,
}

struct Agent {
    definition: Definition,
    /// `None` until the first probe ends.
    probe: Option<Probe>,
    learned: Learned,
}

/// What a live session told us. It knows more than a probe, and later probes keep it.
#[derive(Default)]
struct Learned {
    models: Option<Vec<ModelInfo>>,
    commands: Option<Vec<SlashCommand>>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self::new()
    }
}

impl Catalog {
    pub fn new() -> Self {
        let agents = definitions(&Settings::default())
            .into_iter()
            .map(Agent::new)
            .collect();
        Self {
            agents: Mutex::new(agents),
            refreshing: tokio::sync::Mutex::default(),
        }
    }

    fn agents(&self) -> MutexGuard<'_, Vec<Agent>> {
        self.agents.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Last known state. Never waits for a probe.
    pub fn list(&self) -> Vec<AgentInfo> {
        self.agents().iter().map(Agent::info).collect()
    }

    pub fn get(&self, id: &AgentId) -> Option<AgentInfo> {
        let agents = self.agents();
        let agent = agents.iter().find(|agent| agent.definition.id == *id)?;
        Some(agent.info())
    }

    /// How to start this agent with the current settings. `None` when it is unknown,
    /// disabled or incomplete.
    pub fn launch(&self, id: &AgentId, settings: &Settings) -> Option<Launch> {
        definitions(settings)
            .into_iter()
            .find(|definition| definition.id == *id)?
            .launch()
    }

    /// Probes every enabled agent concurrently and publishes changes as they arrive.
    pub async fn refresh(&self, app: &Shared) -> Vec<AgentInfo> {
        let _turn = self.refreshing.lock().await;
        let settings = match app.store.settings().await {
            Ok(settings) => settings,
            Err(error) => {
                tracing::error!("could not read the agent settings: {error}");
                return self.list();
            }
        };
        let definitions = definitions(&settings);
        self.change(app, |agents| apply(agents, definitions.clone()));

        let mut probes = probe_all(&definitions);
        while let Some((id, probe)) = probes.next().await {
            self.change(app, |agents| record(agents, &id, probe));
        }
        self.list()
    }

    /// Models and commands seen by a live session, richer than the probe.
    pub fn learn(
        &self,
        app: &Shared,
        id: &AgentId,
        models: Option<Vec<ModelInfo>>,
        commands: Option<Vec<SlashCommand>>,
    ) {
        self.change(app, |agents| {
            if let Some(agent) = agents.iter_mut().find(|a| a.definition.id == *id) {
                agent.learned.update(models, commands);
            }
        });
    }

    /// Publishes the list if `edit` changed what clients see. The lock is held until
    /// then, so clients receive the changes in the order they were made.
    fn change(&self, app: &Shared, edit: impl FnOnce(&mut Vec<Agent>)) {
        let mut agents = self.agents();
        let before: Vec<_> = agents.iter().map(Agent::info).collect();
        edit(&mut agents);
        let after: Vec<_> = agents.iter().map(Agent::info).collect();
        if before != after {
            app.hub.shell(ShellChange::Agents { agents: after });
        }
    }
}

impl Learned {
    /// An empty model list is a session that had nothing to say, not an agent without models.
    fn update(&mut self, models: Option<Vec<ModelInfo>>, commands: Option<Vec<SlashCommand>>) {
        if let Some(models) = models.filter(|models| !models.is_empty()) {
            self.models = Some(models);
        }
        if let Some(commands) = commands {
            self.commands = Some(commands);
        }
    }
}

/// The state of every agent, found out without a server.
pub async fn check(settings: &Settings) -> Vec<AgentInfo> {
    let definitions = definitions(settings);
    let mut agents: Vec<_> = definitions.iter().cloned().map(Agent::new).collect();
    let mut probes = probe_all(&definitions);
    while let Some((id, probe)) = probes.next().await {
        record(&mut agents, &id, probe);
    }
    agents.iter().map(Agent::info).collect()
}

fn probe_all(definitions: &[Definition]) -> impl Stream<Item = (AgentId, Probe)> + Unpin {
    definitions
        .iter()
        .filter_map(|definition| Some((definition.id.clone(), definition.launch()?)))
        .map(async |(id, launch)| (id, rustycrew_agents::probe::probe(&launch).await))
        .collect::<FuturesUnordered<_>>()
}

fn record(agents: &mut [Agent], id: &AgentId, probe: Probe) {
    if let Some(agent) = agents.iter_mut().find(|agent| agent.definition.id == *id) {
        agent.probe = Some(probe);
    }
}

/// Keeps what is known about agents that still start the same way.
fn apply(agents: &mut Vec<Agent>, definitions: Vec<Definition>) {
    let mut old = std::mem::take(agents);
    *agents = definitions
        .into_iter()
        .map(|definition| {
            let same = old
                .iter()
                .position(|agent| agent.definition.starts_like(&definition));
            match same {
                Some(index) => Agent {
                    definition,
                    ..old.swap_remove(index)
                },
                None => Agent::new(definition),
            }
        })
        .collect();
}

fn definitions(settings: &Settings) -> Vec<Definition> {
    let built_in = BUILT_IN
        .iter()
        .map(|agent| agent.with(settings.agents.get(&AgentId::new(agent.id))));
    let custom = settings
        .agents
        .iter()
        .filter(|(id, _)| BUILT_IN.iter().all(|agent| agent.id != id.as_str()))
        .map(|(id, custom)| Definition::custom(id, custom));
    built_in.chain(custom).collect()
}

fn non_empty(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty())
}

impl BuiltIn {
    fn with(&self, user: Option<&AgentSettings>) -> Definition {
        let default = AgentSettings::default();
        let user = user.unwrap_or(&default);
        let mut args: Vec<_> = self.args.iter().map(|arg| (*arg).to_owned()).collect();
        args.extend(user.args.iter().cloned());
        Definition {
            id: AgentId::new(self.id),
            name: non_empty(&user.name).unwrap_or(self.name).into(),
            driver: self.driver,
            command: non_empty(&user.command).unwrap_or(self.command).into(),
            args,
            env: user.env.clone(),
            extra_models: user.extra_models.clone(),
            enabled: user.enabled,
            problem: None,
        }
    }
}

impl Definition {
    fn custom(id: &AgentId, user: &AgentSettings) -> Self {
        let problem = match (user.driver, non_empty(&user.command)) {
            (None, _) => Some("Choose the protocol this agent speaks in Settings."),
            (_, None) => Some("Set the command that starts this agent in Settings."),
            _ => None,
        };
        Self {
            id: id.clone(),
            name: non_empty(&user.name).unwrap_or(id.as_str()).into(),
            driver: user.driver.unwrap_or(Driver::Acp),
            command: user.command.trim().into(),
            args: user.args.clone(),
            env: user.env.clone(),
            extra_models: user.extra_models.clone(),
            enabled: user.enabled,
            problem,
        }
    }

    fn launch(&self) -> Option<Launch> {
        (self.enabled && self.problem.is_none()).then(|| Launch {
            driver: self.driver,
            command: self.command.clone(),
            args: self.args.clone(),
            env: self.env.clone(),
        })
    }

    /// Whether what is known about `self` still holds for `other`.
    fn starts_like(&self, other: &Self) -> bool {
        let how = |d: &Self| (d.enabled, d.problem);
        how(self) == how(other)
            && (&self.id, self.driver, &self.command, &self.args, &self.env)
                == (
                    &other.id,
                    other.driver,
                    &other.command,
                    &other.args,
                    &other.env,
                )
    }
}

impl Agent {
    fn new(definition: Definition) -> Self {
        Self {
            definition,
            probe: None,
            learned: Learned::default(),
        }
    }

    fn info(&self) -> AgentInfo {
        let definition = &self.definition;
        let probe = self.probe.as_ref();
        let status = if !definition.enabled {
            AgentStatus::Disabled
        } else if let Some(problem) = definition.problem {
            AgentStatus::Error {
                message: problem.into(),
            }
        } else {
            probe.map_or(AgentStatus::Checking, |probe| probe.status.clone())
        };
        let commands = &self.learned.commands;
        AgentInfo {
            id: definition.id.clone(),
            name: definition.name.clone(),
            driver: definition.driver,
            status,
            version: probe.and_then(|probe| probe.version.clone()),
            models: self.models(),
            default_model: probe.and_then(|probe| probe.default_model.clone()),
            commands: commands
                .as_ref()
                .or(probe.map(|probe| &probe.commands))
                .cloned()
                .unwrap_or_default(),
            capabilities: capabilities(definition.driver),
        }
    }

    fn models(&self) -> Vec<ModelInfo> {
        let probed = self.probe.as_ref().map(|probe| &probe.models);
        let known = self.learned.models.as_ref().or(probed);
        let mut models = known.cloned().unwrap_or_default();
        for id in &self.definition.extra_models {
            if let Some(id) = non_empty(id)
                && models.iter().all(|model| model.id != id)
            {
                models.push(ModelInfo {
                    id: id.into(),
                    name: id.into(),
                    description: None,
                    efforts: Vec::new(),
                    context_window: None,
                });
            }
        }
        models
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            name: id.to_uppercase(),
            description: None,
            efforts: Vec::new(),
            context_window: None,
        }
    }

    fn ready(models: &[&str]) -> Probe {
        Probe {
            status: AgentStatus::Ready,
            version: Some("1.0".into()),
            models: models.iter().copied().map(model).collect(),
            default_model: None,
            commands: Vec::new(),
        }
    }

    fn settings(agents: Vec<(&str, AgentSettings)>) -> Settings {
        Settings {
            agents: agents.into_iter().map(|(id, a)| (id.into(), a)).collect(),
            ..Settings::default()
        }
    }

    fn launch(id: &str, settings: &Settings) -> Option<Launch> {
        Catalog::new().launch(&id.into(), settings)
    }

    #[test]
    fn built_in_agents_start_without_settings() {
        let none = Settings::default();
        let started: Vec<_> = Catalog::new()
            .list()
            .iter()
            .map(|agent| {
                assert_eq!(agent.status, AgentStatus::Checking);
                let launch = launch(agent.id.as_str(), &none).unwrap();
                format!("{} {}", launch.command, launch.args.join(" "))
            })
            .collect();
        assert_eq!(
            started,
            ["claude ", "codex ", "opencode acp", "gemini --acp"]
        );
        assert!(launch("unknown", &none).is_none());
    }

    #[test]
    fn overrides_keep_what_they_leave_empty() {
        let settings = settings(vec![(
            "opencode",
            AgentSettings {
                command: " /opt/oc ".into(),
                args: vec!["--x".into()],
                // Ignored for a built-in agent
                driver: Some(Driver::Claude),
                ..AgentSettings::default()
            },
        )]);
        let launch = launch("opencode", &settings).unwrap();
        assert_eq!(launch.command, "/opt/oc");
        assert_eq!(launch.args, ["acp", "--x"]);
        assert_eq!(launch.driver, Driver::Acp);
        assert_eq!(definitions(&settings)[2].name, "OpenCode");
    }

    #[test]
    fn custom_agents_need_a_protocol_and_a_command() {
        let complete = AgentSettings {
            driver: Some(Driver::Acp),
            command: "goose".into(),
            ..AgentSettings::default()
        };
        let settings = settings(vec![
            ("a-good", complete.clone()),
            (
                "b-no-driver",
                AgentSettings {
                    driver: None,
                    ..complete.clone()
                },
            ),
            (
                "c-no-command",
                AgentSettings {
                    command: " ".into(),
                    ..complete.clone()
                },
            ),
            (
                "d-off",
                AgentSettings {
                    enabled: false,
                    ..complete
                },
            ),
        ]);
        let mut agents = Vec::new();
        apply(&mut agents, definitions(&settings));
        let statuses: Vec<_> = agents[4..].iter().map(|a| a.info().status).collect();
        assert_eq!(statuses[0], AgentStatus::Checking);
        assert!(
            matches!(&statuses[1], AgentStatus::Error { message } if message.contains("protocol"))
        );
        assert!(
            matches!(&statuses[2], AgentStatus::Error { message } if message.contains("command"))
        );
        assert_eq!(statuses[3], AgentStatus::Disabled);
        assert!(launch("a-good", &settings).is_some());
        for id in ["b-no-driver", "c-no-command", "d-off"] {
            assert!(launch(id, &settings).is_none(), "{id}");
        }
        assert_eq!(agents[4].info().name, "a-good");
    }

    #[test]
    fn a_change_of_settings_forgets_only_what_it_made_wrong() {
        let mut agents = Vec::new();
        apply(&mut agents, definitions(&Settings::default()));
        for agent in &mut agents {
            agent.probe = Some(ready(&["m"]));
        }
        let renamed = AgentSettings {
            name: "Mine".into(),
            ..AgentSettings::default()
        };
        let moved = AgentSettings {
            command: "/new/codex".into(),
            ..AgentSettings::default()
        };
        apply(
            &mut agents,
            definitions(&settings(vec![("claude", renamed), ("codex", moved)])),
        );
        let infos: Vec<_> = agents.iter().map(Agent::info).collect();
        assert_eq!(infos[0].name, "Mine");
        assert_eq!(infos[0].status, AgentStatus::Ready);
        assert_eq!(infos[1].status, AgentStatus::Checking);
        assert_eq!(infos[2].status, AgentStatus::Ready);
    }

    #[test]
    fn learned_models_beat_probed_ones_and_extra_models_stay() {
        let extra = AgentSettings {
            extra_models: vec!["mine".into(), "live".into(), " ".into()],
            ..AgentSettings::default()
        };
        let mut agent = Agent::new(definitions(&settings(vec![("claude", extra)])).remove(0));
        let ids = |agent: &Agent| -> Vec<String> {
            agent.info().models.into_iter().map(|m| m.id).collect()
        };
        assert_eq!(ids(&agent), ["mine", "live"]);
        agent.probe = Some(ready(&["probed"]));
        assert_eq!(ids(&agent), ["probed", "mine", "live"]);
        agent.learned.update(Some(vec![model("live")]), None);
        assert_eq!(ids(&agent), ["live", "mine"]);
        agent.learned.update(Some(Vec::new()), Some(Vec::new()));
        agent.probe = Some(ready(&["probed again"]));
        assert_eq!(ids(&agent), ["live", "mine"]);
    }
}

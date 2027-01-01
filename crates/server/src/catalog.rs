//! The agents this server can run: built-in ones merged with the user's settings.

use crate::Shared;
use crate::util::lock;
use futures_util::{Stream, StreamExt, stream::FuturesUnordered};
use rustycrew_agents::{
    Launch, capabilities,
    models::{self, Native},
    probe::Probe,
};
use rustycrew_proto::*;
use rustycrew_store::{KnownAgent, Store};
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard},
    time::Duration,
};
use tokio::{sync::Notify, time::timeout};

/// A little longer than a probe of settings that were just saved, after one that still runs.
const ANSWER_LIMIT: Duration = Duration::from_secs(45);

struct BuiltIn {
    id: &'static str,
    name: &'static str,
    driver: Driver,
    command: &'static str,
    args: &'static [&'static str],
}

/// Listed in this order, before the user's own agents.
const BUILT_IN: [BuiltIn; 5] = [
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
    BuiltIn {
        id: COPILOT,
        name: "GitHub Copilot",
        driver: Driver::Acp,
        command: "copilot",
        args: &["--acp"],
    },
];

/// Became built in after people had added it by hand under this id.
const COPILOT: &str = "copilot";

pub struct Catalog {
    agents: Mutex<Vec<Agent>>,
    /// Refreshes run one after the other, so the last settings always win.
    refreshing: tokio::sync::Mutex<()>,
    /// An agent was probed.
    answered: Notify,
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
    /// What it offered before this server started, shown until it answers.
    known: Option<KnownAgent>,
}

/// What a live session told us. One of an ACP agent knows more than a probe, which looks from an
/// empty folder.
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
        Self {
            agents: Mutex::new(agents(definitions(&Settings::default()))),
            refreshing: tokio::sync::Mutex::default(),
            answered: Notify::new(),
        }
    }

    fn agents(&self) -> MutexGuard<'_, Vec<Agent>> {
        lock(&self.agents)
    }

    /// Last known state. Never waits for a probe.
    pub fn list(&self) -> Vec<AgentInfo> {
        infos(&self.agents())
    }

    /// The agents of these settings that can be started, also those saved a moment ago, which
    /// the list only shows once they are looked at.
    pub fn startable(&self, settings: &Settings) -> Vec<(AgentId, Launch, AgentStatus)> {
        let agents = self.agents();
        let one = |definition: Definition| {
            let status = status(&agents, &definition);
            Some((definition.id.clone(), definition.launch()?, status))
        };
        definitions(settings).into_iter().filter_map(one).collect()
    }

    /// Waits until these agents were looked at with these settings, but not for ever.
    pub async fn answers(&self, settings: &Settings, ids: &[AgentId]) {
        let mut wanted = definitions(settings);
        wanted.retain(|definition| ids.contains(&definition.id) && definition.launch().is_some());
        let all = async {
            loop {
                let answered = self.answered.notified();
                tokio::pin!(answered);
                // Before looking, or an answer in between would be missed.
                answered.as_mut().enable();
                if self.have_answered(&wanted) {
                    return;
                }
                answered.await;
            }
        };
        let _ = timeout(ANSWER_LIMIT, all).await;
    }

    fn have_answered(&self, wanted: &[Definition]) -> bool {
        let agents = self.agents();
        let is_open = |one: &Definition| status(&agents, one) == AgentStatus::Checking;
        !wanted.iter().any(is_open)
    }

    pub fn get(&self, id: &AgentId) -> Option<AgentInfo> {
        Some(find(&self.agents(), id)?.info())
    }

    /// What to ask the agent of `config` for.
    pub fn native(&self, config: &RunConfig) -> Native {
        match find(&self.agents(), &config.agent) {
            Some(agent) => agent.native(config),
            None => Native {
                model: config.model.clone(),
                effort: config.effort.clone(),
                ..Native::default()
            },
        }
    }

    /// Takes up what the agents offered the last time, so that a chosen model has its name
    /// before they answer again.
    pub async fn recall(&self, store: &Store) -> rustycrew_store::Result<()> {
        let definitions = definitions(&store.settings().await?);
        let known = store.known_agents().await?;
        let mut agents = self.agents();
        apply(&mut agents, definitions);
        for agent in agents.iter_mut() {
            let same = |known: &&KnownAgent| agent.definition.is_known_as(known);
            agent.known = known.iter().find(same).cloned();
        }
        Ok(())
    }

    /// How to start this agent with the current settings. `None` when it is unknown,
    /// disabled or incomplete.
    pub fn launch(&self, id: &AgentId, settings: &Settings) -> Option<Launch> {
        launch(id, settings)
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
            self.answered.notify_waiters();
        }
        let known = self.agents().iter().filter_map(Agent::to_keep).collect();
        if let Err(error) = app.store.known_agents_save(known).await {
            tracing::warn!("could not keep the models of the agents: {error}");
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
            if let Some(agent) = agents.iter_mut().find(|agent| agent.definition.id == *id) {
                agent.learned.update(models, commands);
            }
        });
    }

    /// Publishes the list if `edit` changed what clients see. The lock is held until
    /// then, so clients receive the changes in the order they were made.
    fn change(&self, app: &Shared, edit: impl FnOnce(&mut Vec<Agent>)) {
        let mut agents = self.agents();
        let before = infos(&agents);
        edit(&mut agents);
        let after = infos(&agents);
        if before != after {
            app.hub.shell(ShellChange::Agents { agents: after });
        }
    }
}

fn agents(definitions: Vec<Definition>) -> Vec<Agent> {
    definitions.into_iter().map(Agent::new).collect()
}

fn find<'a>(agents: &'a [Agent], id: &AgentId) -> Option<&'a Agent> {
    agents.iter().find(|agent| agent.definition.id == *id)
}

/// What is known of an agent that starts exactly like this.
fn status(agents: &[Agent], definition: &Definition) -> AgentStatus {
    find(agents, &definition.id)
        .filter(|agent| agent.definition.starts_like(definition))
        .map_or(AgentStatus::Checking, Agent::status)
}

fn infos(agents: &[Agent]) -> Vec<AgentInfo> {
    agents.iter().map(Agent::info).collect()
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
    let mut agents = agents(definitions.clone());
    let mut probes = probe_all(&definitions);
    while let Some((id, probe)) = probes.next().await {
        record(&mut agents, &id, probe);
    }
    infos(&agents)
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

pub fn is_built_in(id: &str) -> bool {
    BUILT_IN.iter().any(|agent| agent.id == id)
}

/// Every agent of these settings with the way it starts, also those that are turned off or
/// not set up.
pub(crate) fn described(settings: &Settings) -> Vec<(AgentId, Launch)> {
    let all = definitions(settings).into_iter();
    all.map(|one| {
        let launch = Launch {
            driver: one.driver,
            command: one.command,
            args: one.args,
            env: one.env,
        };
        (one.id, launch)
    })
    .collect()
}

/// Whether these settings are enough to start the agent.
pub fn can_start(id: &AgentId, settings: &Settings) -> bool {
    launch(id, settings).is_some()
}

fn launch(id: &AgentId, settings: &Settings) -> Option<Launch> {
    let mut all = definitions(settings).into_iter();
    all.find(|definition| definition.id == *id)?.launch()
}

fn definitions(settings: &Settings) -> Vec<Definition> {
    let built_in = BUILT_IN.iter().map(|agent| {
        let user = settings.agents.get(&AgentId::new(agent.id));
        match user {
            // The user's own entry from before: only such an entry names a protocol.
            Some(own) if agent.id == COPILOT && own.driver.is_some() => {
                Definition::custom(&AgentId::new(agent.id), own)
            }
            _ => agent.with(user),
        }
    });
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

    fn is_known_as(&self, known: &KnownAgent) -> bool {
        (&self.id, self.driver, &self.command, &self.args)
            == (&known.id, known.driver, &known.command, &known.args)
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
            known: None,
        }
    }

    /// What to remember of it for the next start: the last word of an agent that is not
    /// ready now is still the best there is.
    fn to_keep(&self) -> Option<KnownAgent> {
        let ready = self.probe.as_ref()?.status == AgentStatus::Ready;
        let (models, default) = self.offered();
        if !ready || models.is_empty() {
            return self.known.clone();
        }
        let definition = &self.definition;
        Some(KnownAgent {
            id: definition.id.clone(),
            driver: definition.driver,
            command: definition.command.clone(),
            args: definition.args.clone(),
            models: models.to_vec(),
            default_model: default.map(str::to_owned),
        })
    }

    /// The models of the agent itself and the one it runs without a choice, both from the same
    /// answer. Claude Code and Codex tell a probe as much as a session, and a session may have
    /// begun before an update.
    fn offered(&self) -> (&[ModelInfo], Option<&str>) {
        let probe = self.probe.as_ref();
        let probe = probe.map(|probe| (&probe.models[..], probe.default_model.as_deref()));
        let probed = probe.filter(|(models, _)| !models.is_empty());
        let known = self.known.as_ref();
        let known = known.map(|known| (&known.models[..], known.default_model.as_deref()));
        let own = probed.or(known).or(probe).unwrap_or_default();
        match &self.learned.models {
            Some(learned) if probed.is_none() || self.definition.driver == Driver::Acp => {
                let is_listed = |id: &&str| ModelInfo::find(learned, id).is_some();
                (learned, own.1.filter(is_listed))
            }
            _ => own,
        }
    }

    /// The models to choose from: those of the agent, then those the user added.
    fn models(&self) -> Vec<ModelInfo> {
        let (own, _) = self.offered();
        let mut all = own.to_vec();
        for id in &self.definition.extra_models {
            if let Some(id) = non_empty(id)
                && !all.iter().any(|model| model.is(id))
            {
                all.push(models::typed(self.definition.driver, own, id));
            }
        }
        all
    }

    fn native(&self, config: &RunConfig) -> Native {
        let (own, default) = self.offered();
        models::native(self.definition.driver, own, default, config)
    }

    fn status(&self) -> AgentStatus {
        if !self.definition.enabled {
            return AgentStatus::Disabled;
        }
        if let Some(problem) = self.definition.problem {
            return AgentStatus::Error {
                message: problem.into(),
            };
        }
        let probe = self.probe.as_ref();
        probe.map_or(AgentStatus::Checking, |probe| probe.status.clone())
    }

    fn info(&self) -> AgentInfo {
        let definition = &self.definition;
        let probe = self.probe.as_ref();
        let commands = &self.learned.commands;
        AgentInfo {
            id: definition.id.clone(),
            name: definition.name.clone(),
            driver: definition.driver,
            status: self.status(),
            version: probe.and_then(|probe| probe.version.clone()),
            models: self.models(),
            default_model: self.offered().1.map(str::to_owned),
            commands: commands
                .as_ref()
                .or(probe.map(|probe| &probe.commands))
                .cloned()
                .unwrap_or_default(),
            capabilities: capabilities(definition.driver),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str) -> ModelInfo {
        ModelInfo {
            name: id.to_uppercase(),
            ..ModelInfo::new(id)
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

    /// One that says itself which models it has.
    fn opencode(user: AgentSettings) -> Agent {
        Agent::new(definitions(&settings(vec![("opencode", user)])).remove(2))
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
            [
                "claude ",
                "codex ",
                "opencode acp",
                "gemini --acp",
                "copilot --acp",
            ]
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
        let statuses: Vec<_> = agents[5..].iter().map(|a| a.info().status).collect();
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
        assert_eq!(agents[5].info().name, "a-good");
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
    fn a_model_keeps_its_name_until_the_agent_answers_again() {
        let mut before = opencode(AgentSettings::default());
        assert_eq!(before.to_keep(), None, "nothing is known yet");
        before.probe = Some(Probe {
            default_model: Some("haiku".into()),
            ..ready(&["haiku"])
        });
        let kept = before.to_keep().expect("it answered");

        let mut after = Agent::new(before.definition.clone());
        assert!(after.definition.is_known_as(&kept));
        after.known = Some(kept.clone());
        let shown = after.info();
        assert_eq!(shown.status, AgentStatus::Checking);
        assert_eq!(shown.models[0].name, "HAIKU");
        assert_eq!(shown.default_model.as_deref(), Some("haiku"));

        // Signed out: the name stays, and is still there at the next start.
        after.probe = Some(Probe {
            status: AgentStatus::SignedOut { hint: "x".into() },
            ..ready(&[])
        });
        assert_eq!(after.info().models[0].name, "HAIKU");
        assert_eq!(after.to_keep(), Some(kept.clone()));

        after.probe = Some(ready(&["opus"]));
        assert_eq!(after.info().models[0].name, "OPUS");
        assert_eq!(after.info().default_model, None);

        let moved = Definition {
            command: "/opt/claude".into(),
            ..after.definition
        };
        assert!(!moved.is_known_as(&kept));
    }

    #[test]
    fn learned_models_beat_probed_ones_and_extra_models_stay() {
        let extra = AgentSettings {
            extra_models: vec!["mine".into(), "live".into(), " ".into()],
            ..AgentSettings::default()
        };
        let mut agent = opencode(extra);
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

    #[test]
    fn the_models_of_an_updated_program_replace_those_of_a_session() {
        let ids = |agent: &Agent| -> Vec<String> {
            agent.info().models.into_iter().map(|m| m.id).collect()
        };
        for at in [0, 1] {
            let mut agent = Agent::new(definitions(&Settings::default()).remove(at));
            agent.learned.update(Some(vec![model("old")]), None);
            assert_eq!(ids(&agent), ["old"], "nothing else is known");
            agent.probe = Some(Probe {
                default_model: Some("new".into()),
                ..ready(&["new"])
            });
            agent.learned.update(Some(vec![model("old")]), None);
            assert_eq!(ids(&agent), ["new"]);
            let kept = agent.to_keep().expect("it answered");
            assert_eq!(kept.models, agent.info().models);
            assert_eq!(kept.default_model.as_deref(), Some("new"));
        }
        // The default of one list says nothing about another one.
        let mut agent = opencode(AgentSettings::default());
        agent.probe = Some(Probe {
            default_model: Some("probed".into()),
            ..ready(&["probed"])
        });
        agent.learned.update(Some(vec![model("live")]), None);
        assert_eq!(agent.info().default_model, None);
        agent
            .learned
            .update(Some(vec![model("live"), model("probed")]), None);
        assert_eq!(agent.info().default_model.as_deref(), Some("probed"));
    }

    #[test]
    fn a_copilot_that_was_added_by_hand_starts_as_the_user_wrote_it() {
        let own = AgentSettings {
            driver: Some(Driver::Acp),
            command: "npx".into(),
            args: vec!["@github/copilot".into(), "--acp".into()],
            ..AgentSettings::default()
        };
        let all = definitions(&settings(vec![("copilot", own)]));
        let found: Vec<_> = all
            .iter()
            .filter(|one| one.id.as_str() == "copilot")
            .collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].command, "npx");
        assert_eq!(found[0].args, ["@github/copilot", "--acp"]);

        // A change to the built-in one keeps its argument.
        let token = AgentSettings {
            env: BTreeMap::from([("COPILOT_GITHUB_TOKEN".into(), "x".into())]),
            ..AgentSettings::default()
        };
        let launch = launch("copilot", &settings(vec![("copilot", token)])).unwrap();
        assert_eq!(
            (launch.command.as_str(), launch.args),
            ("copilot", vec!["--acp".to_owned()])
        );
    }

    #[test]
    fn claude_runs_what_is_shown_and_a_typed_model_has_its_levels() {
        let user = AgentSettings {
            extra_models: vec!["claude-next".into(), "opus".into()],
            ..AgentSettings::default()
        };
        let mut agent = Agent::new(definitions(&settings(vec![("claude", user)])).remove(0));
        let config = Settings::default().default_config;
        assert_eq!(agent.native(&config).model, None, "not asked yet");
        assert_eq!(agent.info().default_model, None);

        let opus = ModelInfo {
            aliases: vec!["opus".into()],
            efforts: vec![EffortInfo::new("low"), EffortInfo::new("max")],
            ..model("claude-opus-5-6")
        };
        agent.probe = Some(Probe {
            models: vec![opus],
            default_model: Some("claude-opus-5-6".into()),
            ..ready(&[])
        });
        let shown = agent.info();
        let ids: Vec<_> = shown.models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["claude-opus-5-6", "claude-next"]);
        assert_eq!(shown.default_model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(agent.native(&config).model, None, "left to the program");
        assert_eq!(shown.models[1].efforts.len(), 2);

        let ask = |model: &str, effort: &str| {
            let native = agent.native(&RunConfig {
                model: Some(model.into()),
                effort: Some(effort.into()),
                ..config.clone()
            });
            (native.model.unwrap(), native.effort)
        };
        let max = Some("max".to_owned());
        assert_eq!(
            ask("claude-next", "max"),
            ("claude-next".into(), max.clone())
        );
        assert_eq!(ask("claude-gone", "max"), ("claude-gone".into(), max));
        assert_eq!(ask("opus", "ultrathink"), ("claude-opus-5-6".into(), None));
    }
}

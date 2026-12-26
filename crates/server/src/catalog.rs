//! The agents this server can run: built-in ones merged with the user's settings.

mod fresh;

use crate::Shared;
use fresh::{Miss, Rounds};
use futures_util::{Stream, StreamExt, stream::FuturesUnordered};
use rustycrew_agents::{
    Launch, capabilities,
    models::{Manifest, Native, Offer, Reported},
    probe::Probe,
};
use rustycrew_proto::*;
use rustycrew_store::{KnownAgent, Store, StoreError};
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::Notify,
    time::{Instant, sleep_until, timeout},
};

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
    state: Mutex<State>,
    /// Refreshes run one after the other, so the last settings always win.
    refreshing: tokio::sync::Mutex<()>,
    /// Looks at once at what is published.
    look: Notify,
    /// An agent was probed.
    answered: Notify,
}

struct State {
    agents: Vec<Agent>,
    manifest: Manifest,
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
    published: Option<Published>,
}

/// The newest version of a program.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Published {
    version: String,
    update: String,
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
        Self {
            state: Mutex::new(State::new(definitions(&Settings::default()))),
            refreshing: tokio::sync::Mutex::default(),
            look: Notify::new(),
            answered: Notify::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Last known state. Never waits for a probe.
    pub fn list(&self) -> Vec<AgentInfo> {
        self.state().infos()
    }

    /// The agents of these settings that can be started, also those saved a moment ago, which
    /// the list only shows once they are looked at.
    pub fn startable(&self, settings: &Settings) -> Vec<(AgentId, Launch, AgentStatus)> {
        let state = self.state();
        let one = |definition: Definition| {
            let status = state.status(&definition);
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
        let state = self.state();
        let is_open = |one: &Definition| state.status(one) == AgentStatus::Checking;
        !wanted.iter().any(is_open)
    }

    pub fn get(&self, id: &AgentId) -> Option<AgentInfo> {
        let state = self.state();
        Some(state.agent(id)?.info(&state.manifest))
    }

    /// What to ask the agent of `config` for.
    pub fn native(&self, config: &RunConfig) -> Native {
        let state = self.state();
        match state.agent(&config.agent) {
            Some(agent) => agent.native(&state.manifest, config),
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
        let mut state = self.state();
        apply(&mut state.agents, definitions);
        for agent in &mut state.agents {
            let same = |known: &&KnownAgent| agent.definition.is_known_as(known);
            agent.known = known.iter().find(same).cloned();
        }
        Ok(())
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
        self.change(app, |state| apply(&mut state.agents, definitions.clone()));

        let mut probes = probe_all(&definitions);
        while let Some((id, probe)) = probes.next().await {
            self.change(app, |state| record(&mut state.agents, &id, probe));
            self.answered.notify_waiters();
        }
        let known = self
            .state()
            .agents
            .iter()
            .filter_map(Agent::to_keep)
            .collect();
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
        self.change(app, |state| {
            let mut agents = state.agents.iter_mut();
            if let Some(agent) = agents.find(|agent| agent.definition.id == *id) {
                agent.learned.update(models, commands);
            }
        });
    }

    /// Publishes the list if `edit` changed what clients see. The lock is held until
    /// then, so clients receive the changes in the order they were made.
    fn change(&self, app: &Shared, edit: impl FnOnce(&mut State)) {
        let mut state = self.state();
        let before = state.infos();
        edit(&mut state);
        let after = state.infos();
        if before != after {
            app.hub.shell(ShellChange::Agents { agents: after });
        }
    }

    /// Looks for newer versions and models as long as the server runs.
    pub async fn follow_published(&self, app: &Shared) {
        if fresh::is_offline() {
            return;
        }
        let mut rounds = Rounds::default();
        loop {
            if let Err(error) = self.look(app, &mut rounds).await {
                tracing::warn!("cannot read what may be looked for: {error}");
            }
            tokio::select! {
                () = sleep_until(rounds.next(Instant::now())) => {}
                () = self.look.notified() => rounds = Rounds::default(),
            }
        }
    }

    /// To be called when the settings change what may be looked for, or where.
    pub fn look_again(&self) {
        self.look.notify_one();
    }

    /// Asks the addresses whose turn it is.
    async fn look(&self, app: &Shared, rounds: &mut Rounds) -> Result<(), StoreError> {
        let settings = app.store.settings().await?;
        if !settings.agent_updates {
            self.change(app, |state| {
                state.manifest = Manifest::bundled();
                state.agents.iter_mut().for_each(|a| a.published = None);
            });
            return Ok(());
        }
        let home = &app.config.home;
        let now = Instant::now();
        let newest = async {
            if !rounds.is_due(fresh::MODELS, now) {
                return None;
            }
            let remembered = fresh::remembered(home);
            self.take_manifest(app, remembered);
            let read = fresh::manifest(home).await;
            Some((fresh::MODELS, read.map(|new| self.take_manifest(app, new))))
        };
        let mut versions = definitions(&settings)
            .into_iter()
            .filter_map(|definition| {
                let source = fresh::source(&definition.launch()?)?;
                rounds
                    .is_due(source.latest, now)
                    .then_some((definition, source))
            })
            .map(async |(definition, source)| {
                let read = fresh::latest(&source).await;
                let (address, update) = (source.latest, source.update);
                let publish = |version| {
                    let published = Published { version, update };
                    self.change(app, |state| publish(state, &definition, published));
                };
                (address, read.map(publish))
            })
            .collect::<FuturesUnordered<_>>();
        let versions = async {
            let mut all = Vec::new();
            while let Some(one) = versions.next().await {
                all.push(one);
            }
            all
        };
        let (models, versions) = tokio::join!(newest, versions);
        for (address, read) in models.into_iter().chain(versions) {
            if let Err(error) = &read {
                tracing::debug!("could not look for newer models and versions: {error}");
            }
            let was_reached = !matches!(read, Err(Miss::Unreached(_)));
            rounds.note(address, was_reached, now);
        }
        Ok(())
    }

    fn take_manifest(&self, app: &Shared, manifest: Manifest) {
        self.change(app, |state| {
            if manifest.is_newer_than(&state.manifest) {
                state.manifest = manifest;
            }
        });
    }
}

impl State {
    fn new(definitions: Vec<Definition>) -> Self {
        Self {
            agents: definitions.into_iter().map(Agent::new).collect(),
            manifest: Manifest::bundled(),
        }
    }

    fn agent(&self, id: &AgentId) -> Option<&Agent> {
        self.agents.iter().find(|agent| agent.definition.id == *id)
    }

    /// What is known of an agent that starts exactly like this.
    fn status(&self, definition: &Definition) -> AgentStatus {
        self.agent(&definition.id)
            .filter(|agent| agent.definition.starts_like(definition))
            .map_or(AgentStatus::Checking, Agent::status)
    }

    fn infos(&self) -> Vec<AgentInfo> {
        let info = |agent: &Agent| agent.info(&self.manifest);
        self.agents.iter().map(info).collect()
    }
}

/// Unless the settings name another program by now.
fn publish(state: &mut State, definition: &Definition, published: Published) {
    let mut agents = state.agents.iter_mut();
    if let Some(agent) = agents.find(|agent| agent.definition.starts_like(definition)) {
        agent.published = Some(published);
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
    let mut state = State::new(definitions.clone());
    let mut probes = probe_all(&definitions);
    while let Some((id, probe)) = probes.next().await {
        record(&mut state.agents, &id, probe);
    }
    state.infos()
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
            published: None,
        }
    }

    /// What to remember of it for the next start: the last word of an agent that is not
    /// ready now is still the best there is.
    fn to_keep(&self) -> Option<KnownAgent> {
        let ready = self.probe.as_ref()?.status == AgentStatus::Ready;
        let models = self.offered()?;
        if !ready || models.is_empty() {
            return self.known.clone();
        }
        let definition = &self.definition;
        Some(KnownAgent {
            id: definition.id.clone(),
            driver: definition.driver,
            command: definition.command.clone(),
            args: definition.args.clone(),
            models: models.clone(),
            default_model: self.default_model(),
        })
    }

    /// The probe has an answer, or there is only the one from before the restart.
    fn default_model(&self) -> Option<String> {
        match self.probe.as_ref() {
            Some(probe) if !probe.models.is_empty() => probe.default_model.clone(),
            _ => self.known.as_ref()?.default_model.clone(),
        }
    }

    /// The models of the agent itself, from who knows best.
    fn offered(&self) -> Option<&Vec<ModelInfo>> {
        let probed = self.probe.as_ref().map(|probe| &probe.models);
        let known = self.known.as_ref().map(|known| &known.models);
        self.learned
            .models
            .as_ref()
            .or(probed.filter(|models| !models.is_empty()))
            .or(known)
    }

    fn version(&self) -> Option<&str> {
        self.probe.as_ref()?.version.as_deref()
    }

    /// The models to choose from. `default` is what [`Agent::default_model`] says.
    fn offer(&self, manifest: &Manifest, default: Option<&str>) -> Offer {
        let mut offer = manifest.offer(self.definition.driver, self.reported(default));
        for id in &self.definition.extra_models {
            if let Some(id) = non_empty(id)
                && !offer.models.iter().any(|model| model.is(id))
            {
                offer.models.push(ModelInfo::new(id));
            }
        }
        offer
    }

    fn reported<'a>(&'a self, default: Option<&'a str>) -> Reported<'a> {
        Reported {
            version: self.version(),
            models: self.offered().map_or(&[], Vec::as_slice),
            default,
        }
    }

    fn native(&self, manifest: &Manifest, config: &RunConfig) -> Native {
        let default = self.default_model();
        let offer = self.offer(manifest, default.as_deref());
        let reported = self.reported(default.as_deref());
        manifest.native(self.definition.driver, reported, &offer, config)
    }

    /// Nothing when the installed version is the newest and runs every model.
    fn update(&self, waiting: Vec<WaitingModel>) -> Option<AgentUpdate> {
        let installed = version_numbers(self.version()?);
        let published = self.published.as_ref();
        let newer = published.filter(|new| version_numbers(&new.version) > installed);
        (newer.is_some() || !waiting.is_empty()).then(|| AgentUpdate {
            latest: newer.map(|new| new.version.clone()),
            command: published.map(|new| new.update.clone()),
            waiting,
        })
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

    fn info(&self, manifest: &Manifest) -> AgentInfo {
        let definition = &self.definition;
        let probe = self.probe.as_ref();
        let commands = &self.learned.commands;
        let offer = self.offer(manifest, self.default_model().as_deref());
        AgentInfo {
            id: definition.id.clone(),
            name: definition.name.clone(),
            driver: definition.driver,
            status: self.status(),
            version: probe.and_then(|probe| probe.version.clone()),
            models: offer.models,
            default_model: offer.default,
            commands: commands
                .as_ref()
                .or(probe.map(|probe| &probe.commands))
                .cloned()
                .unwrap_or_default(),
            capabilities: capabilities(definition.driver),
            update: self.update(offer.waiting),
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

    fn info(agent: &Agent) -> AgentInfo {
        agent.info(&Manifest::bundled())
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
        let statuses: Vec<_> = agents[4..].iter().map(|a| info(a).status).collect();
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
        assert_eq!(info(&agents[4]).name, "a-good");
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
        let infos: Vec<_> = agents.iter().map(info).collect();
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
        let shown = info(&after);
        assert_eq!(shown.status, AgentStatus::Checking);
        assert_eq!(shown.models[0].name, "HAIKU");
        assert_eq!(shown.default_model.as_deref(), Some("haiku"));

        // Signed out: the name stays, and is still there at the next start.
        after.probe = Some(Probe {
            status: AgentStatus::SignedOut { hint: "x".into() },
            ..ready(&[])
        });
        assert_eq!(info(&after).models[0].name, "HAIKU");
        assert_eq!(after.to_keep(), Some(kept.clone()));

        after.probe = Some(ready(&["opus"]));
        assert_eq!(info(&after).models[0].name, "OPUS");
        assert_eq!(info(&after).default_model, None);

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
            info(agent).models.into_iter().map(|m| m.id).collect()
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
    fn claude_runs_what_is_shown_and_says_what_waits_for_an_update() {
        let mut agent = Agent::new(definitions(&Settings::default()).remove(0));
        let manifest = Manifest::bundled();
        let config = Settings::default().default_config;
        assert_eq!(
            agent.native(&manifest, &config).model,
            None,
            "not asked yet"
        );
        assert_eq!(info(&agent).update, None);

        let probe = |version: &str| Probe {
            version: Some(version.into()),
            default_model: Some("opus".into()),
            ..ready(&["opus"])
        };
        agent.probe = Some(probe("99.0.0"));
        let shown = info(&agent);
        assert_eq!(shown.default_model, agent.native(&manifest, &config).model);
        assert!(shown.models.iter().all(|model| model.id != "opus"));
        assert_eq!(shown.update, None);

        agent.published = Some(Published {
            version: "99.0.1".into(),
            update: "claude update".into(),
        });
        let update = info(&agent).update.unwrap();
        assert_eq!(update.latest.as_deref(), Some("99.0.1"));
        assert!(update.waiting.is_empty());

        agent.probe = Some(probe("99.0.1"));
        assert_eq!(info(&agent).update, None, "it is the newest");

        agent.probe = Some(probe("1.0.0"));
        assert!(!info(&agent).update.unwrap().waiting.is_empty());
    }
}

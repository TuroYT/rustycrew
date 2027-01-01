//! The agent process of a thread: starting, reusing and ending it.

use super::{
    Reply,
    actor::{Actor, Done, JobKind},
    transcript,
};
use crate::{api::trust, mcp::Offer, tooling, util::internal};
use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared},
};
use rustycrew_agents::{
    AgentCommand, AgentError, ClaudeExtras, Launch, McpEndpoint, Session, SessionSpec, Tooling,
    capabilities, history::Source, models::Native,
};
use rustycrew_proto::*;
use rustycrew_store::NativeSession;
use std::{path::PathBuf, time::Duration};
use tokio::time::timeout;

/// How long an agent may take to save its state and end. Drivers kill it earlier.
const CLOSE_LIMIT: Duration = Duration::from_secs(10);

/// Resolves when an agent on its way out is gone. Every job that needs that may wait: one
/// that is cancelled takes nothing from the next.
pub(super) type Closing = Shared<BoxFuture<'static, ()>>;

/// A running agent and what it was started with.
pub(super) struct Live {
    pub session: Session,
    launch: Launch,
    extras: ClaudeExtras,
    tools: Tooling,
    cwd: PathBuf,
    /// The tools of this server that it knows.
    offer: Offer,
    /// What the agent works with now.
    pub config: RunConfig,
    /// It continues an earlier native conversation.
    pub resumed: bool,
    /// It told its native conversation id.
    pub ready: bool,
    /// It said that the conversation it was to continue does not exist.
    pub lost: bool,
    /// Sent along with its first prompt.
    pub earlier: Option<String>,
    /// It works on a copy, because the conversation is open there.
    pub copied_from: Option<SessionHolder>,
    /// When what it used was last recorded.
    pub recorded_to: Option<Millis>,
}

/// Where a forked thread branches the native conversation of another one.
#[derive(Clone)]
pub(super) struct ForkPoint {
    pub thread: ThreadId,
    pub turn: TurnId,
    pub native: NativeSession,
}

/// How a session starts.
struct Start {
    launch: Launch,
    extras: ClaudeExtras,
    tools: Tooling,
    cwd: PathBuf,
    mcp: Option<McpEndpoint>,
    offer: Offer,
}

/// Ends the process politely, then by force. Its last events are of no use to anyone.
pub(super) async fn close(mut session: Session) {
    let _ = session.commands.try_send(AgentCommand::Shutdown);
    let drained = async { while session.events.recv().await.is_some() {} };
    let _ = timeout(CLOSE_LIMIT, drained).await;
}

impl Live {
    async fn start(
        spec: SessionSpec,
        offer: Offer,
        config: RunConfig,
        earlier: Option<String>,
    ) -> Result<Self, AgentError> {
        Ok(Self {
            launch: spec.launch.clone(),
            extras: spec.extras,
            tools: spec.tools.clone(),
            cwd: spec.cwd.clone(),
            offer,
            resumed: spec.resume.is_some(),
            ready: false,
            lost: false,
            session: rustycrew_agents::start(spec).await?,
            config,
            earlier,
            copied_from: None,
            recorded_to: None,
        })
    }

    pub fn driver(&self) -> Driver {
        self.launch.driver
    }

    fn starts_like(&self, start: &Start) -> bool {
        let (a, b) = (&self.launch, &start.launch);
        (a.driver, &a.command, &a.args, &a.env) == (b.driver, &b.command, &b.args, &b.env)
            && self.cwd == start.cwd
            && self.offer == start.offer
            && self.extras == start.extras
            && self.tools == start.tools
    }

    /// Applies settings that differ from the current ones. False when the agent is gone.
    /// `native` is `config` in the words of the agent.
    pub fn configure(&mut self, config: &RunConfig, native: Native) -> bool {
        if self.config == *config {
            return true;
        }
        let sent = self.session.commands.try_send(AgentCommand::Configure {
            model: native.model,
            effort: native.effort,
            tuning: native.tuning,
            mode: config.mode,
            plan: config.plan,
        });
        if sent.is_ok() {
            self.config = config.clone();
        }
        sent.is_ok()
    }
}

impl Actor {
    /// Gives the open turn an agent: the running one if it fits, else a new process.
    /// With `fresh`, the native conversation is not continued.
    pub(super) async fn connect(&mut self, fresh: bool) -> Reply<()> {
        let Some(open) = &self.open else {
            return Ok(());
        };
        let config = open.turn.config.clone();
        let turn = open.turn.id.clone();
        let clears = open.message.as_ref().is_some_and(|message| message.fresh);
        let fresh = fresh || clears;
        if let Err(error) = trust::check_place(&self.app, &self.thread).await {
            return self.fail_turn(error.message).await;
        }
        let Some(start) = self.how_to_start(&config.agent).await? else {
            let error = format!(
                "The agent {} is turned off or not set up. Check it in the settings, or choose another one.",
                config.agent
            );
            return self.fail_turn(error).await;
        };
        let native = self.app.catalog.native(&config);
        let shared = !fresh && self.live.is_some() && self.is_open_elsewhere(&start.launch).await?;
        let reusable = !fresh
            && !shared
            && self.live.as_mut().is_some_and(|live| {
                live.config.agent == config.agent
                    && live.starts_like(&start)
                    && !live.session.commands.is_closed()
                    && live.configure(&config, native.clone())
            });
        if reusable {
            return self.prompt().await;
        }
        self.retire().await;
        if clears {
            // Now, so that a turn that fails to start does not bring the old one back.
            let forgotten = self.app.store.session_set(&self.id, None).await;
            forgotten.map_err(internal)?;
        }
        let past = if fresh {
            None
        } else {
            self.native_session(&config.agent, start.launch.driver)
                .await?
        };
        let (resume, fork) = past.unzip();
        let earlier = match &resume {
            _ if clears => None,
            Some(_) if fork != Some(true) => None,
            _ if self.thread.is_side() => self.beside_what(&turn, resume.is_some()).await?,
            Some(_) => None,
            None => transcript::before(&self.app, &self.id, &turn).await?,
        };
        let offer = start.offer;
        let mut spec = SessionSpec {
            launch: start.launch,
            cwd: start.cwd,
            model: native.model,
            effort: native.effort,
            tuning: native.tuning,
            mode: config.mode,
            plan: config.plan,
            resume,
            fork: fork.unwrap_or(false),
            mcp: start.mcp,
            extras: start.extras,
            tools: start.tools,
        };
        let closing = self.closing.clone();
        self.run_job(JobKind::Launch, async move {
            wait(closing).await;
            let copied_from = find_conversation(&mut spec).await;
            let live = Live::start(spec, offer, config, earlier).await;
            let live = live.map(|live| Live {
                copied_from,
                ..live
            });
            Done::Launched(live.map(Box::new).map_err(|error| error.to_string()))
        });
        Ok(())
    }

    /// Whether another program went on with the conversation of the running agent. That one does
    /// not know what is said there, and both write to the same file.
    async fn is_open_elsewhere(&self, launch: &Launch) -> Reply<bool> {
        let own = self.app.store.session(&self.id).await.map_err(internal)?;
        let Some((own, source)) = own.zip(Source::of(launch)) else {
            return Ok(false);
        };
        let open = tokio::task::spawn_blocking(move || source.open().contains_key(&own.native_id));
        open.await.map_err(internal)
    }

    /// `None` when the agent cannot run with the current settings.
    async fn how_to_start(&self, agent: &AgentId) -> Reply<Option<Start>> {
        let settings = self.app.store.settings().await.map_err(internal)?;
        let Some(mut launch) = self.app.catalog.launch(agent, &settings) else {
            return Ok(None);
        };
        self.app.config.mark(&mut launch);
        let url = &self.app.config.local_url;
        let mut offer = Offer::of(&self.app, &self.thread).await?;
        if !capabilities(launch.driver).mcp || url.is_empty() {
            offer = Offer::default();
        }
        let extras = extras(launch.driver, settings.agents.get(agent));
        let cwd = PathBuf::from(&self.thread.workspace.path);
        let tools = tooling::of(&settings, agent, &launch, &cwd).await?;
        Ok(Some(Start {
            launch,
            extras,
            tools,
            cwd,
            offer,
            mcp: (offer != Offer::default()).then(|| McpEndpoint {
                url: format!("{url}/mcp"),
                bearer: self.app.auth.mcp_token(&self.id),
            }),
        }))
    }

    /// The native conversation to continue, and whether to branch it.
    async fn native_session(
        &self,
        agent: &AgentId,
        driver: Driver,
    ) -> Reply<Option<(String, bool)>> {
        let capabilities = capabilities(driver);
        let own = self.app.store.session(&self.id).await.map_err(internal)?;
        if let Some(own) = own {
            let usable = capabilities.resume && own.agent == *agent;
            return Ok(usable.then_some((own.native_id, false)));
        }
        let Some(point) = self.app.engine.fork_point(&self.id) else {
            return Ok(None);
        };
        // The other thread may have moved on, and its native conversation with it.
        let turns = self
            .app
            .store
            .turns(&point.thread)
            .await
            .map_err(internal)?;
        let native = self.app.store.session(&point.thread).await;
        let unmoved = turns.last().is_some_and(|last| last.id == point.turn)
            && native.map_err(internal)?.as_ref() == Some(&point.native);
        let usable = capabilities.fork && point.native.agent == *agent && unmoved;
        Ok(usable.then_some((point.native.native_id, true)))
    }

    /// Ends the agent in the background. The next one waits for it: two processes must
    /// not write the same native conversation.
    pub(super) async fn retire(&mut self) {
        if let Some(live) = self.live.take() {
            let earlier = self.closing.take();
            let ended = tokio::spawn(async move {
                wait(earlier).await;
                close(live.session).await;
            });
            // Fails only if the task panicked, and then the process was dropped, so killed.
            self.closing = Some(ended.map(drop).boxed().shared());
        }
        self.next_event = None;
        self.close_rows().await;
        self.timeline.forget_keys();
    }
}

/// What the settings of an agent turn on. Other agents have no such thing, whatever was saved.
fn extras(driver: Driver, agent: Option<&AgentSettings>) -> ClaudeExtras {
    let agent = agent.filter(|_| driver == Driver::Claude);
    agent.map_or_else(ClaudeExtras::default, |agent| ClaudeExtras {
        chrome: agent.chrome,
        code_mode: agent.code_mode,
    })
}

/// Points the agent at the conversation it continues, which may have begun in another folder.
/// One that is open elsewhere is copied: two agents writing to it would damage it.
async fn find_conversation(spec: &mut SessionSpec) -> Option<SessionHolder> {
    let id = spec.resume.clone()?;
    let source = Source::of(&spec.launch)?;
    let folder = spec.cwd.clone();
    let found = tokio::task::spawn_blocking(move || source.continuation(&id, &folder)).await;
    let found = found.ok()?;
    spec.resume = Some(found.resume);
    let holder = found.open_in.filter(|_| !spec.fork)?;
    spec.fork = true;
    Some(holder)
}

pub(super) async fn wait(closing: Option<Closing>) {
    if let Some(closing) = closing {
        closing.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_code_starts_with_what_its_settings_turn_on() {
        let on = AgentSettings {
            chrome: true,
            code_mode: true,
            ..AgentSettings::default()
        };
        let both = ClaudeExtras {
            chrome: true,
            code_mode: true,
        };
        assert_eq!(extras(Driver::Claude, Some(&on)), both);
        for driver in [Driver::Codex, Driver::Acp] {
            assert_eq!(extras(driver, Some(&on)), ClaudeExtras::default());
        }
        let untouched = AgentSettings::default();
        assert_eq!(
            extras(Driver::Claude, Some(&untouched)),
            ClaudeExtras::default()
        );
        assert_eq!(extras(Driver::Claude, None), ClaudeExtras::default());
    }
}

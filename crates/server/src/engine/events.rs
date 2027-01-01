//! What the agent says, turned into rows, requests and turn ends.

use super::{Reply, actor::Actor, turn::is_work, unsaved::Changes};
use crate::util::{internal, new_id, now};
use rustycrew_agents::{AgentEvent, Failure};
use rustycrew_proto::*;
use rustycrew_store::NativeSession;

impl Actor {
    pub(super) async fn event(&mut self, event: AgentEvent) -> Reply<()> {
        match event {
            AgentEvent::SessionReady { native_id } => self.session_ready(native_id).await,
            AgentEvent::Models { models, .. } => {
                self.learn(Some(models), None);
                Ok(())
            }
            AgentEvent::Commands { commands } => {
                self.learn(None, Some(commands));
                Ok(())
            }
            AgentEvent::Item { key, parent, body } => self.item(&key, parent, body).await,
            AgentEvent::Append { key, text } => self.append(&key, &text).await,
            AgentEvent::Request { id, item_key, body } => self.request(id, item_key, body).await,
            AgentEvent::RequestCancelled { id } => self.close_request(&id).await,
            AgentEvent::PromptsRead { count } => self.steers_were_read(count).await,
            AgentEvent::Context(context) => self.context(context).await,
            AgentEvent::Limits { limits } => self.limits(limits).await,
            AgentEvent::Crew(changes) => {
                self.crew_reported(changes);
                Ok(())
            }
            AgentEvent::ConversationLost => {
                if let Some(live) = &mut self.live {
                    live.lost = true;
                }
                Ok(())
            }
            AgentEvent::ConversationRefused => {
                // Once may be a passing problem. For ever, the thread could not be used any more.
                if let Some(live) = &mut self.live {
                    live.lost = self.app.engine.refused_too_often(&self.id);
                }
                Ok(())
            }
            AgentEvent::TurnStarted => match self.open {
                Some(_) => Ok(()),
                None => self.begin_agent_turn().await,
            },
            AgentEvent::TurnEnded {
                status,
                error,
                usage,
                model,
            } => self.turn_ended(status, error, usage, model).await,
            AgentEvent::Exited { error } => self.agent_gone(error).await,
        }
    }

    fn agent(&self) -> AgentId {
        let live = self.live.as_ref().map(|live| &live.config.agent);
        live.unwrap_or(&self.thread.config.agent).clone()
    }

    fn learn(&self, models: Option<Vec<ModelInfo>>, commands: Option<Vec<SlashCommand>>) {
        let agent = self.agent();
        self.app.catalog.learn(&self.app, &agent, models, commands);
    }

    async fn session_ready(&mut self, native_id: String) -> Reply<()> {
        if let Some(live) = &mut self.live {
            live.ready = true;
        }
        self.app.engine.forget_refusals(&self.id);
        let session = NativeSession {
            agent: self.agent(),
            native_id,
        };
        self.app
            .store
            .session_set(&self.id, Some(session))
            .await
            .map_err(internal)?;
        self.app.engine.forget_fork(&self.id);
        Ok(())
    }

    async fn item(&mut self, key: &str, parent: Option<String>, body: ItemBody) -> Reply<()> {
        let news = parent.is_none() && !self.timeline.knows(key) && is_work(&body);
        if news && self.open.is_none() {
            self.begin_agent_turn().await?;
        }
        self.record(key, parent.as_deref(), body).await
    }

    pub(super) async fn request(
        &mut self,
        native: String,
        item_key: Option<String>,
        body: RequestBody,
    ) -> Reply<()> {
        if self.open.is_none() {
            self.begin_agent_turn().await?;
        }
        let Some(open) = &self.open else {
            return Ok(());
        };
        let request = Request {
            id: new_id("req").into(),
            thread_id: self.id.clone(),
            turn_id: open.turn.id.clone(),
            item_id: item_key.and_then(|key| self.timeline.item_id(&key)),
            created_at: now(),
            body,
        };
        let mut gate = self.app.hub.gate(&self.id).await;
        self.app
            .store
            .request_save(&request)
            .await
            .map_err(internal)?;
        gate.publish(ThreadChange::Request {
            request: request.clone(),
        });
        self.thread.waiting_since = Some(request.created_at);
        let item = request.item_id.clone();
        self.requests.insert(native.clone(), request);
        self.crew_waits(item.as_ref().map(|item| (item, native.as_str())));
        if self.thread.is_snoozed() {
            self.wake_up();
        }
        self.follow_requests();
        // Also the second request of a thread that waits already: whoever watches is told each.
        self.save_thread(&gate).await
    }

    /// Does nothing when it was answered already.
    pub(super) async fn close_request(&mut self, native: &str) -> Reply<()> {
        if let Some(request) = self.requests.remove(native) {
            self.follow_requests();
            self.crew_waits(None);
            let closed = Changes {
                requests: vec![request.id],
                ..Changes::thread()
            };
            self.keep(closed).await;
        }
        Ok(())
    }

    async fn context(&mut self, context: ContextUsage) -> Reply<()> {
        if self.thread.context == Some(context) {
            return Ok(());
        }
        self.thread.context = Some(context);
        self.save_alone().await
    }

    async fn limits(&mut self, mut limits: Vec<LimitWindow>) -> Reply<()> {
        let agent = self.agent();
        for limit in &mut limits {
            limit.agent = agent.clone();
        }
        self.app.store.limits_save(limits).await.map_err(internal)?;
        self.follow_limits().await
    }

    async fn turn_ended(
        &mut self,
        status: TurnStatus,
        error: Option<Failure>,
        usage: Option<TokenUsage>,
        model: Option<String>,
    ) -> Reply<()> {
        if let Some(usage) = &usage {
            let model = model.or_else(|| self.live.as_ref()?.config.model.clone());
            let model = model.unwrap_or_else(|| "unknown".into());
            let agent = self.agent();
            let at = now();
            // Since its last result: also what subagents did between two turns.
            let before = self
                .live
                .as_mut()
                .and_then(|live| live.recorded_to.replace(at));
            let since = before
                .or_else(|| self.open.as_ref().map(|open| open.turn.started_at))
                .unwrap_or(at);
            let store = &self.app.store;
            let recorded = match store.usage_add(at, &agent, &model, usage).await {
                Ok(()) => store.usage_recorded(&self.id, since, at).await,
                error => error,
            };
            if let Err(error) = recorded {
                // The turn is over all the same.
                tracing::error!(thread = %self.id, "the usage of a turn is not recorded: {error}");
            }
        }
        // Without a prompt, this is the end of something the agent did before.
        let Some(open) = self.open.as_mut().filter(|open| open.prompted) else {
            return Ok(());
        };
        open.turn.usage = usage;
        if status == TurnStatus::Failed && self.lost_conversation() {
            return self.start_over().await;
        }
        self.finish_turn(status, error).await
    }

    /// The process ended, or its last event was read.
    pub(super) async fn agent_gone(&mut self, error: Option<String>) -> Reply<()> {
        if self.lost_conversation() {
            return self.start_over().await;
        }
        self.live = None;
        self.next_event = None;
        self.close_rows().await;
        self.timeline.forget_keys();
        // A turn that is still being prepared gets a new agent.
        let Some(open) = self.open.as_ref().filter(|open| open.prompted) else {
            return Ok(());
        };
        if open.interrupted {
            return self.finish_turn(TurnStatus::Interrupted, None).await;
        }
        let error = error.unwrap_or_else(|| "The agent ended unexpectedly.".into());
        self.fail_turn(error).await
    }

    /// The agent says that the conversation it was to continue does not exist any more, or refused
    /// it several times. After any other failure to start, the turn fails and the next one tries
    /// the same conversation again.
    fn lost_conversation(&self) -> bool {
        let asked = self
            .open
            .as_ref()
            .is_some_and(|open| open.prompted && !open.interrupted);
        asked
            && self
                .live
                .as_ref()
                .is_some_and(|live| live.resumed && !live.ready && live.lost)
    }

    /// Asks again in a new conversation that is told about the old one.
    async fn start_over(&mut self) -> Reply<()> {
        self.live = None;
        self.next_event = None;
        let mut steers = Vec::new();
        if let Some(open) = &mut self.open {
            open.prompted = false;
            steers = std::mem::take(&mut open.steers);
        }
        if !steers.is_empty() {
            // The new conversation begins with the first message only. These follow it.
            let unread = Changes {
                items: self.take_back(steers),
                queue: true,
                ..Changes::thread()
            };
            self.keep(unread).await;
        }
        // Already logged. The turn goes on without this line too.
        let _ = self
            .notice(
                NoticeLevel::Info,
                "The agent could not reopen its earlier conversation, so it starts a new one with a copy of the messages.",
            )
            .await;
        self.connect(true).await
    }
}

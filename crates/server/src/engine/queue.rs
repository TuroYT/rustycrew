//! Messages waiting for their turn, and those handed to a running one.

use super::{Reply, actor::Actor, conflict, message, unsaved::Changes};
use crate::util::{internal, now};
use rustycrew_agents::{AgentCommand, capabilities};
use rustycrew_proto::{rpc::Delivery, *};
use rustycrew_store::Together;

const GONE: &str = "This message already left the queue.";

/// Who a message comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sender {
    User,
    /// A schedule or an agent.
    Machine,
}

/// A message given to a running turn.
pub(super) struct Steer {
    pub item: Item,
    pub message: QueuedMessage,
}

impl Actor {
    /// Starts a turn, steers the running one or waits for it.
    pub(super) async fn send(
        &mut self,
        client_key: &str,
        message: QueuedMessage,
        delivery: Delivery,
        sender: Sender,
    ) -> Reply<()> {
        self.available()?;
        let store = self.app.store.clone();
        let known = store.key_claimed(&self.id, client_key, now()).await;
        if known.map_err(internal)? {
            return Ok(());
        }
        let id = message.id.clone();
        let taken = self.take_in(message, delivery, sender).await;
        // Only now: a client that was told of a failure sends the message again.
        if taken.is_ok() || self.is_at_work_on(&id) {
            if let Err(error) = store.claim_key(&self.id, client_key, now()).await {
                tracing::warn!(thread = %self.id, "a message could be taken twice: {error}");
            }
        } else {
            self.urgent.retain(|urgent| *urgent != id);
            let waiting = self.queue.len();
            self.queue.retain(|queued| queued.id != id);
            if self.queue.len() < waiting {
                // It may have been written with something else, and would come back later.
                self.thread.queue_paused &= !self.queue.is_empty();
                let refused = Changes {
                    queue: true,
                    ..Changes::thread()
                };
                self.keep(refused).await;
            }
        }
        taken
    }

    /// Whether the open turn is about this message, or got it on the way.
    fn is_at_work_on(&self, id: &QueuedId) -> bool {
        self.open.as_ref().is_some_and(|open| {
            let first = open.message.as_ref().map(|message| &message.id);
            let steers = open.steers.iter().map(|steer| &steer.message.id);
            first.into_iter().chain(steers).any(|known| known == id)
        })
    }

    async fn take_in(
        &mut self,
        message: QueuedMessage,
        delivery: Delivery,
        sender: Sender,
    ) -> Reply<()> {
        if sender == Sender::User {
            self.thread.come_back(now());
            self.thread.last_user_message_at = Some(message.created_at);
        }
        if self.is_idle() {
            return self.begin_turn(message).await;
        }
        if delivery == Delivery::Steer && self.can_steer(&message) {
            return self.steer(message).await;
        }
        if !self.is_working() {
            // The user sees an idle thread, or one that is stopping: this message is not
            // one of those a pause holds back.
            self.urgent.push(message.id.clone());
        }
        self.queue.push(message);
        self.save_queue().await
    }

    /// The agent takes this message now. One for a new session waits for the next turn.
    fn can_steer(&self, message: &QueuedMessage) -> bool {
        let ready = self
            .open
            .as_ref()
            .is_some_and(|open| open.prompted && !open.interrupted);
        ready
            && !message.fresh
            && self
                .live
                .as_ref()
                .is_some_and(|live| capabilities(live.driver()).steer)
    }

    /// Hands a message to the running turn. One that cannot be delivered waits first in line.
    async fn steer(&mut self, message: QueuedMessage) -> Reply<()> {
        let (Some(open), Some(live)) = (&mut self.open, &self.live) else {
            return Ok(());
        };
        let images = capabilities(live.driver()).images;
        let prompt = message::prompt(&self.app.config, &message, images, None).await;
        let sent = live.session.commands.try_send(AgentCommand::Prompt(prompt));
        let waiting = self.queue.len();
        self.queue.retain(|queued| queued.id != message.id);
        let was_queued = self.queue.len() < waiting;
        if sent.is_err() {
            self.queue.insert(0, message);
            return self.save_queue().await;
        }
        let item = self.timeline.new_item(
            Some(&open.turn.id),
            ItemBody::User {
                text: message.text.clone(),
                attachments: message.attachments.clone(),
                comments: message.comments.clone(),
                state: MessageState::Pending,
                fresh: message.fresh,
            },
        );
        open.steers.push(Steer {
            item: item.clone(),
            message,
        });
        if was_queued {
            // Together, or a restart could find the message in both places.
            self.thread.queue_paused &= !self.queue.is_empty();
            let moved = Changes {
                items: vec![item],
                queue: true,
                ..Changes::thread()
            };
            self.keep(moved).await;
            return Ok(());
        }
        self.save_rows(vec![item]).await?;
        // Its last message has a new date.
        self.save_alone().await
    }

    /// The next message to start a turn with, if any may.
    pub(super) fn next_message(&mut self) -> Option<QueuedMessage> {
        while !self.urgent.is_empty() {
            let id = self.urgent.remove(0);
            if let Some(message) = self.queue.iter().find(|queued| queued.id == id) {
                return Some(message.clone());
            }
        }
        let first = self.queue.first().filter(|_| !self.thread.queue_paused);
        first.cloned()
    }

    fn queued(&mut self, id: &QueuedId) -> Reply<&mut QueuedMessage> {
        match self.queue.iter_mut().find(|queued| queued.id == *id) {
            Some(message) => Ok(message),
            None => conflict(GONE),
        }
    }

    pub(super) async fn queue_edit(&mut self, id: &QueuedId, new: QueuedMessage) -> Reply<()> {
        let message = self.queued(id)?;
        *message = QueuedMessage {
            id: message.id.clone(),
            created_at: message.created_at,
            // Said once, before the message was queued: an edit is about the words.
            fresh: message.fresh || new.fresh,
            ..new
        };
        self.save_queue().await
    }

    pub(super) async fn queue_move(
        &mut self,
        id: &QueuedId,
        before: Option<&QueuedId>,
    ) -> Reply<()> {
        self.queued(id)?;
        if before == Some(id) {
            return Ok(());
        }
        if let Some(before) = before {
            self.queued(before)?;
        }
        let (moved, mut queue): (Vec<_>, Vec<_>) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition(|queued| queued.id == *id);
        let place = before.and_then(|before| queue.iter().position(|queued| queued.id == *before));
        let place = place.unwrap_or(queue.len());
        queue.splice(place..place, moved);
        self.queue = queue;
        self.save_queue().await
    }

    pub(super) async fn queue_remove(&mut self, id: &QueuedId) -> Reply<()> {
        self.queued(id)?;
        self.queue.retain(|queued| queued.id != *id);
        self.save_queue().await
    }

    pub(super) async fn queue_send_now(&mut self, id: &QueuedId) -> Reply<()> {
        self.available()?;
        let message = self.queued(id)?.clone();
        if self.is_idle() {
            return self.begin_turn(message).await;
        }
        if self.can_steer(&message) {
            return self.steer(message).await;
        }
        self.queue.retain(|queued| queued.id != *id);
        self.queue.insert(0, message);
        self.urgent.retain(|urgent| urgent != id);
        self.urgent.insert(0, id.clone());
        self.save_queue().await
    }

    /// The main loop then starts the first message.
    pub(super) async fn queue_resume(&mut self) -> Reply<()> {
        self.available()?;
        self.thread.queue_paused = false;
        self.save_queue().await
    }

    /// Keeps waiting messages until the user lets them go.
    pub(super) fn pause_queue(&mut self) {
        self.thread.queue_paused = !self.queue.is_empty();
    }

    /// Saves the queue and the thread, which tells whether it is paused: both, or neither.
    pub(super) async fn save_queue(&mut self) -> Reply<()> {
        // Not without the turn and the rows that messages came back from.
        self.retry().await?;
        // A pause is about the messages that were waiting, not about later ones.
        self.thread.queue_paused &= !self.queue.is_empty();
        let mut gate = self.app.hub.gate(&self.id).await;
        let both = Together {
            queue: Some(self.queue.clone()),
            thread: Some(self.thread.clone()),
            ..Together::default()
        };
        let saved = self.app.store.save_together(&self.id, &both).await;
        saved.map_err(internal)?;
        let saved = Changes {
            queue: true,
            ..Changes::thread()
        };
        self.tell(&mut gate, saved);
        Ok(())
    }
}

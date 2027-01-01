//! Secrets that an agent asks for, and the user gives outside the conversation.
//!
//! The question is a request like the others, and its answer never reaches the store or the agent's
//! own protocol: the tool call that asked gets the path of a private file. A call waits for less
//! than a person takes, so the answer stays here until a call reads it.

use super::{Engine, Reply, actor::Actor, conflict, invalid};
use crate::{Shared, secrets, util::first_chars};
use rustycrew_proto::*;
use std::path::PathBuf;
use tokio::sync::watch;

const MAX_NAME_CHARS: usize = 80;
const MAX_REASON_CHARS: usize = 500;
/// Cards that one agent can have open.
const MOST_OPEN: usize = 5;

/// What became of a secret that was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved(PathBuf),
    Declined,
}

/// `None` until the user answers. Closed when nobody can answer any more.
pub type Answer = watch::Receiver<Option<Outcome>>;

fn native(name: &str) -> String {
    format!("secret:{name}")
}

/// One line, so that what an agent writes cannot look like a part of the card.
fn clean(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    first_chars(&text, most).to_owned()
}

impl Engine {
    /// Asks the user for a secret, or finds the card of an earlier call with the same name.
    pub async fn ask_secret(
        &self,
        app: &Shared,
        id: &ThreadId,
        name: &str,
        reason: &str,
    ) -> Reply<Answer> {
        let name = clean(name, MAX_NAME_CHARS);
        let reason = clean(reason, MAX_REASON_CHARS);
        if name.is_empty() || reason.is_empty() {
            return invalid("Say which secret it is and what it is for.");
        }
        self.ask(app, id, |actor| Box::pin(actor.ask_secret(name, reason)))
            .await
    }

    /// The agent has the answer: the same name asks anew from here on.
    pub async fn secret_read(&self, app: &Shared, id: &ThreadId, name: &str) -> Reply<()> {
        let native = native(&clean(name, MAX_NAME_CHARS));
        self.ask(app, id, |actor| {
            Box::pin(async move {
                let is_answered =
                    |sender: &watch::Sender<Option<Outcome>>| sender.borrow().is_some();
                if actor.secrets.get(&native).is_some_and(is_answered) {
                    actor.secrets.remove(&native);
                }
                Ok(())
            })
        })
        .await
    }
}

impl Actor {
    async fn ask_secret(&mut self, name: String, reason: String) -> Reply<Answer> {
        let native = native(&name);
        if let Some(asked) = self.secrets.get(&native) {
            return Ok(asked.subscribe());
        }
        if self.open.as_ref().is_none_or(|open| open.interrupted) {
            return conflict(
                "Nobody can be asked now: this thread has no running turn. Ask during a turn.",
            );
        }
        if self.secrets.len() >= MOST_OPEN {
            return conflict("Too many secrets are asked for at once. Wait for an answer first.");
        }
        let body = RequestBody::Secret { name, reason };
        self.request(native.clone(), None, body).await?;
        let (sender, answer) = watch::channel(None);
        self.secrets.insert(native, sender);
        Ok(answer)
    }

    /// Takes what the user typed, or that they would rather not.
    pub(super) async fn answer_secret(&mut self, native: &str, answer: RequestAnswer) -> Reply<()> {
        if !self.secrets.contains_key(native) {
            return conflict("The agent is no longer waiting for this answer.");
        }
        let outcome = match answer {
            // Nothing is closed when this fails: the user can try again.
            RequestAnswer::Secret { value } => {
                Outcome::Saved(secrets::keep(&self.app.config, Some(&self.id), value).await?)
            }
            _ => Outcome::Declined,
        };
        if let Some(asked) = self.secrets.get(native) {
            asked.send_replace(Some(outcome));
        }
        self.close_request(native).await
    }
}

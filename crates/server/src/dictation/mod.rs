//! Dictation: what a client records is written by a model of OpenRouter.
//!
//! This is the one place where RustyCrew sends something to a service of the internet by
//! itself. It does so only when the owner gave a key, and a person with full access pressed the
//! microphone or asked for the list of models.

mod ear;
#[cfg(any(test, feature = "testing"))]
pub mod fake;
mod key;
mod models;
mod openrouter;
mod scribe;
mod session;
#[cfg(test)]
mod tests;

use crate::{
    Shared,
    api::{Reply, conflict, invalid},
    config::Config,
    hub::ClientId,
    util::internal,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use key::Key;
use openrouter::OpenRouter;
use rustycrew_proto::*;
use session::{Input, Patience, Session};
use std::sync::{Mutex, MutexGuard, PoisonError};
use tokio::sync::mpsc;

pub(crate) use models::is_id;

/// Parts of sound that may wait while the live model is slow: some 25 seconds.
const WAITING: usize = 256;
const MAX_ID: usize = 64;

#[derive(Default)]
pub struct Dictation {
    state: Mutex<State>,
    patience: Patience,
}

#[derive(Default)]
struct State {
    key: Option<Key>,
    running: Option<Running>,
    /// Numbers the dictations: clients choose their ids, so two may be the same.
    last: u64,
}

struct Running {
    number: u64,
    id: DictationId,
    client: ClientId,
    /// Name of its device.
    device: String,
    /// Dropping it ends the dictation at once.
    input: mpsc::Sender<Input>,
}

impl Dictation {
    pub(crate) fn load(config: &Config) -> Self {
        let dictation = Self::default();
        dictation.state().key = Key::read(&config.home);
        dictation
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn has_key(&self) -> bool {
        self.state().key.is_some()
    }

    fn send(&self, client: ClientId, id: &DictationId, input: Input) -> Reply<()> {
        let mut state = self.state();
        let gone = || conflict("This dictation has ended.");
        let running = state
            .running
            .as_ref()
            .filter(|running| running.client == client && running.id == *id)
            .ok_or_else(gone)?;
        match running.input.try_send(input) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(gone()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                state.running = None;
                Err(conflict(
                    "OpenRouter takes the sound too slowly, so dictation stopped.",
                ))
            }
        }
    }

    pub(crate) fn audio(&self, client: ClientId, id: &DictationId, data: &str) -> Reply<()> {
        // Four letters for three bytes.
        if data.len() > MAX_DICTATION_CHUNK_BYTES.div_ceil(3) * 4 {
            return Err(invalid("This is too much sound at once."));
        }
        let bytes = STANDARD.decode(data).ok();
        let bytes = bytes
            .filter(|bytes| bytes.len().is_multiple_of(2))
            .ok_or_else(|| invalid("This is not sound."))?;
        let pairs = bytes.as_chunks::<2>().0;
        let sound = pairs.iter().map(|&pair| i16::from_le_bytes(pair)).collect();
        self.send(client, id, Input::Sound(sound))
    }

    pub(crate) fn stop(&self, client: ClientId, id: &DictationId) -> Reply<()> {
        self.send(client, id, Input::Stop)
    }

    pub(crate) fn cancel(&self, client: ClientId, id: &DictationId) {
        self.end_if(|running| running.client == client && running.id == *id);
    }

    /// The client is gone: nobody is there to read, and OpenRouter counts the time.
    pub(crate) fn detach_all(&self, client: ClientId) {
        self.end_if(|running| running.client == client);
    }

    pub(crate) fn shutdown(&self) {
        self.end_if(|_| true);
    }

    fn end_if(&self, ends: impl FnOnce(&Running) -> bool) {
        let mut state = self.state();
        if state.running.as_ref().is_some_and(ends) {
            state.running = None;
        }
    }
}

/// Makes room for the next dictation, also if this one panics.
struct Place {
    app: Shared,
    number: u64,
}

impl Drop for Place {
    fn drop(&mut self) {
        let number = self.number;
        self.app
            .dictation
            .end_if(|running| running.number == number);
    }
}

/// Keeps the key, or forgets it when `text` is empty. A running dictation ends: it has the
/// old one.
pub(crate) fn save_key(app: &Shared, text: &str) -> Reply<()> {
    let key = match text.trim() {
        "" => None,
        text => Some(Key::parse(text).ok_or_else(|| {
            invalid("This is not a key of OpenRouter: it is one word without spaces.")
        })?),
    };
    let home = &app.config.home;
    let mut state = app.dictation.state();
    let kept = match &key {
        Some(key) => key.write(home),
        None => Key::forget(home),
    };
    kept.map_err(internal)?;
    let set = key.is_some();
    state.key = key;
    state.running = None;
    // Under the lock, so that two devices that save at once leave every client with the truth.
    app.hub.shell(ShellChange::DictationKey { set });
    tracing::info!(set, "key of OpenRouter changed");
    Ok(())
}

fn no_key() -> RpcError {
    conflict("Dictation needs a key of OpenRouter. Add one in Settings > General.")
}

fn openrouter(app: &Shared) -> Reply<OpenRouter> {
    let key = app.dictation.state().key.clone().ok_or_else(no_key)?;
    OpenRouter::new(&app.config.openrouter, key)
        .ok_or_else(|| internal("the address of OpenRouter is wrong"))
}

pub(crate) async fn models(app: &Shared) -> Reply<DictationModels> {
    let models = openrouter(app)?.models().await;
    models.map_err(|refusal| RpcError::new(ErrorCode::External, refusal.to_string()))
}

pub(crate) async fn start(
    app: &Shared,
    client: ClientId,
    device: &Device,
    id: DictationId,
) -> Reply<()> {
    if id.as_str().is_empty() || id.as_str().len() > MAX_ID {
        return Err(invalid("This name of a dictation is not valid."));
    }
    let settings = app.store.settings().await.map_err(internal)?.dictation;
    let openrouter = openrouter(app)?;
    let (input, sound) = mpsc::channel(WAITING);
    let number = {
        let mut state = app.dictation.state();
        // Checked under the lock `detach_all` takes, so no dictation outlives its client.
        if app.hub.waiting(client).is_none() {
            return Err(conflict("The connection was closed."));
        }
        if let Some(running) = &state.running {
            return Err(conflict(if running.client == client {
                "The last dictation is still being written. Try again in a moment.".to_owned()
            } else {
                format!(
                    "{} is dictating. One dictation runs at a time.",
                    running.device
                )
            }));
        }
        state.last += 1;
        let number = state.last;
        state.running = Some(Running {
            number,
            id: id.clone(),
            client,
            device: device.name.clone(),
            input,
        });
        number
    };
    let place = Place {
        app: app.clone(),
        number,
    };
    let hub = app.hub.clone();
    let say = {
        let (hub, id) = (hub.clone(), id.clone());
        move |event| {
            let id = id.clone();
            hub.send(client, ServerFrame::Dictation { id, event });
        }
    };
    let session = Session::new(openrouter, settings, app.dictation.patience, say);
    tokio::spawn(async move {
        let problem = session.run(sound).await;
        // First, so that the client can start another one as soon as it knows.
        drop(place);
        let event = DictationEvent::Ended { problem };
        hub.send(client, ServerFrame::Dictation { id, event });
    });
    Ok(())
}

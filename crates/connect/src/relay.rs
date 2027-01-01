//! The frames of all sockets, on their way from one to another. See the outer layer of
//! `docs/CONNECT.md`.
//!
//! No socket or clock is here: a driver joins with [`Relay::join`], gives the messages that
//! arrive to [`Joined::receive`] and sends those of [`Joined::next_frame`]. One lock guards
//! everything, and nothing waits while it is held.

mod state;
#[cfg(test)]
mod tests;

use rustycrew_peer::{CloseCode, FrameError, Greeting, PING_EVERY, Versions};
use state::State;
use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::sync::{Notify, watch};

/// Sockets of the browsers and phones of one account. A page that somebody looks at has one for each
/// machine that is there: with 20 machines, this is 8 pages.
const MOST_CLIENTS: usize = 160;

/// Bytes of frames that may wait for slow readers.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub total: usize,
    pub account: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            total: 128 * 1024 * 1024,
            account: 32 * 1024 * 1024,
        }
    }
}

/// Who is at the other end of a socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Party {
    Machine {
        id: String,
    },
    /// Signed in with this session.
    Client {
        session: i64,
    },
}

/// Why this server ends a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The session ended, or the machine was removed.
    NotAllowed,
    /// The account of this machine was disabled. The machine is still in the list.
    Disabled,
    /// Another process connected with the identity of this machine.
    Replaced,
    /// The same process connected again.
    Renewed,
}

/// The other end broke the protocol, or shares no version. Its socket has to close, after what
/// [`Joined::next_frame`] still gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Fault {
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error("no common version")]
    Versions,
    #[error("the other end broke the protocol: {0}")]
    Protocol(&'static str),
}

/// A client wants a machine that is not connected. Look whether the account has it, then say so
/// with [`Joined::refuse`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Absent {
    pub circuit: u32,
    pub machine: String,
}

pub struct Relay {
    state: Mutex<State>,
    greeting: Greeting,
    /// Changes when a machine comes or goes.
    presence: watch::Sender<u64>,
}

/// One socket. It leaves when this is dropped.
pub struct Joined {
    relay: Arc<Relay>,
    id: u64,
    work: Arc<Notify>,
    /// How often the other end wants to be pinged.
    pub pace: watch::Receiver<Duration>,
    ending: watch::Receiver<Option<Ending>>,
}

impl Relay {
    /// `instance` is random, one for each start of the server.
    pub fn new(instance: [u8; 16], budget: Budget) -> Self {
        Self {
            state: Mutex::new(State::new(budget)),
            greeting: Greeting {
                versions: Versions::CURRENT,
                instance,
                ping_every: PING_EVERY.as_secs() as u16,
            },
            presence: watch::Sender::new(0),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None` when the account has too many clients already.
    pub fn join(self: &Arc<Self>, account: &str, party: Party) -> Option<Joined> {
        let work = Arc::new(Notify::new());
        let (pace, paces) = watch::channel(PING_EVERY);
        let (end, ending) = watch::channel(None);
        let id = self
            .state()
            .join(account, party, work.clone(), pace, end, MOST_CLIENTS)?;
        Some(Joined {
            relay: self.clone(),
            id,
            work,
            pace: paces,
            ending,
        })
    }

    pub fn is_online(&self, machine: &str) -> bool {
        self.state().is_online(machine)
    }

    /// Machines that have a socket now, of every account.
    pub fn machines_online(&self) -> u32 {
        self.state().machines_online()
    }

    /// Tells when a machine came or went, or something else changed the lists of machines.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.presence.subscribe()
    }

    pub fn list_changed(&self) {
        self.presence.send_modify(|count| *count += 1);
    }

    /// Ends the sockets of the parties that `chosen` names.
    pub fn end(&self, chosen: impl Fn(&str, &Party) -> bool) {
        self.end_as(|account, party| chosen(account, party).then_some(Ending::NotAllowed));
    }

    /// Ends every socket of an account. Its machines may come back once it is enabled again.
    pub fn disable(&self, account: &str) {
        self.end_as(|of, party| {
            (of == account).then_some(match party {
                Party::Machine { .. } => Ending::Disabled,
                Party::Client { .. } => Ending::NotAllowed,
            })
        });
    }

    fn end_as(&self, chosen: impl Fn(&str, &Party) -> Option<Ending>) {
        self.state().end_all(chosen);
        // Whoever waits for the list may have lost the right to see it.
        self.list_changed();
    }

    pub fn end_session(&self, session: i64) {
        self.end(|_, party| *party == Party::Client { session });
    }

    pub fn end_machine(&self, machine: &str) {
        self.end(|_, party| matches!(party, Party::Machine { id } if id == machine));
    }
}

impl Joined {
    /// Takes one binary message of the socket.
    pub fn receive(&self, bytes: &[u8]) -> Result<Option<Absent>, Fault> {
        let mut changed = false;
        let result = self
            .relay
            .state()
            .receive(self.id, bytes, self.relay.greeting, &mut changed);
        if changed {
            self.relay.list_changed();
        }
        result
    }

    /// Turns an [`Absent`] away.
    pub fn refuse(&self, circuit: u32, code: CloseCode) {
        self.relay.state().turn_away(self.id, circuit, code);
    }

    /// The next binary message for the socket. Circuits take turns, one frame each.
    pub fn next_frame(&self) -> Option<Vec<u8>> {
        self.relay.state().next_frame(self.id)
    }

    /// Waits until there may be a frame to send.
    pub async fn has_work(&self) {
        self.work.notified().await;
    }

    pub fn ping(&self) {
        self.relay.state().ping(self.id);
    }

    /// Resolves when this server ends the socket.
    pub async fn ended(&self) -> Ending {
        let mut ending = self.ending.clone();
        let ended = ending.wait_for(Option::is_some).await;
        // The sender lives in the relay as long as this does.
        ended
            .ok()
            .and_then(|end| *end)
            .unwrap_or(Ending::NotAllowed)
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        if self.relay.state().leave(self.id) {
            self.relay.list_changed();
        }
    }
}

//! Dictation: the microphone of this device, written by the server. One runs at a time, for
//! the composer that started it. Styles: `styles/composer.css`.

pub mod capture;
pub mod text;

use crate::composer::client_key;
use crate::net::{Connection, Net};
use base64::{Engine, engine::general_purpose::STANDARD};
use capture::{Capture, Failure, Part};
use gloo_timers::callback::Timeout;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{DictationAudio, DictationCancel, DictationStart, DictationStop};
use rustycrew_proto::{DictationEvent, DictationId};

/// For the microphone to hand over its last part.
const FINISH_MS: u32 = 600;
/// For the server to say why it refused sound.
const REASON_MS: u32 = 3000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Off,
    /// The browser or the person decides about the microphone.
    Asking,
    Listening,
    /// The microphone is off and the last words are on their way.
    Finishing,
}

/// Why it did not work, for the composer that asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub owner: u64,
    pub words: String,
    /// The settings can mend it.
    pub needs_key: bool,
}

/// What a composer is told.
#[derive(Clone, Copy)]
pub struct Sink {
    /// Words that are final.
    pub written: Callback<String>,
    /// The person wants none of this dictation.
    pub discarded: Callback<()>,
    /// The last words are in: send the message that waited for them.
    pub send: Callback<()>,
}

#[derive(Default)]
struct Session {
    /// Numbers the dictations, so that what comes late for an earlier one is left alone.
    number: u64,
    id: Option<DictationId>,
    capture: Option<Capture>,
    sink: Option<Sink>,
    /// The message is to be sent once it ended well.
    sends: bool,
    /// Why the server took no more sound.
    refused: Option<String>,
    stopped: bool,
}

/// `Copy`, like everything reachable from [`crate::app::App`].
#[derive(Clone, Copy)]
pub struct Dictation {
    net: Net,
    pub phase: RwSignal<Phase>,
    /// The composer it is for.
    pub owner: RwSignal<u64>,
    /// The end of what was said, which may still change.
    pub heard: RwSignal<String>,
    /// Why the words come after pauses only, when that was not asked for.
    pub reason: RwSignal<Option<String>>,
    /// How loud it is, from 0 to 1.
    pub level: RwSignal<f32>,
    pub problem: RwSignal<Option<Problem>>,
    session: StoredValue<Session, LocalStorage>,
}

/// Speech is far below the loudest sound there is, and its loudness is felt by its root.
fn shown_level(level: f32) -> f32 {
    (level.max(0.0) * 6.0).sqrt().min(1.0)
}

impl Dictation {
    pub fn new(net: Net) -> Self {
        let dictation = Self {
            net,
            phase: RwSignal::new(Phase::Off),
            owner: RwSignal::new(0),
            heard: RwSignal::new(String::new()),
            reason: RwSignal::new(None),
            level: RwSignal::new(0.0),
            problem: RwSignal::new(None),
            session: StoredValue::new_local(Session::default()),
        };
        Effect::new(move || {
            if net.status.with(|status| *status != Connection::Live) {
                untrack(|| dictation.lost_the_server());
            }
        });
        dictation
    }

    /// Whether one runs for this composer. Tracked.
    pub fn is_for(&self, owner: u64) -> bool {
        self.phase.get() != Phase::Off && self.owner.get() == owner
    }

    fn is_current(&self, number: u64) -> bool {
        self.phase
            .try_get_untracked()
            .is_some_and(|phase| phase != Phase::Off)
            && self.session.with_value(|session| session.number == number)
    }

    fn number(&self) -> u64 {
        self.session.with_value(|session| session.number)
    }

    fn say(&self, owner: u64, words: String, needs_key: bool) {
        self.problem.set(Some(Problem {
            owner,
            words,
            needs_key,
        }));
    }

    /// Call it while the click or the key is handled. `has_key` is what the server said.
    pub fn start(&self, owner: u64, has_key: bool, sink: Sink) {
        let this = *self;
        if this.phase.get_untracked() != Phase::Off {
            return;
        }
        this.problem.set(None);
        if !has_key {
            let words = t!(
                "Dictation needs a key of OpenRouter.",
                "La dictée nécessite une clé OpenRouter."
            )
            .into();
            return this.say(owner, words, true);
        }
        let capture = match Capture::new() {
            Ok(capture) => capture,
            Err(failure) => return this.say(owner, failure.words(), false),
        };
        let number = this.number() + 1;
        this.session.set_value(Session {
            number,
            sink: Some(sink),
            ..Session::default()
        });
        this.owner.set(owner);
        this.phase.set(Phase::Asking);
        spawn_local(this.open(number, capture));
    }

    async fn open(self, number: u64, mut capture: Capture) {
        let opened = capture.open().await;
        // Cancelled while the browser asked: dropping it turns the microphone off.
        if !self.is_current(number) {
            return;
        }
        if let Err(failure) = opened {
            return self.end(number, Some(failure.words()));
        }
        let id = DictationId::from(client_key());
        self.session
            .update_value(|session| session.id = Some(id.clone()));
        let started = self.net.call(DictationStart { id });
        let on_part = move |part| self.part(number, part);
        match capture.start(on_part) {
            Ok(()) => {
                self.session
                    .update_value(|session| session.capture = Some(capture));
                self.phase.set(Phase::Listening);
            }
            Err(failure) => {
                self.tell_cancel();
                return self.end(number, Some(Failure::words(&failure)));
            }
        }
        if let Err(error) = started.await {
            self.end(number, Some(error.message));
        }
    }

    fn id(&self) -> Option<DictationId> {
        self.session.with_value(|session| session.id.clone())
    }

    fn part(self, number: u64, part: Part) {
        if !self.is_current(number) {
            return;
        }
        match part {
            Part::Sound(bytes, level) => {
                let Some(id) = self.id() else {
                    return;
                };
                if self.phase.get_untracked() == Phase::Listening {
                    self.level.set(shown_level(level));
                }
                let data = STANDARD.encode(bytes);
                self.send(number, DictationAudio { id, data });
            }
            Part::Done => self.send_stop(number),
            Part::Lost => {
                let words = t!("The microphone stopped.", "Le micro s’est arrêté.").to_owned();
                self.session
                    .update_value(|session| session.refused = Some(words));
                self.stop();
            }
        }
    }

    /// Sends sound. The server may say why it takes none, or end the dictation and say why
    /// itself, which counts more.
    fn send(self, number: u64, call: DictationAudio) {
        let reply = self.net.call(call);
        spawn_local(async move {
            let Err(error) = reply.await else {
                return;
            };
            if !self.is_current(number) || self.phase.get_untracked() != Phase::Listening {
                return;
            }
            self.session.update_value(|session| {
                session.refused = Some(error.message.clone());
                session.capture = None;
                session.stopped = true;
            });
            self.phase.set(Phase::Finishing);
            Timeout::new(REASON_MS, move || self.end(number, Some(error.message))).forget();
        });
    }

    /// Ends it, keeping all that was said.
    pub fn stop(&self) {
        let this = *self;
        match this.phase.get_untracked() {
            Phase::Asking => this.cancel(),
            Phase::Listening => {
                this.phase.set(Phase::Finishing);
                this.level.set(0.0);
                let number = this.number();
                let waits = this
                    .session
                    .with_value(|session| session.capture.as_ref().is_some_and(Capture::finish));
                if waits {
                    Timeout::new(FINISH_MS, move || this.send_stop(number)).forget();
                } else {
                    this.send_stop(number);
                }
            }
            Phase::Off | Phase::Finishing => {}
        }
    }

    fn send_stop(self, number: u64) {
        if !self.is_current(number) || self.session.with_value(|session| session.stopped) {
            return;
        }
        self.session.update_value(|session| {
            session.stopped = true;
            session.capture = None;
        });
        if let Some(id) = self.id() {
            // How it ended comes as an event.
            self.net.call_then(DictationStop { id }, |_| {});
        }
    }

    fn tell_cancel(&self) {
        if let Some(id) = self.id() {
            self.net.call_then(DictationCancel { id }, |_| {});
        }
    }

    /// Ends it at once and takes back what it wrote.
    pub fn cancel(&self) {
        if self.phase.get_untracked() == Phase::Off {
            return;
        }
        let sink = self.session.with_value(|session| session.sink);
        self.tell_cancel();
        self.reset();
        if let Some(sink) = sink {
            sink.discarded.run(());
        }
    }

    /// Before a message is sent: true when it has to wait for the last words, and then
    /// [`Sink::send`] runs after them.
    pub fn holds(&self, owner: u64) -> bool {
        let phase = self.phase.get_untracked();
        if phase == Phase::Off || self.owner.get_untracked() != owner {
            return false;
        }
        if phase == Phase::Asking {
            self.cancel();
            return false;
        }
        self.session.update_value(|session| session.sends = true);
        self.stop();
        true
    }

    /// The composer goes away.
    pub fn leave(&self, owner: u64) {
        if self
            .problem
            .try_with_untracked(|problem| problem.as_ref().is_some_and(|p| p.owner == owner))
            == Some(true)
        {
            self.problem.set(None);
        }
        let ours = self.owner.try_get_untracked() == Some(owner);
        if ours && self.phase.try_get_untracked() != Some(Phase::Off) {
            self.tell_cancel();
            self.reset();
        }
    }

    fn lost_the_server(&self) {
        if self.phase.get_untracked() != Phase::Off {
            let words = t!(
                "The connection to the server was lost, so dictation stopped. \
                The words already written stay.",
                "La connexion au serveur est perdue, la dictée s’est arrêtée. \
                Les mots déjà écrits restent."
            );
            self.end(self.number(), Some(words.into()));
        }
    }

    fn reset(&self) {
        let number = self.number() + 1;
        self.session.set_value(Session {
            number,
            ..Session::default()
        });
        self.phase.set(Phase::Off);
        self.heard.set(String::new());
        self.reason.set(None);
        self.level.set(0.0);
    }

    fn end(&self, number: u64, problem: Option<String>) {
        if !self.is_current(number) {
            return;
        }
        let after = self
            .session
            .with_value(|session| session.sink.filter(|_| session.sends));
        let owner = self.owner.get_untracked();
        self.reset();
        match problem {
            Some(words) => self.say(owner, words, false),
            None => {
                if let Some(sink) = after {
                    sink.send.run(());
                }
            }
        }
    }

    /// What the server says about the dictation of this page.
    pub fn event(&self, id: &DictationId, event: DictationEvent) {
        if self.id().as_ref() != Some(id) {
            return;
        }
        match event {
            DictationEvent::Listening { reason, .. } => self.reason.set(reason),
            DictationEvent::Heard { text } => self.heard.set(text),
            DictationEvent::Written { text } => {
                self.heard.set(String::new());
                if let Some(sink) = self.session.with_value(|session| session.sink) {
                    sink.written.run(text);
                }
            }
            DictationEvent::Ended { problem } => {
                let refused = self.session.with_value(|session| session.refused.clone());
                self.end(self.number(), problem.or(refused));
            }
            DictationEvent::Unknown => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_stays_between_nothing_and_full() {
        assert_eq!(shown_level(0.0), 0.0);
        assert_eq!(shown_level(-1.0), 0.0);
        assert_eq!(shown_level(f32::NAN), 0.0);
        assert_eq!(shown_level(1.0), 1.0);
        assert!(shown_level(0.05) > 0.5 && shown_level(0.05) < 0.6);
    }
}

//! One dictation, from the first sound to the last word.
//!
//! The live model hears everything and is asked for final words at each pause. Whatever it was
//! sent and did not write is kept, so when it cannot be reached or goes away, the same pieces
//! are written one by one by the other model and no word is lost.

use super::{
    ear::Ear,
    openrouter::{OpenRouter, Refusal, Socket},
    scribe::{self, Said},
};
use futures_util::{SinkExt, StreamExt, future::BoxFuture};
use rustycrew_proto::{DICTATION_RATE, DictationEvent, DictationSettings, MAX_DICTATION_SECONDS};
use std::{collections::VecDeque, future::pending, sync::Arc, time::Duration};
use tokio::{
    sync::mpsc::Receiver,
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_tungstenite::tungstenite::{self, Message};

const RATE: usize = DICTATION_RATE as usize;
/// What the live model gets at a time: half a second when it catches up.
const PART: usize = RATE / 2;
/// What the ear gets at a time.
const SHORT: usize = RATE / 10;
/// Sent with the last request for final words, so that they do not wait for more.
const TAIL: usize = RATE / 5;
const MAX_TEXT_CHARS: usize = 20_000;
/// Longest wait that OpenRouter may ask for before the second try.
const MOST_AFTER: Duration = Duration::from_secs(10);

pub(super) enum Input {
    Sound(Vec<i16>),
    Stop,
}

/// How long to wait for what. Shorter in tests.
#[derive(Clone, Copy, Debug)]
pub(super) struct Patience {
    /// For the live model to be ready.
    pub live: Duration,
    /// For the last words of the live model.
    pub last_words: Duration,
    /// For the next sound of the client.
    pub sound: Duration,
    /// For the live model to take what it is sent, and to say goodbye.
    pub socket: Duration,
    /// Before a piece is sent again.
    pub again: Duration,
    /// Samples of silence before the dictation ends by itself, and of a whole dictation.
    pub silence: usize,
    pub whole: usize,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            live: Duration::from_secs(8),
            last_words: Duration::from_secs(8),
            sound: Duration::from_secs(10),
            socket: Duration::from_secs(5),
            again: Duration::from_secs(1),
            silence: 60 * RATE,
            whole: MAX_DICTATION_SECONDS as usize * RATE,
        }
    }
}

/// Where the live model is.
enum Live {
    /// Not called before the first sound: it costs money from then on.
    Waiting,
    Opening(BoxFuture<'static, Result<Box<Socket>, Refusal>>),
    On(Box<Socket>),
    Off,
}

pub(super) struct Session<F> {
    openrouter: Arc<OpenRouter>,
    models: DictationSettings,
    patience: Patience,
    say: F,
    ear: Ear,
    /// Finished and not written yet, in order. The live model was asked for them when it is on.
    pieces: VecDeque<Arc<Vec<i16>>>,
    live: Live,
    writing: Option<BoxFuture<'static, Result<String, Refusal>>>,
    /// Samples heard.
    heard: usize,
    /// No more sound comes.
    stopped: bool,
    problem: Option<String>,
    /// When waiting ends: for sound, or for the last words once stopped.
    until: Instant,
}

enum Happened {
    Input(Option<Input>),
    Opened(Result<Box<Socket>, Refusal>),
    Message(Option<Result<Message, tungstenite::Error>>),
    Written(Result<String, Refusal>),
    Late,
}

impl<F: Fn(DictationEvent) + Send> Session<F> {
    pub fn new(
        openrouter: OpenRouter,
        models: DictationSettings,
        patience: Patience,
        say: F,
    ) -> Self {
        Self {
            openrouter: Arc::new(openrouter),
            live: if models.live.is_empty() {
                Live::Off
            } else {
                Live::Waiting
            },
            models,
            patience,
            say,
            ear: Ear::default(),
            pieces: VecDeque::new(),
            writing: None,
            heard: 0,
            stopped: false,
            problem: None,
            until: Instant::now() + patience.sound,
        }
    }

    /// Returns the problem that ended it, if one did. Ends at once, without the last words, when
    /// the other end of `input` is dropped.
    pub async fn run(mut self, mut input: Receiver<Input>) -> Option<String> {
        if matches!(self.live, Live::Off) {
            self.listening(None);
        } else if !scribe::speaks(&self.models.live) {
            self.without_live(
                "This version of RustyCrew cannot use the live model of the settings.",
            );
        }
        while !self.is_done() {
            self.write_next();
            let step = match self.next(&mut input).await {
                Happened::Input(None) => break,
                Happened::Input(Some(Input::Sound(sound))) => self.hear(&sound).await,
                Happened::Input(Some(Input::Stop)) => {
                    self.stop().await;
                    Ok(())
                }
                Happened::Opened(opened) => self.opened(opened).await,
                Happened::Message(message) => {
                    self.answered(message);
                    Ok(())
                }
                Happened::Written(written) => self.written(written),
                Happened::Late => {
                    self.late().await;
                    Ok(())
                }
            };
            if let Err(refusal) = step {
                self.problem = Some(refusal.to_string());
                break;
            }
        }
        if let Live::On(mut socket) = std::mem::replace(&mut self.live, Live::Off) {
            // A live session is paid for until it is closed.
            let _ = timeout(self.patience.socket, socket.as_mut().close(None)).await;
        }
        self.problem
    }

    fn is_done(&self) -> bool {
        self.stopped && self.pieces.is_empty()
    }

    async fn next(&mut self, input: &mut Receiver<Input>) -> Happened {
        // The requests for pieces have a limit of their own.
        let waits = !self.stopped || matches!(self.live, Live::On(_));
        let opening = async {
            match &mut self.live {
                Live::Opening(opening) => Happened::Opened(opening.await),
                Live::On(socket) => Happened::Message(socket.next().await),
                Live::Waiting | Live::Off => pending().await,
            }
        };
        let writing = async {
            match &mut self.writing {
                Some(writing) => writing.await,
                None => pending().await,
            }
        };
        tokio::select! {
            heard = input.recv() => Happened::Input(heard),
            happened = opening => happened,
            written = writing => Happened::Written(written),
            () = sleep_until(self.until), if waits => Happened::Late,
        }
    }

    async fn hear(&mut self, sound: &[i16]) -> Result<(), Refusal> {
        if self.stopped {
            return Ok(());
        }
        self.until = Instant::now() + self.patience.sound;
        if matches!(self.live, Live::Waiting) {
            self.live = Live::Opening(open(
                self.openrouter.clone(),
                self.models.clone(),
                self.patience.live,
            ));
        }
        let room = self.patience.whole - self.heard;
        for part in sound[..sound.len().min(room)].chunks(SHORT) {
            self.heard += part.len();
            let piece = self.ear.hear(part);
            let ends = piece.is_some();
            self.pieces.extend(piece.map(Arc::new));
            self.tell_live(part, ends).await;
        }
        if self.heard >= self.patience.whole {
            self.end(format!(
                "Dictation stops after {} minutes. Start it again to go on.",
                MAX_DICTATION_SECONDS / 60
            ))
            .await;
        } else if self.ear.quiet() >= self.patience.silence {
            self.end("Nothing was heard for a minute, so dictation stopped.".into())
                .await;
        }
        Ok(())
    }

    /// Finishes with what was said until now, and says why.
    async fn end(&mut self, why: String) {
        self.problem = Some(why);
        self.stop().await;
    }

    async fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        if let Some(piece) = self.ear.finish() {
            self.pieces.push_back(Arc::new(piece));
            self.tell_live(&[0; TAIL], true).await;
        }
        self.until = Instant::now() + self.patience.last_words;
    }

    async fn late(&mut self) {
        if self.stopped {
            self.live_is_gone("the last words did not come");
        } else {
            self.end("No sound arrived for some seconds, so dictation stopped.".into())
                .await;
        }
    }

    /// Sends sound to the live model if it is there.
    async fn tell_live(&mut self, sound: &[i16], commit: bool) {
        let Live::On(socket) = &mut self.live else {
            return;
        };
        let message = Message::text(scribe::sound(sound, commit));
        match timeout(self.patience.socket, socket.send(message)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => self.live_is_gone(&error.to_string()),
            Err(_) => self.live_is_gone("it takes no more sound"),
        }
    }

    async fn opened(&mut self, opened: Result<Box<Socket>, Refusal>) -> Result<(), Refusal> {
        match opened {
            Ok(socket) => self.live = Live::On(socket),
            // The other model has the same key.
            Err(Refusal::WrongKey) => return Err(Refusal::WrongKey),
            Err(refusal) => {
                // A live session asks for more credit than a piece costs, so even without
                // credit for it the other model may work.
                tracing::warn!("no live dictation: {refusal}");
                self.without_live(match refusal {
                    Refusal::NoCredit => {
                        "Live dictation asks for more credit than the OpenRouter account has."
                    }
                    Refusal::NoSuchModel => "OpenRouter does not offer the live model.",
                    _ => "The live model does not answer.",
                });
                return Ok(());
            }
        }
        self.listening_live();
        // What was said while it opened.
        for piece in self.pieces.clone() {
            self.catch_up(&piece, true).await;
        }
        let unfinished = self.ear.unfinished().to_vec();
        self.catch_up(&unfinished, false).await;
        if self.stopped {
            self.until = Instant::now() + self.patience.last_words;
        }
        Ok(())
    }

    async fn catch_up(&mut self, sound: &[i16], commit: bool) {
        let last = sound.len().div_ceil(PART).saturating_sub(1);
        for (at, part) in sound.chunks(PART).enumerate() {
            self.tell_live(part, commit && at == last).await;
        }
    }

    fn answered(&mut self, message: Option<Result<Message, tungstenite::Error>>) {
        let text = match message {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Close(frame))) => {
                let why = frame.map_or("it closed".to_owned(), |frame| {
                    format!("it closed with {}", frame.code)
                });
                return self.live_is_gone(&why);
            }
            Some(Ok(_)) => return,
            Some(Err(error)) => return self.live_is_gone(&error.to_string()),
            None => return self.live_is_gone("it closed"),
        };
        match scribe::read(&text) {
            Said::Heard(text) => (self.say)(DictationEvent::Heard { text: clean(&text) }),
            Said::Written(text) => {
                self.pieces.pop_front();
                self.until = Instant::now()
                    + if self.stopped {
                        self.patience.last_words
                    } else {
                        self.patience.sound
                    };
                self.wrote(&text);
            }
            Said::Failed(why) => self.live_is_gone(&why),
            Said::Started | Said::Other => {}
        }
    }

    /// From now on the other model writes, starting with what the live one still owed.
    fn live_is_gone(&mut self, why: &str) {
        tracing::warn!("live dictation ended early: {why}");
        self.without_live("The live model stopped answering.");
    }

    fn without_live(&mut self, reason: &str) {
        self.live = Live::Off;
        (self.say)(DictationEvent::Heard {
            text: String::new(),
        });
        self.listening(Some(reason.to_owned()));
    }

    fn listening(&self, reason: Option<String>) {
        (self.say)(DictationEvent::Listening {
            live: false,
            reason,
        });
    }

    fn listening_live(&self) {
        (self.say)(DictationEvent::Listening {
            live: true,
            reason: None,
        });
    }

    /// Sends the next piece when no live model does it. One at a time, to keep their order.
    fn write_next(&mut self) {
        if self.writing.is_some() || !matches!(self.live, Live::Off) {
            return;
        }
        let Some(piece) = self.pieces.front().cloned() else {
            return;
        };
        let (openrouter, models) = (self.openrouter.clone(), self.models.clone());
        let again = self.patience.again;
        self.writing = Some(Box::pin(async move {
            let write = || openrouter.write(&models.pieces, &models.language, &piece);
            match write().await {
                Err(refusal) if refusal.is_passing() => {
                    let after = match refusal {
                        Refusal::TooMany { after: Some(after) } => after.min(MOST_AFTER),
                        _ => again,
                    };
                    sleep(after).await;
                    write().await
                }
                done => done,
            }
        }));
    }

    fn written(&mut self, written: Result<String, Refusal>) -> Result<(), Refusal> {
        self.writing = None;
        let text = written?;
        self.pieces.pop_front();
        self.wrote(&text);
        Ok(())
    }

    fn wrote(&self, text: &str) {
        (self.say)(DictationEvent::Written { text: clean(text) });
    }
}

/// Opens the live model and waits until it takes sound.
fn open(
    openrouter: Arc<OpenRouter>,
    models: DictationSettings,
    patience: Duration,
) -> BoxFuture<'static, Result<Box<Socket>, Refusal>> {
    Box::pin(async move {
        let opening = async {
            let mut socket = openrouter.listen(&models.live, &models.language).await?;
            while let Some(message) = socket.next().await {
                let Ok(message) = message else { break };
                let Message::Text(text) = message else {
                    continue;
                };
                match scribe::read(&text) {
                    Said::Started => return Ok(Box::new(socket)),
                    Said::Failed(why) => return Err(Refusal::Other(why)),
                    _ => {}
                }
            }
            Err(Refusal::Unreachable)
        };
        timeout(patience, opening)
            .await
            .unwrap_or(Err(Refusal::Unreachable))
    })
}

/// One line without anything invisible: it goes into a text field that the person sends.
fn clean(text: &str) -> String {
    let spaced: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    rustycrew_connect_api::link::plain(&spaced, MAX_TEXT_CHARS)
}

//! The DevTools protocol over a pipe: JSON messages, each with a zero byte at its end.

use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, oneshot},
};

/// How long the browser may take to answer, unless the caller knows better.
pub const PATIENCE: Duration = Duration::from_secs(15);
/// The method of the event that stands for a message too large to be read. Its `method` is the
/// one of that message, its `targetId` the page that it is about, where the browser says so.
pub const TOO_LARGE: &str = "RustyCrew.tooLarge";
/// Far above every picture. What a page says may have any size.
const MAX_MESSAGE: usize = 32 << 20;
/// What is kept for the next message once a large one was read.
const KEPT: usize = 1 << 20;
/// How much of a message that is passed over is looked at, at both ends.
const ENDS: usize = 256;
/// Events that nobody took yet. The browser waits when there are more.
const BACKLOG: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CdpError {
    #[error("the browser stopped")]
    Closed,
    #[error("the page did not answer in time")]
    Late,
    /// What the browser said.
    #[error("{0}")]
    Refused(String),
    #[error("the answer is too large")]
    TooLarge,
}

/// Something that happened in the browser.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// The page it happened in. `None` for the browser itself.
    pub session: Option<String>,
    pub method: String,
    pub params: Value,
}

type Waiting = HashMap<u64, oneshot::Sender<Result<Value, CdpError>>>;

/// Sends commands to the browser. Clones share the pipe.
#[derive(Clone)]
pub struct Cdp {
    out: mpsc::UnboundedSender<Vec<u8>>,
    /// `None` once the pipe is closed.
    waiting: Arc<Mutex<Option<Waiting>>>,
    last: Arc<AtomicU64>,
}

impl Cdp {
    /// Must be called inside a runtime. The channel of events ends with the browser.
    pub fn new(
        from: impl AsyncRead + Send + Unpin + 'static,
        to: impl AsyncWrite + Send + Unpin + 'static,
    ) -> (Self, mpsc::Receiver<Event>) {
        let (out, messages) = mpsc::unbounded_channel();
        let (events, received) = mpsc::channel(BACKLOG);
        let cdp = Self {
            out,
            waiting: Arc::new(Mutex::new(Some(HashMap::new()))),
            last: Arc::default(),
        };
        tokio::spawn(write_all(to, messages));
        tokio::spawn(read_all(from, cdp.waiting.clone(), events));
        (cdp, received)
    }

    fn waiting(&self) -> MutexGuard<'_, Option<Waiting>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_closed(&self) -> bool {
        self.waiting().is_none()
    }

    /// Sends a command without waiting for its answer. Commands arrive in the order they were
    /// sent.
    pub fn tell(&self, session: Option<&str>, method: &str, params: Value) {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        self.write(id, session, method, params);
    }

    fn write(&self, id: u64, session: Option<&str>, method: &str, params: Value) {
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = session.into();
        }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        // Fails when the browser is gone, which the reader reports.
        let _ = self.out.send(bytes);
    }

    pub async fn call(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, CdpError> {
        self.call_within(PATIENCE, session, method, params).await
    }

    pub async fn call_within(
        &self,
        patience: Duration,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, CdpError> {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (reply, answer) = oneshot::channel();
        match &mut *self.waiting() {
            Some(waiting) => waiting.insert(id, reply),
            None => return Err(CdpError::Closed),
        };
        // Also when the caller stops waiting.
        let _forget = Forget { cdp: self, id };
        self.write(id, session, method, params);
        match tokio::time::timeout(patience, answer).await {
            Ok(answer) => answer.unwrap_or(Err(CdpError::Closed)),
            Err(_) => Err(CdpError::Late),
        }
    }
}

struct Forget<'a> {
    cdp: &'a Cdp,
    id: u64,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        if let Some(waiting) = &mut *self.cdp.waiting() {
            waiting.remove(&self.id);
        }
    }
}

async fn write_all(
    mut to: impl AsyncWrite + Unpin,
    mut messages: mpsc::UnboundedReceiver<Vec<u8>>,
) {
    while let Some(message) = messages.recv().await {
        if to.write_all(&message).await.is_err() || to.flush().await.is_err() {
            return;
        }
    }
}

/// The two ends of a message that is too large.
#[derive(Debug, Default)]
struct Passed {
    head: Vec<u8>,
    tail: Vec<u8>,
}

impl Passed {
    fn pass(&mut self, part: &[u8]) {
        self.tail
            .extend_from_slice(&part[part.len().saturating_sub(ENDS)..]);
        let extra = self.tail.len().saturating_sub(ENDS);
        self.tail.drain(..extra);
    }

    /// The number of the command that it answers.
    fn id(&self) -> Option<u64> {
        let head = String::from_utf8_lossy(&self.head);
        let (number, _) = head.strip_prefix("{\"id\":")?.split_once(',')?;
        number.parse().ok()
    }

    /// The browser puts the method first and the session last. Quotes inside of a text come
    /// with a backslash, so a page cannot write either.
    fn event(&self) -> Option<Event> {
        let (head, tail) = (
            String::from_utf8_lossy(&self.head),
            String::from_utf8_lossy(&self.tail),
        );
        let (method, rest) = head.strip_prefix("{\"method\":\"")?.split_once('"')?;
        let target = rest.split_once("\"targetId\":\"");
        let target = target.and_then(|(_, rest)| rest.split_once('"'));
        let session = tail
            .strip_suffix("\"}")
            .and_then(|tail| tail.rsplit_once("\"sessionId\":\""));
        Some(Event {
            session: session.map(|(_, session)| session.to_owned()),
            method: TOO_LARGE.to_owned(),
            params: json!({ "method": method, "targetId": target.map(|(id, _)| id) }),
        })
    }
}

/// Reads up to the next zero byte. `None` at the end, also in the middle of a message. What is
/// longer than `limit` is passed over.
async fn read_message(
    from: &mut (impl AsyncBufRead + Unpin),
    message: &mut Vec<u8>,
    limit: usize,
) -> Option<Result<(), Passed>> {
    message.clear();
    message.shrink_to(KEPT);
    let mut passed: Option<Passed> = None;
    loop {
        let bytes = from
            .fill_buf()
            .await
            .ok()
            .filter(|bytes| !bytes.is_empty())?;
        let end = bytes.iter().position(|byte| *byte == 0);
        let part = &bytes[..end.unwrap_or(bytes.len())];
        if passed.is_none() && message.len() + part.len() > limit {
            let mut begun = Passed::default();
            begun.pass(message);
            message.extend_from_slice(&part[..part.len().min(ENDS)]);
            message.truncate(ENDS);
            begun.head = std::mem::take(message);
            passed = Some(begun);
        }
        match &mut passed {
            Some(passed) => passed.pass(part),
            None => message.extend_from_slice(part),
        }
        let used = part.len() + usize::from(end.is_some());
        from.consume(used);
        if end.is_some() {
            return Some(passed.map_or(Ok(()), Err));
        }
    }
}

async fn read_all(
    from: impl AsyncRead + Unpin,
    waiting: Arc<Mutex<Option<Waiting>>>,
    events: mpsc::Sender<Event>,
) {
    let mut from = BufReader::with_capacity(256 * 1024, from);
    let mut message = Vec::new();
    while let Some(read) = read_message(&mut from, &mut message, MAX_MESSAGE).await {
        let event = match read {
            Err(passed) => {
                tracing::debug!("the browser sent a message that is too large");
                match passed.id() {
                    Some(id) => answer(&waiting, id, Err(CdpError::TooLarge)),
                    None => passed.event(),
                }
            }
            Ok(()) => match serde_json::from_slice(&message) {
                Ok(value @ Value::Object(_)) => receive(value, &waiting),
                Ok(_) => {
                    tracing::warn!("the browser sent something that is no message");
                    None
                }
                Err(error) => {
                    tracing::warn!("the browser sent something unreadable: {error}");
                    None
                }
            },
        };
        if let Some(event) = event {
            let _ = events.send(event).await;
        }
    }
    // Whoever waits is told by the end of its channel.
    waiting
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
}

/// Hands an answer to whoever waits for it.
fn answer(
    waiting: &Mutex<Option<Waiting>>,
    id: u64,
    answer: Result<Value, CdpError>,
) -> Option<Event> {
    let mut waiting = waiting.lock().unwrap_or_else(PoisonError::into_inner);
    let reply = waiting.as_mut()?.remove(&id)?;
    // Nobody may wait for it any more.
    let _ = reply.send(answer);
    None
}

/// Takes an answer to its command, and gives an event back.
fn receive(mut message: Value, waiting: &Mutex<Option<Waiting>>) -> Option<Event> {
    if let Some(id) = message["id"].as_u64() {
        let result = match message.get("error") {
            Some(error) => Err(CdpError::Refused(
                error["message"].as_str().unwrap_or("it failed").to_owned(),
            )),
            None => Ok(message["result"].take()),
        };
        return answer(waiting, id, result);
    }
    let Value::String(method) = message["method"].take() else {
        return None;
    };
    Some(Event {
        session: message["sessionId"].as_str().map(str::to_owned),
        method,
        params: message["params"].take(),
    })
}

#[cfg(test)]
#[path = "cdp_tests.rs"]
mod tests;

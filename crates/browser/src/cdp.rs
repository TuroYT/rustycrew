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
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, oneshot},
};

/// How long the browser may take to answer, unless the caller knows better.
pub const PATIENCE: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CdpError {
    #[error("the browser stopped")]
    Closed,
    #[error("the page did not answer in time")]
    Late,
    /// What the browser said.
    #[error("{0}")]
    Refused(String),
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
    ) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (out, messages) = mpsc::unbounded_channel();
        let (events, received) = mpsc::unbounded_channel();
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

async fn read_all(
    from: impl AsyncRead + Unpin,
    waiting: Arc<Mutex<Option<Waiting>>>,
    events: mpsc::UnboundedSender<Event>,
) {
    let mut from = BufReader::with_capacity(256 * 1024, from);
    let mut message = Vec::new();
    loop {
        message.clear();
        match from.read_until(0, &mut message).await {
            Ok(1..) if message.last() == Some(&0) => {}
            // The end, or a message cut off by it.
            _ => break,
        }
        message.pop();
        match serde_json::from_slice(&message) {
            Ok(value @ Value::Object(_)) => receive(value, &waiting, &events),
            Ok(_) => tracing::warn!("the browser sent something that is no message"),
            Err(error) => tracing::warn!("the browser sent something unreadable: {error}"),
        }
    }
    // Whoever waits is told by the end of its channel.
    waiting
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
}

fn receive(
    mut message: Value,
    waiting: &Mutex<Option<Waiting>>,
    events: &mpsc::UnboundedSender<Event>,
) {
    if let Some(id) = message["id"].as_u64() {
        let mut waiting = waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(reply) = waiting.as_mut().and_then(|waiting| waiting.remove(&id)) else {
            return;
        };
        let answer = match message.get("error") {
            Some(error) => Err(CdpError::Refused(
                error["message"].as_str().unwrap_or("it failed").to_owned(),
            )),
            None => Ok(message["result"].take()),
        };
        // Nobody waits for it any more.
        let _ = reply.send(answer);
        return;
    }
    let Value::String(method) = message["method"].take() else {
        return;
    };
    let event = Event {
        session: message["sessionId"].as_str().map(str::to_owned),
        method,
        params: message["params"].take(),
    };
    let _ = events.send(event);
}

#[cfg(test)]
#[path = "cdp_tests.rs"]
mod tests;

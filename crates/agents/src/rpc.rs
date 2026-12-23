//! A small JSON-RPC peer for agents that speak it over stdio, one message per line.
//!
//! Both sides send requests, so [`Peer::receive`] sorts every line into an answer to
//! one of ours, which it delivers, or something the driver has to handle.

use crate::AgentError;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    fmt,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::{mpsc, oneshot};

pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;

/// An error object, received or to send.
#[derive(Clone, Debug, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new(METHOD_NOT_FOUND, format!("{method} is not supported"))
    }

    fn parse(error: &Value) -> Self {
        let message = error["message"].as_str().filter(|text| !text.is_empty());
        Self {
            code: error["code"].as_i64().unwrap_or(INTERNAL_ERROR),
            message: message.unwrap_or("the agent reported an error").to_owned(),
            data: error.get("data").filter(|data| !data.is_null()).cloned(),
        }
    }

    fn to_value(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(data) = &self.data {
            error["data"] = data.clone();
        }
        error
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (error {})", self.message, self.code)
    }
}

/// Why a request has no result.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CallError {
    #[error("{0}")]
    Rpc(RpcError),
    #[error("the agent ended before answering")]
    Closed,
}

impl From<CallError> for AgentError {
    fn from(error: CallError) -> Self {
        Self::Protocol(error.to_string())
    }
}

/// What the other side expects us to handle.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// Must be answered once with [`Peer::respond`], echoing `id`.
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
}

type Pending = HashMap<u64, oneshot::Sender<Result<Value, CallError>>>;

/// Cheap to clone. All clones share the request ids and the pending answers.
#[derive(Clone, Debug)]
pub struct Peer {
    outbox: mpsc::UnboundedSender<String>,
    /// Whether messages carry `"jsonrpc": "2.0"`. Codex leaves it out.
    versioned: bool,
    next_id: Arc<AtomicU64>,
    /// `None` once closed.
    pending: Arc<Mutex<Option<Pending>>>,
}

impl Peer {
    pub fn new(outbox: mpsc::UnboundedSender<String>, versioned: bool) -> Self {
        Self {
            outbox,
            versioned,
            next_id: Arc::new(AtomicU64::new(1)),
            pending: Arc::new(Mutex::new(Some(Pending::new()))),
        }
    }

    /// Sends a request at once. The returned future resolves with its answer; dropping
    /// it only discards the answer.
    pub fn request(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, CallError>> + Send + 'static {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        if let Some(pending) = self.pending().as_mut() {
            pending.retain(|_, waiting| !waiting.is_closed());
            pending.insert(id, tx);
        }
        self.send(json!({ "id": id, "method": method, "params": params }));
        async move { rx.await.unwrap_or(Err(CallError::Closed)) }
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.send(json!({ "method": method, "params": params }));
    }

    /// Answers a request received as [`Incoming::Request`].
    pub fn respond(&self, id: &Value, answer: Result<Value, RpcError>) {
        self.send(match answer {
            Ok(result) => json!({ "id": id, "result": result }),
            Err(error) => json!({ "id": id, "error": error.to_value() }),
        });
    }

    /// Handles one line. `None` when it was an answer, or not a message at all.
    pub fn receive(&self, line: &str) -> Option<Incoming> {
        let Ok(Value::Object(mut message)) = serde_json::from_str(line) else {
            tracing::debug!(bytes = line.len(), "skipped a line that is not JSON-RPC");
            return None;
        };
        let id = message.remove("id").filter(|id| !id.is_null());
        let Some(Value::String(method)) = message.remove("method") else {
            self.settle(id, message);
            return None;
        };
        let params = message.remove("params").unwrap_or(Value::Null);
        Some(match id {
            Some(id) => Incoming::Request { id, method, params },
            None => Incoming::Notification { method, params },
        })
    }

    /// Fails every pending request, and every later one. Call it when the process ends.
    pub fn close(&self) {
        *self.pending() = None;
    }

    fn settle(&self, id: Option<Value>, mut message: Map<String, Value>) {
        // Some agents send our numeric ids back as strings.
        let id = id.and_then(|id| match id {
            Value::String(text) => text.parse().ok(),
            id => id.as_u64(),
        });
        let waiting = id.and_then(|id| self.pending().as_mut()?.remove(&id));
        let Some(waiting) = waiting else {
            tracing::debug!(?id, "skipped an answer nobody waits for");
            return;
        };
        let answer = match message.remove("error").filter(|error| !error.is_null()) {
            Some(error) => Err(CallError::Rpc(RpcError::parse(&error))),
            None => Ok(message.remove("result").unwrap_or(Value::Null)),
        };
        // The caller may have stopped waiting.
        let _ = waiting.send(answer);
    }

    fn send(&self, mut message: Value) {
        if self.versioned {
            message["jsonrpc"] = "2.0".into();
        }
        // A closed queue means the process ended, which the driver learns by itself.
        let _ = self.outbox.send(message.to_string());
    }

    fn pending(&self) -> MutexGuard<'_, Option<Pending>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(versioned: bool) -> (Peer, mpsc::UnboundedReceiver<String>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Peer::new(tx, versioned), rx)
    }

    fn sent(rx: &mut mpsc::UnboundedReceiver<String>) -> Value {
        serde_json::from_str(&rx.try_recv().unwrap()).unwrap()
    }

    #[tokio::test]
    async fn answers_reach_their_request_in_any_order() {
        let (peer, mut rx) = peer(true);
        let first = peer.request("a", json!({"x": 1}));
        let second = peer.request("b", Value::Null);
        assert_eq!(
            sent(&mut rx),
            json!({"jsonrpc": "2.0", "id": 1, "method": "a", "params": {"x": 1}})
        );
        assert_eq!(peer.receive(r#"{"id":2,"result":"two"}"#), None);
        assert_eq!(peer.receive(r#"{"id":"1","result":"one"}"#), None);
        assert_eq!(first.await, Ok("one".into()));
        assert_eq!(second.await, Ok("two".into()));
    }

    #[tokio::test]
    async fn errors_are_mapped() {
        let (peer, _rx) = peer(false);
        let call = peer.request("a", Value::Null);
        peer.receive(r#"{"id":1,"error":{"code":-32000,"message":"Sign in","data":{"k":1}}}"#);
        let Err(CallError::Rpc(error)) = call.await else {
            panic!("not an error");
        };
        assert_eq!((error.code, error.data), (-32000, Some(json!({"k": 1}))));

        let call = peer.request("a", Value::Null);
        peer.receive(r#"{"id":2,"error":{}}"#);
        let error = AgentError::from(call.await.unwrap_err()).to_string();
        assert_eq!(error, "the agent reported an error (error -32603)");
    }

    #[test]
    fn requests_and_notifications_are_told_apart() {
        let (peer, mut rx) = peer(false);
        // The other side numbers its own requests: id 1 is not an answer to ours.
        let _call = peer.request("mine", Value::Null);
        sent(&mut rx);
        assert_eq!(
            peer.receive(r#"{"id":1,"method":"ask","params":{"q":true}}"#),
            Some(Incoming::Request {
                id: 1.into(),
                method: "ask".into(),
                params: json!({"q": true}),
            })
        );
        assert_eq!(
            peer.receive(r#"{"id":null,"method":"tick"}"#),
            Some(Incoming::Notification {
                method: "tick".into(),
                params: Value::Null,
            })
        );
        peer.respond(&"x-1".into(), Ok(json!({})));
        assert_eq!(sent(&mut rx), json!({"id": "x-1", "result": {}}));
        peer.respond(&1.into(), Err(RpcError::method_not_found("ask")));
        assert_eq!(sent(&mut rx)["error"]["code"], METHOD_NOT_FOUND);
    }

    #[tokio::test]
    async fn junk_is_skipped() {
        let (peer, _rx) = peer(false);
        let call = peer.request("a", Value::Null);
        for line in ["", "starting up", "[1]", "{}", r#"{"id":99,"result":1}"#] {
            assert_eq!(peer.receive(line), None, "{line}");
        }
        peer.receive(r#"{"id":1}"#);
        assert_eq!(call.await, Ok(Value::Null));
    }

    #[tokio::test]
    async fn closing_fails_every_request() {
        let (peer, _rx) = peer(false);
        let before = peer.request("a", Value::Null);
        peer.clone().close();
        assert_eq!(before.await, Err(CallError::Closed));
        assert_eq!(peer.request("b", Value::Null).await, Err(CallError::Closed));
    }

    #[tokio::test]
    async fn abandoned_requests_do_not_pile_up() {
        let (peer, _rx) = peer(false);
        for _ in 0..100 {
            drop(peer.request("a", Value::Null));
        }
        assert!(peer.pending().as_ref().unwrap().len() <= 1);
    }

    #[tokio::test]
    async fn concurrent_callers_get_their_own_answer() {
        let (peer, mut rx) = peer(false);
        let calls: Vec<_> = (0..50)
            .map(|n| {
                let peer = peer.clone();
                tokio::spawn(async move { (n, peer.request("echo", json!(n)).await) })
            })
            .collect();
        for _ in 0..50 {
            let request: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
            let answer = json!({"id": request["id"], "result": request["params"]});
            peer.receive(&answer.to_string());
        }
        for call in calls {
            let (n, answer) = call.await.unwrap();
            assert_eq!(answer, Ok(json!(n)));
        }
    }
}

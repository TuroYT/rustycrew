//! RustyCrew's tools for agents, over MCP streamable HTTP at `/mcp`.
//!
//! Written by hand on `serde_json`. The server keeps no session: every request stands
//! alone and is answered with plain JSON. It speaks both eras of the protocol on the same
//! endpoint, told apart by the body alone:
//!
//! - a request with `_meta["io.modelcontextprotocol/protocolVersion"]` is served as the
//!   2026-07-28 revision asks, without any handshake;
//! - `initialize` selects a legacy revision (2024-11-05 to 2025-11-25), which only
//!   changes what `initialize` answers: nothing is remembered between requests.
//!
//! The HTTP layer decides status codes. An error here is a JSON-RPC error in a 200 reply.

mod args;
mod delegate;
#[cfg(test)]
mod fixtures;
pub(crate) mod rules;
mod schedules;
mod threads;
mod tools;

#[cfg(test)]
mod tests;

use crate::{Shared, util::internal};
use args::Args;
use rustycrew_proto::{RpcError, Thread, ThreadId};
use serde_json::{Value, json};

const MODERN: &str = "2026-07-28";
/// Newest first. The first one answers a client that asks for a version we do not know.
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";

const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;

const INSTRUCTIONS: &str = "These tools let you work with the other threads of RustyCrew. \
Call crew_overview first. Use delegate_task to hand a self-contained task to another thread and get its answer back, \
thread_read to see what a thread did, and thread_send to message one. You cannot answer a thread's questions or approvals: \
when one waits for a person, tell the user. A thread never gets more rights than yours.";

/// A tool call that failed in a way its caller can read and act on.
#[derive(Debug)]
pub struct ToolError(pub String);

impl ToolError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl From<RpcError> for ToolError {
    fn from(error: RpcError) -> Self {
        Self(error.message)
    }
}

pub type ToolResult = Result<Value, ToolError>;

/// The thread whose agent calls, as it is when the call starts.
pub struct Ctx {
    pub app: Shared,
    pub me: Thread,
}

/// Answers one JSON-RPC message from the agent of `thread`. `None` for a notification,
/// which the HTTP layer answers with 202.
pub async fn handle(app: Shared, thread: ThreadId, body: Value) -> Option<Value> {
    match body {
        Value::Array(messages) if messages.is_empty() => Some(error_reply(
            Value::Null,
            INVALID_REQUEST,
            "An empty batch is not a request.",
            None,
        )),
        // Batches were dropped from the protocol, but older clients may still send one.
        Value::Array(messages) => {
            let mut replies = Vec::new();
            for message in messages {
                if let Some(reply) = handle_one(&app, &thread, message).await {
                    replies.push(reply);
                }
            }
            (!replies.is_empty()).then_some(Value::Array(replies))
        }
        message => handle_one(&app, &thread, message).await,
    }
}

async fn handle_one(app: &Shared, thread: &ThreadId, message: Value) -> Option<Value> {
    let Some(fields) = message.as_object() else {
        return Some(error_reply(
            Value::Null,
            INVALID_REQUEST,
            "A request is a JSON object.",
            None,
        ));
    };
    let id = fields.get("id").cloned();
    let Some(method) = fields.get("method").and_then(Value::as_str) else {
        // A reply to something we never asked, or garbage. Only a request wants an answer.
        let wants_answer = id.as_ref().is_some_and(|id| !id.is_null())
            && !fields.contains_key("result")
            && !fields.contains_key("error");
        return wants_answer.then(|| {
            error_reply(
                id.unwrap_or(Value::Null),
                INVALID_REQUEST,
                "The request has no method.",
                None,
            )
        });
    };
    // No id: a notification, which never gets an answer, known or not.
    let id = id?;
    let params = fields.get("params");
    let version = match requested_version(params) {
        Ok(version) => version,
        Err(error) => return Some(with_id(error, id)),
    };
    let modern = version == Some(MODERN);
    let outcome = match method {
        "initialize" => Ok(initialize(params)),
        "server/discover" => Ok(discover()),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools::all() })),
        "tools/call" => call_tool(app, thread, params).await,
        _ => Err(Failure(
            METHOD_NOT_FOUND,
            format!("This server has no method “{method}”."),
        )),
    };
    Some(match outcome {
        Ok(mut result) => {
            if modern {
                mark_modern(&mut result);
            }
            json!({ "jsonrpc": "2.0", "id": id, "result": result })
        }
        Err(Failure(code, message)) => error_reply(id, code, &message, None),
    })
}

/// A request that cannot be served at all, as opposed to a tool that failed: the
/// JSON-RPC error code and what to tell the client.
struct Failure(i64, String);

/// The version a request names in its `_meta`, if any. An unknown one is an error.
fn requested_version(params: Option<&Value>) -> Result<Option<&str>, Value> {
    let Some(version) = params
        .and_then(|params| params.get("_meta"))
        .and_then(|meta| meta.get(VERSION_KEY))
    else {
        return Ok(None);
    };
    let known = version
        .as_str()
        .filter(|version| *version == MODERN || LEGACY.contains(version));
    known.map(Some).ok_or_else(|| {
        let supported: Vec<&str> = std::iter::once(MODERN).chain(LEGACY).collect();
        error_reply(
            Value::Null,
            UNSUPPORTED_VERSION,
            "Unsupported protocol version",
            Some(json!({ "supported": supported, "requested": version })),
        )
    })
}

fn with_id(mut reply: Value, id: Value) -> Value {
    if let Some(fields) = reply.as_object_mut() {
        fields.insert("id".into(), id);
    }
    reply
}

fn error_reply(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if let (Some(data), Some(fields)) = (data, error.as_object_mut()) {
        fields.insert("data".into(), data);
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

fn server_info() -> Value {
    json!({
        "name": "rustycrew",
        "title": rustycrew_proto::PRODUCT,
        "version": env!("CARGO_PKG_VERSION"),
    })
}

/// What a 2026-07-28 result carries besides its own fields.
fn mark_modern(result: &mut Value) {
    let Some(fields) = result.as_object_mut() else {
        return;
    };
    fields.insert("resultType".into(), json!("complete"));
    let meta = fields.entry("_meta").or_insert_with(|| json!({}));
    if let Some(meta) = meta.as_object_mut() {
        meta.insert(SERVER_INFO_KEY.into(), server_info());
    }
}

fn capabilities() -> Value {
    json!({ "tools": { "listChanged": false } })
}

/// The newest legacy revision we know that is not newer than the one asked for. A
/// client that asks for something unknown is told ours, and decides for itself.
fn initialize(params: Option<&Value>) -> Value {
    let asked = params
        .and_then(|params| params.get("protocolVersion"))
        .and_then(Value::as_str);
    let version = asked
        .filter(|asked| LEGACY.contains(asked))
        .unwrap_or(LEGACY[0]);
    json!({
        "protocolVersion": version,
        "capabilities": capabilities(),
        "serverInfo": server_info(),
        "instructions": INSTRUCTIONS,
    })
}

fn discover() -> Value {
    json!({
        "supportedVersions": std::iter::once(MODERN).chain(LEGACY).collect::<Vec<_>>(),
        "capabilities": capabilities(),
        "instructions": INSTRUCTIONS,
        // The tools do not change while the server runs, but the instructions may.
        "ttlMs": 0,
        "cacheScope": "public",
    })
}

async fn call_tool(
    app: &Shared,
    thread: &ThreadId,
    params: Option<&Value>,
) -> Result<Value, Failure> {
    let invalid = |message: &str| Failure(INVALID_PARAMS, message.to_owned());
    let name = params
        .and_then(|params| params.get("name"))
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("A tool call needs the name of a tool."))?;
    let outcome = match Args::parse(params.and_then(|params| params.get("arguments"))) {
        Ok(args) => run_tool(app, thread, name, &args).await,
        Err(error) => Some(Err(error)),
    };
    let Some(outcome) = outcome else {
        return Err(invalid(&format!("There is no tool called “{name}”.")));
    };
    Ok(match outcome {
        Ok(value) => {
            let text = serde_json::to_string(&value).unwrap_or_default();
            json!({
                "content": [{ "type": "text", "text": text }],
                "structuredContent": value,
                "isError": false,
            })
        }
        Err(ToolError(message)) => json!({
            "content": [{ "type": "text", "text": message }],
            "isError": true,
        }),
    })
}

async fn run_tool(app: &Shared, thread: &ThreadId, name: &str, args: &Args) -> Option<ToolResult> {
    // An unknown name is a protocol error whoever asks, so it is answered before the
    // thread is looked up.
    if !tools::all().iter().any(|tool| tool["name"] == name) {
        return None;
    }
    let me = match app.store.thread(thread).await {
        Ok(Some(me)) => me,
        Ok(None) => {
            return Some(Err(ToolError::new(
                "The thread of this agent no longer exists.",
            )));
        }
        Err(error) => return Some(Err(internal(error).into())),
    };
    let ctx = Ctx {
        app: app.clone(),
        me,
    };
    tools::run(&ctx, name, args).await
}

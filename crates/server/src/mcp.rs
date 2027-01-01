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
mod pages;
pub(crate) mod rules;
mod schedules;
mod secrets;
mod threads;
mod tools;

#[cfg(test)]
mod tests;

use crate::{Shared, browser::Browser, util::internal};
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
when one waits for a person, tell the user. A thread never gets more rights than yours. \
When you need a password, a key or a token from the user, call request_secret: never ask for one in chat.";

/// Told with the tools, whichever they are: nothing else says that the chat shows media.
const MEDIA_INSTRUCTIONS: &str = "Your answers can show pictures, videos and sounds to the user. \
Write ![caption](path/to/file.png), or put the path alone on its own line, with a blank line around it. \
The file must be inside your working folder: copy a screenshot there first, in a folder git ignores, \
write <...> around a path that has spaces, and give each new screenshot a new name, so older messages keep theirs. PNG, JPEG, GIF, WebP, MP4, WebM and common sound formats work, SVG does not. \
Pictures on the web are not loaded, they stay links.";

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

/// What a tool that worked gives back.
pub struct Answer {
    /// Always an object.
    value: Value,
    /// Said instead of the value, for what is not data.
    text: Option<String>,
    /// A JPEG in base64.
    picture: Option<String>,
}

impl From<Value> for Answer {
    fn from(value: Value) -> Self {
        Self {
            value,
            text: None,
            picture: None,
        }
    }
}

impl Answer {
    fn into_result(self) -> Value {
        // Claude Code gives its model the structured content instead of the content
        // when there is one: a text of its own goes without.
        let structured = self.text.is_none();
        let text = self.text.unwrap_or_else(|| self.value.to_string());
        let mut content = vec![json!({ "type": "text", "text": text })];
        if let Some(data) = self.picture {
            content.push(json!({ "type": "image", "data": data, "mimeType": "image/jpeg" }));
        }
        let mut result = json!({ "content": content, "isError": false });
        if structured {
            result["structuredContent"] = self.value;
        }
        result
    }
}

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
        "initialize" => Ok(initialize(params, &Offer::to(app, thread).await)),
        "server/discover" => Ok(discover(&Offer::to(app, thread).await)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": Offer::to(app, thread).await.tools() })),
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
fn initialize(params: Option<&Value>, offer: &Offer) -> Value {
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
        "instructions": offer.instructions(),
    })
}

fn discover(offer: &Offer) -> Value {
    json!({
        "supportedVersions": std::iter::once(MODERN).chain(LEGACY).collect::<Vec<_>>(),
        "capabilities": capabilities(),
        "instructions": offer.instructions(),
        // Settings change what is offered, and each project may have its own.
        "ttlMs": 0,
        "cacheScope": "private",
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
        Ok(answer) => answer.into_result(),
        Err(ToolError(message)) => json!({
            "content": [{ "type": "text", "text": message }],
            "isError": true,
        }),
    })
}

/// Which tools the agent of a thread gets, as the settings are now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    crew: bool,
    pages: bool,
}

impl Offer {
    pub async fn of(app: &Shared, thread: &Thread) -> Result<Self, RpcError> {
        let settings = app.store.settings().await.map_err(internal)?;
        Ok(Self {
            crew: settings.agent_tools,
            // A side conversation has no panel of its own where the user would see the page.
            pages: !thread.is_side() && Browser::is_for_agents(app, &thread.project_id).await?,
        })
    }

    /// Nothing when it cannot be told: a call then says why.
    async fn to(app: &Shared, thread: &ThreadId) -> Self {
        match context(app, thread).await {
            Ok(ctx) => Self::of(app, &ctx.me).await.unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    fn tools(&self) -> Vec<Value> {
        let crew = self.crew.then(tools::all).into_iter().flatten();
        let pages = self.pages.then(pages::all).into_iter().flatten();
        crew.chain(pages).collect()
    }

    fn instructions(&self) -> String {
        let crew = self.crew.then_some(INSTRUCTIONS);
        let pages = self.pages.then_some(pages::INSTRUCTIONS);
        let media = Some(MEDIA_INSTRUCTIONS);
        let all: Vec<&str> = crew.into_iter().chain(pages).chain(media).collect();
        all.join("\n\n")
    }
}

async fn context(app: &Shared, thread: &ThreadId) -> Result<Ctx, ToolError> {
    let me = app.store.thread(thread).await.map_err(internal)?;
    let me = me.ok_or_else(|| ToolError::new("The thread of this agent no longer exists."))?;
    let app = app.clone();
    Ok(Ctx { app, me })
}

async fn run_tool(
    app: &Shared,
    thread: &ThreadId,
    name: &str,
    args: &Args,
) -> Option<Result<Answer, ToolError>> {
    // An unknown name is a protocol error whoever asks, so it is answered before the
    // thread is looked up.
    let is_named = |tools: Vec<Value>| tools.iter().any(|tool| tool["name"] == name);
    let is_crew = is_named(tools::all());
    if !is_crew && !is_named(pages::all()) {
        return None;
    }
    let ctx = match context(app, thread).await {
        Ok(ctx) => ctx,
        Err(error) => return Some(Err(error)),
    };
    if !is_crew {
        if ctx.me.is_side() {
            return Some(Err(ToolError::new(
                "A side conversation has no browser. Ask the user to do this in the main thread.",
            )));
        }
        return pages::run(&ctx, name, args).await;
    }
    match app.store.settings().await {
        // An agent that already works keeps the list it was given.
        Ok(settings) if !settings.agent_tools => Some(Err(ToolError::new(
            "The user turned off the RustyCrew tools.",
        ))),
        Ok(_) => tools::run(&ctx, name, args).await,
        Err(error) => Some(Err(internal(error).into())),
    }
}

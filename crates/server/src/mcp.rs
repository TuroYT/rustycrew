//! RustyCrew's tools for agents, over MCP streamable HTTP at `/mcp`.

use crate::Shared;
use rustycrew_proto::ThreadId;
use serde_json::{Value, json};

/// Answers one JSON-RPC message from the agent of `thread`. `None` for a notification,
/// which the HTTP layer answers with 202.
pub async fn handle(_app: Shared, _thread: ThreadId, body: Value) -> Option<Value> {
    let id = body.get("id")?;
    Some(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32601, "message": "This method is not available." },
    }))
}

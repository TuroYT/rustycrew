//! Asking the person for a password or a key, outside the conversation.

use super::{Ctx, ToolError, ToolResult, args::Args};
use crate::{engine::SecretOutcome, secrets::LIFE};
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;

/// Clients give up on a call soon after. The agent calls again to go on waiting.
const MAX_WAIT: u64 = 45;

pub async fn request(ctx: &Ctx, args: &Args) -> ToolResult {
    let name = args.required_text("name")?;
    let reason = args.required_text("reason")?;
    let wait = args.uint("timeout_seconds")?.unwrap_or(MAX_WAIT);
    let wait = Duration::from_secs(wait.clamp(1, MAX_WAIT));
    let engine = &ctx.app.engine;
    let mut answer = engine
        .ask_secret(&ctx.app, &ctx.me.id, &name, &reason)
        .await?;
    let answered = async {
        let seen = answer.wait_for(Option::is_some).await;
        seen.ok().and_then(|seen| seen.clone())
    };
    let outcome = match timeout(wait, answered).await {
        Err(_) => {
            return Ok(json!({
                "status": "waiting",
                "name": name,
                "next": "The person has not answered yet. Call request_secret again with the same name to go on waiting. The card closes when your turn ends. Don't ask for the secret in chat.",
            }));
        }
        Ok(None) => {
            return Err(ToolError::new(
                "The turn ended before the person answered, so the card is closed.",
            ));
        }
        Ok(Some(outcome)) => outcome,
    };
    // Last: an answer whose call was cut off before this is there for the next one.
    engine.secret_read(&ctx.app, &ctx.me.id, &name).await?;
    Ok(match outcome {
        SecretOutcome::Saved(path) => json!({
            "status": "saved",
            "name": name,
            "file": path.to_string_lossy(),
            "expires_in_hours": LIFE.as_secs() / 3600,
            "next": "The secret is the whole content of this file. Use it without showing it: read the file inside the command that needs it, for example TOKEN=\"$(cat \"FILE\")\" command. Never print it, open it with a tool that shows its content, or copy it into code, a commit, a log or a message.",
        }),
        SecretOutcome::Declined => json!({
            "status": "declined",
            "name": name,
            "next": "The person declined. Don't ask for it in chat or in another way. Say what cannot be done without it and go on with the rest.",
        }),
    })
}

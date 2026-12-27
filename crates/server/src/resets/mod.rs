//! Rate limit resets of subscriptions, looked for and used only when a person asks.
//!
//! Codex is asked itself. Claude Code has no way to be asked, so RustyCrew does what it does,
//! with its sign-in, and only when `claude_resets` is on.

mod claude;
#[cfg(test)]
mod tests;

use crate::{Shared, engine::Reply, util::internal};
use rustycrew_agents::{Launch, probe::codex_account};
use rustycrew_proto::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

/// Codex answers from its own server.
const CODEX_PATIENCE: Duration = Duration::from_secs(25);
const UNCONFIRMED: &str = "It could not be confirmed that the reset was used. Trying the same one \
                           again cannot use a second one.";

/// Why no reset was used.
#[derive(Debug, PartialEq, Eq)]
enum Failure {
    /// Nothing was spent.
    Settled(String),
    /// It may have been spent: the same request is made again on the next try.
    Unsure,
}

/// What is known of one account.
#[derive(Default)]
struct Account {
    /// What the last look found. Emptied by a reset, so that the next one needs a new look.
    listed: Vec<String>,
}

type Shelf = Arc<tokio::sync::Mutex<Account>>;

/// One account per sign-in folder: agents that share one share its resets.
#[derive(Default)]
pub struct Accounts(Mutex<HashMap<String, Shelf>>);

/// Which account an entry signs in to.
fn account_of(launch: &Launch) -> String {
    let variable = match launch.driver {
        Driver::Claude => "CLAUDE_CONFIG_DIR",
        _ => "CODEX_HOME",
    };
    let folder = launch.env.get(variable).map_or("", String::as_str);
    format!("{variable}={folder}")
}

impl Accounts {
    fn of(&self, key: String) -> Shelf {
        let mut accounts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        accounts.entry(key).or_default().clone()
    }
}

async fn launch(app: &Shared, agent: &AgentId) -> Reply<(Launch, Settings)> {
    let settings = app.store.settings().await.map_err(internal)?;
    let Some(mut launch) = app.catalog.launch(agent, &settings) else {
        return Err(refused("This agent is turned off or not set up."));
    };
    if !matches!(launch.driver, Driver::Claude | Driver::Codex) {
        return Err(refused("Only Claude Code and Codex have resets."));
    }
    app.config.mark(&mut launch);
    Ok((launch, settings))
}

fn refused(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::External, message.into())
}

fn nothing(why: impl Into<String>) -> Resets {
    Resets {
        none: Some(why.into()),
        ..Resets::default()
    }
}

pub async fn list(app: &Shared, agent: &AgentId) -> Reply<Resets> {
    let (launch, settings) = launch(app, agent).await?;
    if launch.driver == Driver::Claude && !settings.claude_resets {
        return Ok(Resets {
            off: true,
            ..Resets::default()
        });
    }
    let account = app.resets.of(account_of(&launch));
    let mut account = account.lock().await;
    account.listed.clear();
    let found = match launch.driver {
        Driver::Claude => claude::list(app, agent, &launch).await,
        _ => codex_list(&launch).await,
    }
    .map_err(refused)?;
    account.listed = found.options.iter().map(|o| o.credit.clone()).collect();
    Ok(found)
}

pub async fn consume(app: &Shared, agent: &AgentId, credit: String) -> Reply<ResetOutcome> {
    let (launch, settings) = launch(app, agent).await?;
    if launch.driver == Driver::Claude && !settings.claude_resets {
        return Err(refused("Resets of Claude Code are turned off."));
    }
    let Ok(mut account) = app.resets.of(account_of(&launch)).try_lock_owned() else {
        return Err(RpcError::new(
            ErrorCode::Conflict,
            "A reset is already on its way for this account.",
        ));
    };
    if !account.listed.contains(&credit) {
        return Err(RpcError::new(
            ErrorCode::Conflict,
            "Check the resets again before using one.",
        ));
    }
    // The request id of a reset that may or may not have happened is kept on disk, so that no
    // restart makes a second request of it.
    let slot = format!("{} {credit}", account_of(&launch));
    let earlier = app.store.reset_request(&slot).await.map_err(internal)?;
    // Whether no earlier attempt at this one may have gone through.
    let fresh = earlier.is_none();
    let request = earlier.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    // Before anything is sent. Without it, nothing is.
    let kept = app.store.reset_request_set(&slot, Some(&request)).await;
    kept.map_err(internal)?;
    let agent = agent.clone();
    let app = app.clone();
    // To the end, also when the device that asked goes away.
    let done = tokio::spawn(async move {
        let done = match launch.driver {
            Driver::Claude => claude::consume(&app, &agent, &launch, &credit, &request).await,
            _ => codex_consume(&launch, &credit, &request).await,
        };
        // A refusal of this attempt says nothing about an earlier one: its id stays.
        let over = match &done {
            Ok(_) => true,
            Err(Failure::Settled(_)) => fresh,
            Err(Failure::Unsure) => false,
        };
        if over && let Err(error) = app.store.reset_request_set(&slot, None).await {
            tracing::warn!("a finished reset is still noted as open: {error}");
        }
        match done {
            Ok(outcome) => {
                account.listed.clear();
                Ok(outcome)
            }
            Err(Failure::Settled(why)) => Err(refused(why)),
            Err(Failure::Unsure) => Err(refused(UNCONFIRMED)),
        }
    });
    done.await.map_err(internal)?
}

async fn codex_list(launch: &Launch) -> Result<Resets, String> {
    let asked = codex_account(launch, "account/rateLimits/read", Value::Null);
    let answer = match tokio::time::timeout(CODEX_PATIENCE, asked).await {
        Ok(answer) => answer.map_err(|error| error.message)?,
        Err(_) => return Err("Codex did not answer in time. Try again.".into()),
    };
    let summary = &answer["rateLimitResetCredits"];
    let Some(available) = summary["availableCount"].as_u64() else {
        return Ok(nothing("Codex reports no resets for this account."));
    };
    let available = u32::try_from(available).unwrap_or(u32::MAX);
    if available == 0 {
        return Ok(nothing("This account has no reset left."));
    }
    let text = |value: &Value, otherwise: &str| {
        let text = value
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        text.unwrap_or(otherwise)
            .chars()
            .take(200)
            .collect::<String>()
    };
    let credits = summary["credits"].as_array().into_iter().flatten();
    let mut options: Vec<ResetOption> = credits
        .filter(|credit| credit["status"] == "available")
        .filter_map(|credit| {
            Some(ResetOption {
                credit: credit["id"].as_str()?.to_owned(),
                label: text(&credit["title"], "Usage limit reset"),
                description: text(&credit["description"], ""),
                count: 1,
                expires_at: credit["expiresAt"]
                    .as_i64()
                    .filter(|at| *at > 0)
                    .and_then(|at| at.checked_mul(1_000)),
            })
        })
        .take(20)
        .collect();
    // The soonest to run out first.
    options.sort_by_key(|option| option.expires_at.unwrap_or(Millis::MAX));
    if options.is_empty() {
        options.push(ResetOption {
            label: "Usage limit reset".into(),
            count: available,
            ..ResetOption::default()
        });
    }
    Ok(Resets {
        options,
        ..Resets::default()
    })
}

async fn codex_consume(
    launch: &Launch,
    credit: &str,
    request: &str,
) -> Result<ResetOutcome, Failure> {
    let mut params = json!({ "idempotencyKey": request });
    if !credit.is_empty() {
        params["creditId"] = credit.into();
    }
    let asked = codex_account(launch, "account/rateLimitResetCredit/consume", params);
    let answer = match tokio::time::timeout(CODEX_PATIENCE, asked).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(error)) if !error.sent => return Err(Failure::Settled(error.message)),
        _ => return Err(Failure::Unsure),
    };
    match answer["outcome"].as_str() {
        Some("reset") => Ok(ResetOutcome::Reset),
        Some("nothingToReset") => Ok(ResetOutcome::NothingToReset),
        Some("noCredit") => Ok(ResetOutcome::NoCredit),
        Some("alreadyRedeemed") => Ok(ResetOutcome::AlreadyRedeemed),
        _ => Err(Failure::Unsure),
    }
}

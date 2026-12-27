//! The two requests that Claude Code makes about resets. Nothing else here talks to Anthropic.
//!
//! The token is read from the file Claude Code keeps, goes into one header and nowhere else:
//! no error and no log holds it, or anything the answer said.

use super::{Failure, nothing};
use crate::{Shared, connect::dial::reach, util::now};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Method, Request, StatusCode,
    body::Bytes,
    client::conn::http1,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HOST, HeaderValue, USER_AGENT},
};
use hyper_util::rt::TokioIo;
use rustycrew_agents::Launch;
use rustycrew_proto::*;
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use tokio::time::timeout;
use url::Url;
use zeroize::Zeroizing;

const PROGRAM: &str = "cedar_ember";
const LOOK_PATIENCE: Duration = Duration::from_secs(10);
const USE_PATIENCE: Duration = Duration::from_secs(25);
const MAX_ANSWER: usize = 1024 * 1024;
const MAX_FILE: u64 = 16 * 1024 * 1024;
/// With any of these, Claude Code does not use the sign-in of its file.
const OTHER_SIGN_INS: [&str; 7] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_VERTEX",
];

const SIGNED_OUT: &str = "Sign in to Claude Code again on the machine that runs RustyCrew.";

/// Where Claude Code of this entry keeps who is signed in.
struct SignIn {
    credentials: PathBuf,
    account: PathBuf,
}

/// Why this entry can have no resets.
fn without(launch: &Launch) -> Option<&'static str> {
    let is_set = |name: &str| {
        let value = launch.env.get(name).map(std::ffi::OsString::from);
        // Tests must not depend on how the one who runs them signs in.
        let value = value.or_else(|| std::env::var_os(name).filter(|_| !cfg!(test)));
        value.is_some_and(|value| !value.is_empty())
    };
    if OTHER_SIGN_INS.iter().any(|name| is_set(name)) {
        return Some(
            "This entry does not sign in with a Claude subscription, so it has no resets.",
        );
    }
    cfg!(target_os = "macos").then_some(
        "On macOS, Claude Code keeps its sign-in in the Keychain, which RustyCrew does not read. \
         Use your reset in Claude Code itself.",
    )
}

fn sign_in(launch: &Launch) -> Option<SignIn> {
    let named = launch.env.get("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    // Tests only ever look where they say.
    let named = named.or_else(|| {
        let own = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|_| !cfg!(test))?;
        Some(PathBuf::from(own))
    });
    let named = named.filter(|path| path.is_absolute());
    let home = std::env::home_dir().filter(|_| !cfg!(test));
    Some(match named {
        Some(folder) => SignIn {
            credentials: folder.join(".credentials.json"),
            account: folder.join(".claude.json"),
        },
        None => {
            let home = home?;
            SignIn {
                credentials: home.join(".claude/.credentials.json"),
                account: home.join(".claude.json"),
            }
        }
    })
}

/// A text in a JSON file, `None` when there is no such file or text.
async fn read(path: PathBuf, pointer: &'static str) -> Option<Zeroizing<String>> {
    let size = tokio::fs::metadata(&path).await.ok()?.len();
    if size > MAX_FILE {
        return None;
    }
    let bytes = Zeroizing::new(tokio::fs::read(&path).await.ok()?);
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let text = value.pointer(pointer)?.as_str()?.trim();
    (!text.is_empty()).then(|| Zeroizing::new(text.to_owned()))
}

struct Client {
    base: Url,
    token: Zeroizing<String>,
    version: String,
}

impl Client {
    /// The status and the body. `Err` when no answer came.
    async fn send(
        &self,
        method: Method,
        path: &str,
        body: String,
        sent: &mut bool,
    ) -> Result<(StatusCode, Bytes), ()> {
        let stream = reach(&self.base).await.map_err(|error| {
            tracing::warn!("{error}");
        })?;
        let (mut sender, connection) =
            http1::handshake(TokioIo::new(stream)).await.map_err(drop)?;
        tokio::spawn(connection);
        let host = self.base.host_str().unwrap_or_default();
        let host = match self.base.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        let bearer = Zeroizing::new(format!("Bearer {}", self.token.as_str()));
        let mut bearer = HeaderValue::from_str(&bearer).map_err(drop)?;
        bearer.set_sensitive(true);
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, host)
            .header(AUTHORIZATION, bearer)
            .header("anthropic-beta", "oauth-2025-04-20")
            // The endpoints answer Claude Code only.
            .header(
                USER_AGENT,
                format!("claude-cli/{} (external, cli)", self.version),
            )
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .body(Full::new(Bytes::from(body)))
            .map_err(drop)?;
        // From here on the request may arrive whatever happens to the answer.
        *sent = true;
        let answer = sender.send_request(request).await.map_err(drop)?;
        let status = answer.status();
        let body = Limited::new(answer.into_body(), MAX_ANSWER).collect().await;
        Ok((status, body.map_err(drop)?.to_bytes()))
    }
}

async fn client(app: &Shared, agent: &AgentId, launch: &Launch) -> Option<Client> {
    let token = read(sign_in(launch)?.credentials, "/claudeAiOauth/accessToken").await?;
    let version = app.catalog.get(agent).and_then(|agent| agent.version);
    let version = version.filter(|v| v.chars().all(|c| c.is_ascii_graphic()));
    Some(Client {
        base: Url::parse(&app.config.anthropic).ok()?,
        token,
        version: version.unwrap_or_else(|| "2.1.0".into()),
    })
}

pub(super) async fn list(app: &Shared, agent: &AgentId, launch: &Launch) -> Result<Resets, String> {
    if let Some(why) = without(launch) {
        return Ok(nothing(why));
    }
    let Some(client) = client(app, agent, launch).await else {
        return Ok(nothing(
            "Claude Code is not signed in with a subscription on the machine that runs RustyCrew.",
        ));
    };
    let path = "/api/oauth/usage?cedar_ember=1&skip_spend=1";
    let mut sent = false;
    let asked = client.send(Method::GET, path, String::new(), &mut sent);
    let Ok(Ok((status, body))) = timeout(LOOK_PATIENCE, asked).await else {
        return Err("Anthropic cannot be reached. Try again in a moment.".into());
    };
    match status {
        StatusCode::OK => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(SIGNED_OUT.into()),
        StatusCode::TOO_MANY_REQUESTS => {
            return Err("Anthropic takes no more requests for now. Try again soon.".into());
        }
        status => return Err(format!("Anthropic answered with HTTP {}.", status.as_u16())),
    }
    let body: Value = serde_json::from_slice(&body)
        .map_err(|_| "The answer of Anthropic cannot be read.".to_owned())?;
    Ok(offered(&body["cedar_ember"], now()))
}

fn is_grant_id(id: &str) -> bool {
    let fits = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-';
    (1..=40).contains(&id.len()) && id.bytes().all(fits)
}

/// Claude Code's own grouping of grants.
const KINDS: [(&str, &str, &str); 4] = [
    ("session", "5-hour reset", "Refills your 5-hour limit."),
    ("weekly", "Weekly reset", "Refills your weekly limit."),
    (
        "fable",
        "Fable reset",
        "Refills your Fable allowance and gives back what Fable used on your weekly limit. It does \
         not reset your whole week.",
    ),
    (
        "full",
        "Full reset",
        "Refills your 5-hour and weekly limits.",
    ),
];

fn kind(grant: &Value) -> &'static str {
    if grant["gives_back_weekly"] == true {
        return "fable";
    }
    match grant["type"].as_str() {
        Some("session") => return "session",
        Some("weekly") => return "weekly",
        Some("full") => return "full",
        _ => {}
    }
    let clears = grant["clears"].as_array().into_iter().flatten();
    let (session, other): (Vec<_>, Vec<_>) = clears.partition(|limit| **limit == "five_hour");
    match (session.is_empty(), other.is_empty()) {
        (false, true) => "session",
        (true, false) => "weekly",
        _ => "full",
    }
}

/// What can be used now, out of the `cedar_ember` block of an answer.
fn offered(block: &Value, now: Millis) -> Resets {
    const NONE: &str = "This account has no reset to use now.";
    if block["eligible"] != true {
        return nothing(NONE);
    }
    let ends = |grant: &Value| {
        let text = grant["ends_at"].as_str()?;
        let at: jiff::Timestamp = text.parse().ok()?;
        Some(at.as_millisecond())
    };
    let grants = block["grants"].as_array().into_iter().flatten();
    let live: Vec<&Value> = grants
        .filter(|grant| {
            grant["id"].as_str().is_some_and(is_grant_id)
                && grant["resets_left"].as_u64().is_some_and(|left| left > 0)
                && grant["paused"] != true
                && grant["usable_now"] == true
                && (grant["ends_at"].is_null() || ends(grant).is_some_and(|at| at > now))
        })
        .collect();
    // Without a next one, Anthropic lets none be used.
    if !live
        .iter()
        .any(|grant| grant["id"] == block["next_grant_id"])
    {
        return nothing(NONE);
    }
    let options = KINDS
        .iter()
        .filter_map(|(name, label, description)| {
            let same: Vec<_> = live.iter().filter(|grant| kind(grant) == *name).collect();
            let first = same.first()?;
            let left = same
                .iter()
                .filter_map(|grant| grant["resets_left"].as_u64());
            Some(ResetOption {
                credit: first["id"].as_str()?.to_owned(),
                label: (*label).to_owned(),
                description: (*description).to_owned(),
                count: u32::try_from(left.fold(0, u64::saturating_add)).unwrap_or(u32::MAX),
                expires_at: ends(first),
            })
        })
        .collect();
    Resets {
        options,
        ..Resets::default()
    }
}

pub(super) async fn consume(
    app: &Shared,
    agent: &AgentId,
    launch: &Launch,
    credit: &str,
    request: &str,
) -> Result<ResetOutcome, Failure> {
    let settled = |why: &str| Failure::Settled(why.to_owned());
    if let Some(why) = without(launch) {
        return Err(settled(why));
    }
    if !is_grant_id(credit) {
        return Err(settled("Claude Code returned a malformed reset."));
    }
    let Some(paths) = sign_in(launch) else {
        return Err(settled(SIGNED_OUT));
    };
    let organization = read(paths.account, "/oauthAccount/organizationUuid").await;
    let plain = |id: &str| id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
    let organization = organization.filter(|id| plain(id));
    let client = client(app, agent, launch).await;
    let (Some(organization), Some(client)) = (organization, client) else {
        return Err(settled(SIGNED_OUT));
    };
    let path = format!(
        "/api/organizations/{}/reset_rate_limits",
        organization.as_str()
    );
    let body = json!({ "program": PROGRAM, "grant_id": credit, "request_id": request });
    let mut sent = false;
    let asked = client.send(Method::POST, &path, body.to_string(), &mut sent);
    let answer = timeout(USE_PATIENCE, asked).await;
    let Ok(Ok((status, body))) = answer else {
        return Err(if sent {
            Failure::Unsure
        } else {
            settled("Anthropic cannot be reached. Nothing was used.")
        });
    };
    match status {
        StatusCode::OK => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(settled(SIGNED_OUT)),
        StatusCode::TOO_MANY_REQUESTS => {
            return Err(settled(
                "Anthropic takes no more resets for now. Try again soon.",
            ));
        }
        _ => return Err(Failure::Unsure),
    }
    let body: Value = serde_json::from_slice(&body).map_err(|_| Failure::Unsure)?;
    match body["result"].as_str() {
        Some("reset") => Ok(ResetOutcome::Reset),
        Some("not_limited") => Ok(ResetOutcome::NothingToReset),
        Some("already_used") => Ok(ResetOutcome::AlreadyRedeemed),
        Some("ineligible") => Ok(ResetOutcome::NoCredit),
        Some("cooldown") => Err(settled("Claude resets are cooling down. Try again later.")),
        // `unavailable`, and whatever is added later.
        _ => Err(Failure::Unsure),
    }
}

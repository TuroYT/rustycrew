//! Looks for a newer release of RustyCrew.
//!
//! One plain request to GitHub, once a day while the setting is on, and when somebody asks.
//! It carries no version, no id and nothing about this machine but what any request does:
//! its address.

use crate::{
    Shared,
    connect::dial::reach,
    engine::Reply,
    util::{lock, now},
};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{
    Request, StatusCode,
    body::Bytes,
    client::conn::http1,
    header::{ACCEPT, HOST, USER_AGENT},
};
use hyper_util::rt::TokioIo;
use rustycrew_proto::*;
use semver::Version;
use serde::Deserialize;
use std::{sync::Mutex, time::Duration};
use tokio::time::timeout;
use url::Url;

/// Where releases are told. Another address only for tests, empty for none.
pub const GITHUB: &str = "https://api.github.com";
const LATEST: &str = "/repos/TuroYT/rustycrew/releases/latest";
const PAGE: &str = "https://github.com/TuroYT/rustycrew/releases/tag";
const PATIENCE: Duration = Duration::from_secs(20);
const MAX_ANSWER: usize = 1024 * 1024;
const DAY: Millis = 24 * 60 * 60 * 1000;
const HOUR: Millis = 60 * 60 * 1000;
/// How often the date is compared: timers stand still while a computer sleeps.
const TICK: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Updates(Mutex<UpdateStatus>);

impl Updates {
    /// Nothing is told of a newer release while the user does not want to hear of it.
    pub async fn get(&self, app: &Shared) -> UpdateStatus {
        let wanted = app.store.settings().await.is_ok_and(|s| s.check_updates);
        let status = lock(&self.0).clone();
        match wanted {
            true => status,
            false => UpdateStatus {
                newer: None,
                ..status
            },
        }
    }

    pub async fn check(&self, app: &Shared) -> Reply<UpdateStatus> {
        let status = look(&app.config.releases, env!("CARGO_PKG_VERSION"))
            .await
            .map_err(|why| RpcError::new(ErrorCode::External, why))?;
        *lock(&self.0) = status.clone();
        Ok(status)
    }
}

/// Runs until the server is gone. Nothing without an address to ask.
pub(crate) fn start(app: &Shared) {
    if app.config.releases.is_empty() {
        return;
    }
    let app = std::sync::Arc::downgrade(app);
    tokio::spawn(async move {
        let mut due: Millis = 0;
        loop {
            let Some(app) = app.upgrade() else { return };
            let wanted = app.store.settings().await.is_ok_and(|s| s.check_updates);
            if wanted && now() >= due {
                due = match app.updates.check(&app).await {
                    Ok(_) => now() + DAY,
                    // Nobody asked, so nobody is told.
                    Err(error) => {
                        tracing::debug!("no look for a new version: {}", error.message);
                        now() + HOUR
                    }
                };
            }
            drop(app);
            tokio::time::sleep(TICK).await;
        }
    });
}

async fn look(base: &str, current: &str) -> Result<UpdateStatus, String> {
    if base.is_empty() {
        return Err("This server does not look for new versions.".into());
    }
    let base = Url::parse(base).map_err(|_| format!("{base} is not an address."))?;
    let (status, body) = timeout(PATIENCE, fetch(&base))
        .await
        .map_err(|_| "GitHub did not answer in time. Try again later.".to_owned())??;
    match status {
        StatusCode::OK => {}
        // No release at all.
        StatusCode::NOT_FOUND => return Ok(answered(None)),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            return Err(
                "GitHub takes no more requests from this network for now. Try again later.".into(),
            );
        }
        status => return Err(format!("GitHub answered with HTTP {}.", status.as_u16())),
    }
    Ok(answered(newer(&body, current)?))
}

fn answered(newer: Option<NewerRelease>) -> UpdateStatus {
    UpdateStatus {
        newer,
        checked_at: Some(now()),
    }
}

async fn fetch(base: &Url) -> Result<(StatusCode, Bytes), String> {
    let unreachable = |_| "GitHub cannot be reached. Check the connection of this machine.";
    let stream = reach(base).await.map_err(|error| error.to_string())?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(unreachable)?;
    tokio::spawn(connection);
    let host = base.host_str().unwrap_or_default();
    let host = match base.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    let request = Request::get(LATEST)
        .header(HOST, host)
        // GitHub refuses a request without a name. The same for everybody.
        .header(USER_AGENT, PRODUCT)
        .header(ACCEPT, "application/vnd.github+json")
        .body(Empty::<Bytes>::new())
        .map_err(|error| error.to_string())?;
    let answer = sender.send_request(request).await.map_err(unreachable)?;
    let status = answer.status();
    let body = Limited::new(answer.into_body(), MAX_ANSWER).collect().await;
    let body = body.map_err(|_| "The answer of GitHub cannot be read.")?;
    Ok((status, body.to_bytes()))
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

/// The release of this answer, when it is newer than `current`.
fn newer(answer: &[u8], current: &str) -> Result<Option<NewerRelease>, String> {
    let unreadable = || "The answer of GitHub cannot be read.".to_owned();
    let release: Release = serde_json::from_slice(answer).map_err(|_| unreadable())?;
    let tag = release.tag_name.as_str();
    let found = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).map_err(|_| unreadable())?;
    let current = Version::parse(current).map_err(|_| unreadable())?;
    Ok(found
        .cmp_precedence(&current)
        .is_gt()
        .then(|| NewerRelease {
            version: found.to_string(),
            // A tag that is a version holds nothing that could change the address.
            url: format!("{PAGE}/{tag}"),
        }))
}

#[cfg(test)]
mod tests;

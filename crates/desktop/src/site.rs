//! Signing the window in to a server on this machine, without a step the user sees.
//!
//! The server's private file lets us in once, to pair the window like any other device. The
//! session it gets is kept in our own private file, and given to the web view as a cookie:
//! no address ever holds it.

use crate::folder::Folder;
use anyhow::{Context, bail};
use rustycrew_proto::{
    Access, Outcome, PRODUCT, PairRequest, PairResponse, Pairing,
    rpc::{Call, PairingCreate, Rpc},
};
use rustycrew_server::config::Running;
use serde::{Serialize, de::DeserializeOwned};
use std::time::Duration;
use ureq::Agent;

const SESSION: &str = "session.json";
const ANSWER: Duration = Duration::from_secs(10);

/// A server the window is signed in to.
#[derive(Clone, PartialEq, Eq)]
pub struct Site {
    /// Its origin, without a slash at the end.
    pub url: String,
    pub token: String,
}

impl Site {
    /// The cookie of `auth.rs` in the server. It has no end date, so the web view keeps it in
    /// memory only.
    pub fn cookie(&self) -> anyhow::Result<wry::cookie::Cookie<'static>> {
        let address = self.url.strip_prefix("http://");
        let (host, port) = address
            .and_then(|address| address.rsplit_once(':'))
            .context("unexpected server address")?;
        let cookie = wry::cookie::Cookie::build((format!("rustycrew_{port}"), self.token.clone()))
            .domain(host.to_owned())
            .path("/")
            .http_only(true)
            .same_site(wry::cookie::SameSite::Strict);
        Ok(cookie.build())
    }
}

/// `None` when no server runs on the data folder. Blocks for a moment.
pub fn attach(folder: &Folder) -> anyhow::Result<Option<Site>> {
    let Some(running) = Running::read(folder.home()) else {
        return Ok(None);
    };
    let agent = agent();
    // A server that crashed leaves its file behind, and something else may use its port now.
    // The key in the file dies with the server, so asking with it gives nothing away.
    if !signed_in(&agent, &running.url, &running.token) {
        return Ok(None);
    }
    let url = running.url.clone();
    if let Some(token) = folder.read::<String>(SESSION)
        && signed_in(&agent, &url, &token)
    {
        return Ok(Some(Site { url, token }));
    }
    let token = pair(&agent, &running).context("the window could not sign in to its server")?;
    if let Err(error) = folder.write(SESSION, &token) {
        tracing::warn!("could not keep the session, the next start pairs again: {error}");
    }
    Ok(Some(Site { url, token }))
}

fn agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        // This machine, whatever proxy the environment names.
        .proxy(None)
        .timeout_global(Some(ANSWER))
        .build()
        .into()
}

fn signed_in(agent: &Agent, url: &str, token: &str) -> bool {
    agent
        .get(format!("{url}/api/session"))
        .header("Authorization", format!("Bearer {token}"))
        .call()
        .is_ok_and(|answer| answer.status() == 200)
}

fn pair(agent: &Agent, running: &Running) -> anyhow::Result<String> {
    let ask = PairingCreate {
        origin: running.url.clone(),
        access: Access::Full,
    };
    let call: Call = ask.into_call();
    let outcome: Outcome = post(agent, running, "/api/call", &call)?;
    let pairing: Pairing = match outcome {
        Outcome::Ok(value) => serde_json::from_value(value)?,
        Outcome::Err(error) => bail!(error.message),
    };
    let request = PairRequest {
        code: pairing.code,
        device_name: format!("{PRODUCT} window on this computer"),
    };
    let paired: PairResponse = post(agent, running, "/api/pair?token=1", &request)?;
    paired.token.context("the server gave no session")
}

fn post<T: DeserializeOwned>(
    agent: &Agent,
    running: &Running,
    path: &str,
    body: &impl Serialize,
) -> anyhow::Result<T> {
    let mut answer = agent
        .post(format!("{}{path}", running.url))
        .header("Authorization", format!("Bearer {}", running.token))
        .send_json(body)?;
    if answer.status() != 200 {
        bail!("the server answered with status {}", answer.status());
    }
    answer
        .body_mut()
        .read_json()
        .context("the server speaks another version, restart it after an update")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cookie_is_the_one_the_server_reads() {
        let site = Site {
            url: "http://127.0.0.1:4577".into(),
            token: "tok".into(),
        };
        let cookie = site.cookie().unwrap();
        assert_eq!(cookie.name_value(), ("rustycrew_4577", "tok"));
        assert_eq!(cookie.domain(), Some("127.0.0.1"));
        assert_eq!(cookie.http_only(), Some(true));
        assert_eq!(cookie.expires(), None);
        for url in ["https://127.0.0.1:1", "http://localhost", ""] {
            let site = Site {
                url: url.into(),
                token: String::new(),
            };
            assert!(site.cookie().is_err(), "{url}");
        }
    }

    #[test]
    fn a_crashed_server_counts_as_none() {
        let home = tempfile::tempdir().unwrap();
        let folder = Folder::create(home.path()).unwrap();
        assert!(attach(&folder).unwrap().is_none());
        let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = unused.local_addr().unwrap().port();
        drop(unused);
        let left_behind = Running {
            url: format!("http://127.0.0.1:{port}"),
            pid: 1,
            token: "t".into(),
        };
        left_behind.write(home.path()).unwrap();
        assert!(attach(&folder).unwrap().is_none());
    }
}

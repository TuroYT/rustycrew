//! Signing the window in to a server on this machine, without a step the user sees.
//!
//! The server's private file lets us in once, to pair the window like any other device. The
//! session it gets is kept in our own private file, and given to the web view as a cookie:
//! no address ever holds it.

use crate::folder::Folder;
use anyhow::{Context, bail};
use rustycrew_i18n::t;
use rustycrew_proto::{
    Access, Outcome, PRODUCT, PairRequest, PairResponse, Pairing,
    rpc::{Call, PairingCreate, Rpc},
};
use rustycrew_server::config::{Running, new_challenge, proof};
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
            .context(t!(
                "unexpected server address",
                "adresse de serveur inattendue"
            ))?;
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
    // A server that crashed leaves its file behind, and another program may use its port
    // now, which must get neither our session nor the window.
    if !is_ours(&agent, &running) {
        return Ok(None);
    }
    let url = running.url.clone();
    if let Some(token) = folder.read::<String>(SESSION)
        && signed_in(&agent, &url, &token)
    {
        return Ok(Some(Site { url, token }));
    }
    let token = pair(&agent, &running).context(t!(
        "the window could not sign in to its server",
        "la fenêtre n’a pas pu se connecter à son serveur"
    ))?;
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
        .max_redirects(0)
        .timeout_global(Some(ANSWER))
        .build()
        .into()
}

/// Whether the server that wrote the file is the one that answers. Tells it nothing.
fn is_ours(agent: &Agent, running: &Running) -> bool {
    let challenge = new_challenge();
    let answer = agent
        .get(format!("{}/api/proof/{challenge}", running.url))
        .call()
        .and_then(|mut answer| answer.body_mut().read_to_string());
    answer.is_ok_and(|answer| answer == proof(&running.token, &challenge))
}

fn signed_in(agent: &Agent, url: &str, token: &str) -> bool {
    agent
        .get(format!("{url}/api/session"))
        // not translated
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
        // not translated: stored by the server, which shows it in its list of devices
        device_name: format!("{PRODUCT} window on this computer"),
    };
    let paired: PairResponse = post(agent, running, "/api/pair?token=1", &request)?;
    paired.token.context(t!(
        "the server gave no session",
        "le serveur n’a donné aucune session"
    ))
}

fn post<T: DeserializeOwned>(
    agent: &Agent,
    running: &Running,
    path: &str,
    body: &impl Serialize,
) -> anyhow::Result<T> {
    let mut answer = agent
        .post(format!("{}{path}", running.url))
        // not translated
        .header("Authorization", format!("Bearer {}", running.token))
        .send_json(body)?;
    if answer.status() != 200 {
        let status = answer.status();
        bail!(t!(
            format!("the server answered with status {status}"),
            format!("le serveur a répondu avec le code {status}")
        ));
    }
    answer.body_mut().read_json().context(t!(
        "the server speaks another version, restart it after an update",
        "le serveur a une autre version, redémarrez-le après une mise à jour"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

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

    #[test]
    fn a_stranger_on_the_port_of_a_crashed_server_learns_nothing() {
        let home = tempfile::tempdir().unwrap();
        let folder = Folder::create(home.path()).unwrap();
        folder.write(SESSION, &"lasting-session").unwrap();
        let stranger = TcpListener::bind("127.0.0.1:0").unwrap();
        let left_behind = Running {
            url: format!("http://{}", stranger.local_addr().unwrap()),
            pid: 1,
            token: "dead-key".into(),
        };
        left_behind.write(home.path()).unwrap();
        let heard = thread::spawn(move || {
            let (mut stream, _) = stranger.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let answer = b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 2\r\n\r\n{}";
            stream.write_all(answer).unwrap();
            stranger.set_nonblocking(true).unwrap();
            (String::from_utf8(request).unwrap(), stranger)
        });
        assert!(attach(&folder).unwrap().is_none());
        let (request, stranger) = heard.join().unwrap();
        assert!(request.starts_with("GET /api/proof/"), "{request}");
        assert!(!request.contains("lasting-session") && !request.contains("dead-key"));
        assert!(stranger.accept().is_err(), "it was asked once");
    }
}

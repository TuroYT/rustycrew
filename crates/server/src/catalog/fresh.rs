//! What is published about the agents: their newest versions, and a newer list of models than
//! the one this RustyCrew was built with.
//!
//! Only public files are read, and the requests say nothing about the user. All of it is
//! optional: without a network, or when the user turned it off, what is known stays.

use crate::connect::dial;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, body::Bytes, client::conn::http1, header};
use hyper_util::rt::TokioIo;
use rustycrew_agents::{Launch, models::Manifest};
use rustycrew_platform::{files, program};
use rustycrew_proto::Driver;
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::Path,
    time::Duration,
};
use tokio::time::{Instant, timeout};
use url::Url;

pub const MODELS: &str =
    "https://raw.githubusercontent.com/TuroYT/rustycrew/main/crates/agents/src/models.json";
const CLAUDE: &str = "https://downloads.claude.ai/claude-code-releases/latest";
const CLAUDE_NPM: &str = "https://registry.npmjs.org/@anthropic-ai/claude-code/latest";
const CODEX_NPM: &str = "https://registry.npmjs.org/@openai/codex/latest";
/// Set where the server must not look anything up, such as in tests.
const OFFLINE: &str = "RUSTYCREW_OFFLINE";

const PATIENCE: Duration = Duration::from_secs(10);
/// Many times the size of any of the files.
const MAX_BYTES: usize = 1024 * 1024;
const CACHE: &str = "models.json";

/// Between two looks at the same address.
const EVERY: Duration = Duration::from_secs(60 * 60);
/// The first pause after one that could not be reached. It doubles up to an hour.
const AGAIN: Duration = Duration::from_secs(5 * 60);

/// Why nothing new is known.
#[derive(Debug, thiserror::Error)]
pub enum Miss {
    /// No answer at all, as without a network.
    #[error("{0}")]
    Unreached(String),
    /// There is nothing to use there. Asking again soon would not change it.
    #[error("{0}")]
    Useless(String),
}

/// When each address is asked again.
#[derive(Debug, Default)]
pub struct Rounds(HashMap<&'static str, Round>);

#[derive(Debug)]
struct Round {
    at: Instant,
    /// The pause before it, when the address could not be reached.
    pause: Option<Duration>,
}

impl Rounds {
    pub fn is_due(&self, address: &str, now: Instant) -> bool {
        self.0.get(address).is_none_or(|round| round.at <= now)
    }

    pub fn note(&mut self, address: &'static str, was_reached: bool, now: Instant) {
        let before = self.0.get(address).and_then(|round| round.pause);
        let pause = (!was_reached).then(|| before.map_or(AGAIN, |before| before * 2).min(EVERY));
        let at = now + pause.unwrap_or(EVERY);
        self.0.insert(address, Round { at, pause });
    }

    /// When to look again.
    pub fn next(&self, now: Instant) -> Instant {
        let next = self.0.values().map(|round| round.at).min();
        next.unwrap_or(now + EVERY).max(now)
    }
}

pub fn is_offline() -> bool {
    std::env::var_os(OFFLINE).is_some_and(|value| !value.is_empty())
}

/// The newest list of models known on this computer.
pub fn remembered(home: &Path) -> Manifest {
    let bundled = Manifest::bundled();
    let Ok(cached) = std::fs::read(home.join(CACHE)) else {
        return bundled;
    };
    match Manifest::parse(&cached) {
        Ok(cached) if cached.is_newer_than(&bundled) => cached,
        Ok(_) => bundled,
        Err(error) => {
            tracing::warn!("the saved list of models is not used: {error}");
            bundled
        }
    }
}

/// Reads the published list of models, and keeps it for the next start.
pub async fn manifest(home: &Path) -> Result<Manifest, Miss> {
    let bytes = get(MODELS).await?;
    let manifest = Manifest::parse(&bytes).map_err(|error| Miss::Useless(error.to_string()))?;
    if let Err(error) = keep(home, &bytes) {
        tracing::warn!("could not save the list of models: {error}");
    }
    Ok(manifest)
}

fn keep(home: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let draft = home.join(format!("{CACHE}.new"));
    std::fs::write(&draft, bytes)?;
    files::replace(&draft, &home.join(CACHE))
}

/// Where a program came from.
#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    /// Address of its newest version.
    pub latest: &'static str,
    pub update: String,
}

/// `None` for an agent whose versions nobody publishes, and one that is not installed.
pub fn source(launch: &Launch) -> Option<Source> {
    let path = launch.env.get("PATH").map(OsString::from);
    let path = path.unwrap_or_else(program::search_path);
    let program = program::find(OsStr::new(&launch.command), &path)?;
    let real = std::fs::canonicalize(&program).unwrap_or(program);
    installed_by(launch.driver, &real.to_string_lossy())
}

/// From the place of the program: an update that goes another way leaves two of them.
fn installed_by(driver: Driver, program: &str) -> Option<Source> {
    let (npm, cask, own, latest) = match driver {
        Driver::Claude => ("@anthropic-ai/claude-code", "claude-code", "claude", CLAUDE),
        Driver::Codex => ("@openai/codex", "codex", "codex", CODEX_NPM),
        Driver::Acp | Driver::Unknown => return None,
    };
    let program = program.replace('\\', "/").to_lowercase();
    let has = |part: &str| program.contains(part);
    let by_npm = has("/node_modules/");
    let update = if has("/caskroom/") || has("/cellar/") {
        format!("brew upgrade --cask {cask}")
    } else if by_npm && has("/pnpm/") {
        format!("pnpm add -g {npm}@latest")
    } else if by_npm && has("/.bun/") {
        format!("bun add -g {npm}@latest")
    } else if by_npm {
        format!("npm install -g {npm}@latest")
    } else {
        format!("{own} update")
    };
    let latest = if by_npm && driver == Driver::Claude {
        CLAUDE_NPM
    } else {
        latest
    };
    Some(Source { latest, update })
}

pub async fn latest(source: &Source) -> Result<String, Miss> {
    let answer = get(source.latest).await?;
    version(&answer)
        .ok_or_else(|| Miss::Useless(format!("{} does not name a version", source.latest)))
}

/// The version in a package description, or in a file with nothing else.
fn version(answer: &[u8]) -> Option<String> {
    let package = serde_json::from_slice::<serde_json::Value>(answer).ok();
    let named = package.and_then(|package| Some(package["version"].as_str()?.to_owned()));
    let version = named.or_else(|| Some(std::str::from_utf8(answer).ok()?.trim().to_owned()))?;
    let is_version = version.len() <= 40
        && version.starts_with(|c: char| c.is_ascii_digit())
        && version.contains('.')
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c));
    is_version.then_some(version)
}

async fn get(address: &str) -> Result<Vec<u8>, Miss> {
    timeout(PATIENCE, download(address))
        .await
        .unwrap_or_else(|_| Err(Miss::Unreached(format!("{address} does not answer"))))
}

async fn download(address: &str) -> Result<Vec<u8>, Miss> {
    let url = Url::parse(address).map_err(|error| Miss::Useless(error.to_string()))?;
    let stream = dial::stream(address, &url)
        .await
        .map_err(|error| Miss::Unreached(error.to_string()))?;
    let failed = |error: hyper::Error| Miss::Unreached(format!("{address}: {error}"));
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(failed)?;
    // Ends with the answer.
    tokio::spawn(connection);
    let request = Request::get(url.path())
        .header(header::HOST, url.host_str().unwrap_or_default())
        .header(header::ACCEPT, "*/*")
        .header(
            header::USER_AGENT,
            concat!("rustycrew/", env!("CARGO_PKG_VERSION")),
        )
        .body(Empty::<Bytes>::new())
        .map_err(|error| Miss::Useless(error.to_string()))?;
    let answer = sender.send_request(request).await.map_err(failed)?;
    if !answer.status().is_success() {
        return Err(Miss::Useless(format!(
            "{address} answers {}",
            answer.status()
        )));
    }
    let body = Limited::new(answer.into_body(), MAX_BYTES).collect().await;
    let body = body.map_err(|error| Miss::Useless(format!("{address}: {error}")))?;
    Ok(body.to_bytes().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    #[test]
    fn an_update_goes_the_way_the_program_came() {
        let update = |driver, path: &str| installed_by(driver, path).unwrap().update;
        let claude = |path: &str| update(Driver::Claude, path);
        assert_eq!(
            claude("/home/me/.local/share/claude/versions/2.1.0"),
            "claude update"
        );
        let npm = "npm install -g @anthropic-ai/claude-code@latest";
        assert_eq!(
            claude("/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"),
            npm
        );
        assert_eq!(
            claude(
                r"C:\Users\me\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\cli.js"
            ),
            npm
        );
        assert_eq!(
            claude("/opt/homebrew/Caskroom/claude-code/2.1.0/claude"),
            "brew upgrade --cask claude-code"
        );
        assert_eq!(
            claude("/home/me/.local/share/pnpm/global/5/node_modules/@anthropic-ai/x"),
            "pnpm add -g @anthropic-ai/claude-code@latest"
        );
        assert_eq!(
            update(
                Driver::Codex,
                "/home/me/.bun/install/global/node_modules/@openai/codex/bin"
            ),
            "bun add -g @openai/codex@latest"
        );
        assert_eq!(installed_by(Driver::Acp, "/usr/bin/opencode"), None);
    }

    #[test]
    fn versions_are_read_from_text_and_packages() {
        assert_eq!(version(b"2.1.352\n").as_deref(), Some("2.1.352"));
        let package = br#"{"name":"x","version":"0.46.0-alpha.1"}"#;
        assert_eq!(version(package).as_deref(), Some("0.46.0-alpha.1"));
        for wrong in [
            &b""[..],
            b"<html>",
            b"latest",
            b"2",
            b"{}",
            b"\xff\xfe",
            b"1.0; rm",
        ] {
            assert_eq!(version(wrong), None);
        }
    }

    #[test]
    fn only_a_newer_list_replaces_the_one_built_in() {
        let home = tempfile::tempdir().unwrap();
        let bundled = Manifest::bundled();
        assert_eq!(remembered(home.path()), bundled);
        let mut list = serde_json::to_value(&bundled).unwrap();
        for (updated, is_taken) in [
            ("2001-01-01T00:00:00Z", false),
            ("2999-01-01T00:00:00Z", true),
        ] {
            list["updated"] = updated.into();
            keep(home.path(), list.to_string().as_bytes()).unwrap();
            assert_eq!(remembered(home.path()) != bundled, is_taken, "{updated}");
        }
        keep(home.path(), b"{").unwrap();
        assert_eq!(remembered(home.path()), bundled);
    }

    async fn serve(answer: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 4096];
            let read = stream.read(&mut request).await.unwrap();
            assert!(request[..read].starts_with(b"GET /file HTTP/1.1\r\n"));
            let _ = stream.write_all(&answer).await;
        });
        format!("http://{address}/file")
    }

    #[tokio::test]
    async fn a_file_is_read_up_to_a_limit() {
        let answer = |size: usize| {
            let mut answer = format!("HTTP/1.1 200 OK\r\ncontent-length: {size}\r\n\r\n");
            answer.push_str(&"x".repeat(size));
            answer.into_bytes()
        };
        let read = get(&serve(answer(MAX_BYTES)).await).await;
        assert_eq!(read.unwrap().len(), MAX_BYTES);
        assert!(get(&serve(answer(MAX_BYTES + 1)).await).await.is_err());
        let gone = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".to_vec();
        let error = get(&serve(gone).await).await.unwrap_err();
        assert!(
            matches!(&error, Miss::Useless(why) if why.contains("404")),
            "{error}"
        );
        assert!(get("nothing").await.is_err());
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/file", closed.local_addr().unwrap());
        drop(closed);
        let error = get(&address).await.unwrap_err();
        assert!(matches!(error, Miss::Unreached(_)), "{error}");
    }

    #[test]
    fn only_an_address_that_cannot_be_reached_is_asked_again_soon() {
        let start = Instant::now();
        let mut rounds = Rounds::default();
        assert!(rounds.is_due("a", start) && rounds.is_due("b", start));
        assert_eq!(rounds.next(start), start + EVERY, "nothing to ask");
        rounds.note("a", true, start);
        rounds.note("b", false, start);
        let soon = start + AGAIN;
        assert_eq!(rounds.next(start), soon);
        assert!(rounds.is_due("b", soon) && !rounds.is_due("a", soon));
        // Longer each time, up to an hour.
        let pauses: Vec<u64> = (0..5)
            .map(|_| {
                rounds.note("b", false, soon);
                (rounds.next(soon) - soon).as_secs() / 60
            })
            .collect();
        assert_eq!(pauses, [10, 20, 40, 55, 55], "the other one is asked then");
        rounds.note("b", true, soon);
        rounds.note("b", false, soon);
        assert_eq!(rounds.next(soon), soon + AGAIN, "it was back meanwhile");
        // Late, as after the computer slept.
        let late = start + EVERY * 9;
        assert_eq!(rounds.next(late), late);
    }
}

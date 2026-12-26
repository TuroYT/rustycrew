//! The command line's way to talk to the server running on the same data folder.
//!
//! One small request at a time over HTTP/1.1, so no HTTP client library is needed.

use anyhow::{Context, bail};
use rustycrew_proto::{Outcome, RpcError, SessionInfo, rpc::Rpc};
use rustycrew_server::config::Running;
use serde::de::DeserializeOwned;
use std::{path::Path, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

const CONNECT: Duration = Duration::from_secs(3);
/// Checking the agents takes up to 20 seconds.
const ANSWER: Duration = Duration::from_secs(60);
const MAX_ANSWER: u64 = 16 * 1024 * 1024;

pub struct Client {
    pub running: Running,
    pub session: SessionInfo,
}

impl Client {
    /// `None` when no server runs on this data folder.
    pub async fn connect(home: &Path) -> anyhow::Result<Option<Self>> {
        let Some(running) = Running::read(home) else {
            return Ok(None);
        };
        // A server that crashed leaves its file behind, and another one may use its port now.
        let Ok(answer) = request(&running, "GET", "/api/session", "").await else {
            return Ok(None);
        };
        if answer.status == 401 {
            return Ok(None);
        }
        let session = answer.decode()?;
        Ok(Some(Self { running, session }))
    }

    pub async fn expect(home: &Path) -> anyhow::Result<Self> {
        Self::connect(home)
            .await?
            .context("RustyCrew is not running. Start it with `rustycrew`")
    }

    pub async fn call<R: Rpc>(&self, call: R) -> anyhow::Result<R::Output> {
        let body = serde_json::to_string(&call.into_call())?;
        let answer = request(&self.running, "POST", "/api/call", &body).await?;
        match answer.decode()? {
            Outcome::Ok(value) => Ok(serde_json::from_value(value)?),
            Outcome::Err(error) => bail!(error.message),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Answer {
    status: u16,
    body: Vec<u8>,
}

impl Answer {
    fn decode<T: DeserializeOwned>(&self) -> anyhow::Result<T> {
        if self.status != 200 {
            match serde_json::from_slice::<RpcError>(&self.body) {
                Ok(error) => bail!(error.message),
                Err(_) => bail!("the server answered with status {}", self.status),
            }
        }
        serde_json::from_slice(&self.body)
            .context("the server speaks another version, restart it after an update")
    }
}

async fn request(
    running: &Running,
    method: &str,
    path: &str,
    body: &str,
) -> anyhow::Result<Answer> {
    let address = running
        .url
        .strip_prefix("http://")
        .context("unexpected server address")?;
    let mut stream = timeout(CONNECT, TcpStream::connect(address))
        .await
        .context("the server does not answer")?
        .context("RustyCrew does not run any more")?;
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        running.token,
        body.len()
    );
    let exchange = async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body.as_bytes()).await?;
        let mut answer = Vec::new();
        stream.take(MAX_ANSWER).read_to_end(&mut answer).await?;
        anyhow::Ok(answer)
    };
    let answer = timeout(ANSWER, exchange)
        .await
        .context("the server took too long to answer")??;
    parse(&answer)
}

fn parse(answer: &[u8]) -> anyhow::Result<Answer> {
    let end = answer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .context("the server closed the connection")?;
    let head = std::str::from_utf8(&answer[..end]).context("unexpected answer")?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.strip_prefix("HTTP/1.1 ")?.get(..3)?.parse().ok())
        .context("this is not a RustyCrew server")?;
    let length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .context("unexpected answer without a length")?;
    let body = answer
        .get(end + 4..)
        .and_then(|rest| rest.get(..length))
        .context("the server closed the connection in the middle of its answer")?;
    Ok(Answer {
        status,
        body: body.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_whole_or_refused() {
        let ok = parse(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}").unwrap();
        assert_eq!(
            ok,
            Answer {
                status: 200,
                body: b"{}".to_vec()
            }
        );
        let empty = parse(b"HTTP/1.1 401 Unauthorized\r\nContent-Length:0\r\n\r\n").unwrap();
        assert_eq!(empty.status, 401);
        for broken in [
            &b""[..],
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n",
            b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\n{}",
            b"HTTP/1.1 200 OK\r\n\r\n{}",
            b"HTTP/1.1 2\r\ncontent-length: 0\r\n\r\n",
            b"SSH-2.0-OpenSSH\r\n\r\n",
        ] {
            assert!(parse(broken).is_err(), "{broken:?}");
        }
    }

    #[test]
    fn errors_keep_the_words_of_the_server() {
        let answer = Answer {
            status: 403,
            body: br#"{"code":"forbidden","message":"No."}"#.to_vec(),
        };
        assert_eq!(answer.decode::<()>().unwrap_err().to_string(), "No.");
        let answer = Answer {
            status: 500,
            body: Vec::new(),
        };
        assert!(
            answer
                .decode::<()>()
                .unwrap_err()
                .to_string()
                .contains("500")
        );
    }

    #[tokio::test]
    async fn a_crashed_server_counts_as_not_running() {
        let home = tempfile::tempdir().unwrap();
        assert!(Client::connect(home.path()).await.unwrap().is_none());
        let port = {
            let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            unused.local_addr().unwrap().port()
        };
        let left_behind = Running {
            url: format!("http://127.0.0.1:{port}"),
            pid: 1,
            token: "t".into(),
        };
        left_behind.write(home.path()).unwrap();
        assert!(Client::connect(home.path()).await.unwrap().is_none());
    }
}

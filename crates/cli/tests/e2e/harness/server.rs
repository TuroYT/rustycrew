//! A running `rustycrew serve`, and its other commands.

use super::{Answer, Client, PATIENCE, World, client::Refused, eventually, http};
use rustycrew_platform::{stop, testing};
use rustycrew_proto::{Attachment, PairResponse};
use serde_json::json;
use std::{
    fs::File,
    path::PathBuf,
    process::{Child, ExitStatus, Stdio},
};

/// How a command ended, and what it said.
#[derive(Debug)]
pub struct Exit {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

pub struct Server {
    child: Child,
    /// `127.0.0.1:port`
    pub address: String,
    stdout: PathBuf,
    stderr: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            let said = std::fs::read_to_string(&self.stderr).unwrap_or_default();
            eprintln!("--- the server said:\n{said}");
        }
    }
}

impl Server {
    /// Starts it and waits until it takes requests.
    pub async fn start(world: &World) -> Self {
        Self::start_with(world, &[]).await
    }

    pub async fn start_with(world: &World, more: &[&str]) -> Self {
        let options: Vec<&str> = ["--port", "0"]
            .into_iter()
            .chain(more.iter().copied())
            .collect();
        let mut server = Self::spawn(world, &options);
        let started = eventually("the server to start", || {
            let said = std::fs::read_to_string(&server.stdout).unwrap();
            let url = said
                .lines()
                .find_map(|line| line.strip_prefix("RustyCrew is running at http://"));
            // Written in one go with the lines that follow.
            let ready = said.contains("Press Ctrl+C");
            url.filter(|_| ready).map(str::to_owned).or_else(|| {
                let stderr = std::fs::read_to_string(&server.stderr).unwrap();
                assert!(!stderr.contains("error:"), "{stderr}");
                None
            })
        });
        server.address = started.await;
        server
    }

    pub fn spawn(world: &World, options: &[&str]) -> Self {
        let mut command = world.command(&["serve", "--no-open"]);
        // No test may reach GitHub. Nothing listens there.
        command.env("RUSTYCREW_TEST_RELEASES", "0");
        let (stdout, stderr) = (world.path("stdout"), world.path("stderr"));
        let child = command
            .args(options)
            .stdin(Stdio::null())
            .stdout(File::create(&stdout).unwrap())
            .stderr(File::create(&stderr).unwrap())
            .spawn()
            .unwrap();
        Self {
            child,
            address: String::new(),
            stdout,
            stderr,
        }
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// As a service manager does.
    pub fn ask_to_stop(&self) {
        stop::ask(self.pid()).unwrap();
    }

    /// Ctrl+C.
    pub fn interrupt(&self) {
        testing::interrupt(self.pid());
    }

    /// Waits for it to end by itself.
    pub async fn ended(mut self) -> Exit {
        let status = async {
            loop {
                if let Some(status) = self.child.try_wait().unwrap() {
                    return status;
                }
                tokio::time::sleep(super::POLL).await;
            }
        };
        let status = tokio::time::timeout(PATIENCE, status).await;
        Exit {
            status: status.expect("the server ends"),
            stdout: std::fs::read_to_string(&self.stdout).unwrap(),
            stderr: std::fs::read_to_string(&self.stderr).unwrap(),
        }
    }

    /// As when the machine loses power, for this process alone.
    pub async fn kill(mut self) {
        self.child.kill().unwrap();
        self.ended().await;
    }

    /// The code of a new one-time link, from the real `rustycrew pair`.
    pub async fn code(&self, world: &World, read_only: bool) -> String {
        let args: &[&str] = if read_only {
            &["pair", "--read-only"]
        } else {
            &["pair"]
        };
        let pairing = run(world, args).await;
        assert!(pairing.status.success(), "{pairing:?}");
        let code = pairing
            .stdout
            .lines()
            .find_map(|line| line.strip_prefix("Code: "));
        let code = code.unwrap_or_else(|| panic!("no code in {pairing:?}"));
        assert!(
            pairing.stdout.lines().next().unwrap().contains(code),
            "the link holds the code: {}",
            pairing.stdout
        );
        code.to_owned()
    }

    pub async fn use_code(&self, code: &str) -> Answer {
        let body = json!({ "code": code, "device_name": "Test browser" }).to_string();
        self.post("/api/pair?token=1", None, body.as_bytes()).await
    }

    /// The token of a new device.
    pub async fn token(&self, world: &World, read_only: bool) -> String {
        let code = self.code(world, read_only).await;
        let answer = self.use_code(&code).await;
        assert_eq!(answer.status, 200, "{answer:?}");
        answer.json::<PairResponse>().token.unwrap()
    }

    /// A new browser.
    pub async fn pair(&self, world: &World, read_only: bool) -> Client {
        let token = self.token(world, read_only).await;
        self.connect(&token).await.unwrap()
    }

    pub async fn connect(&self, token: &str) -> Result<Client, Refused> {
        Client::connect(&self.address, token).await
    }

    pub async fn get(&self, path: &str, token: Option<&str>) -> Answer {
        let what = format!("GET {path}");
        http::request(&self.address, &what, token, "application/json", b"").await
    }

    pub async fn post(&self, path: &str, token: Option<&str>, body: &[u8]) -> Answer {
        let what = format!("POST {path}");
        http::request(&self.address, &what, token, "application/json", body).await
    }

    pub async fn upload(&self, token: &str, name: &str, kind: &str, data: &[u8]) -> Answer {
        let what = format!("POST /api/attachments?name={name}");
        http::request(&self.address, &what, Some(token), kind, data).await
    }

    pub async fn attach(&self, token: &str, name: &str, kind: &str, data: &[u8]) -> Attachment {
        let answer = self.upload(token, name, kind, data).await;
        assert_eq!(answer.status, 200, "{answer:?}");
        answer.json()
    }
}

/// Runs another command of the program to its end.
pub async fn run(world: &World, args: &[&str]) -> Exit {
    let mut command = world.command(args);
    let output = tokio::task::spawn_blocking(move || command.output());
    let output = tokio::time::timeout(PATIENCE, output).await;
    let output = output.expect("the command ends").unwrap().unwrap();
    Exit {
        status: output.status,
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

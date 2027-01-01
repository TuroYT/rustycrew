//! Drives a session against the fake agent, for the tests of every driver.
#![allow(dead_code, reason = "each test binary uses a part of this")]

use rustycrew_agents::*;
use rustycrew_proto::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::{Duration, Instant, SystemTime},
};
use tempfile::TempDir;

/// The fake agent, built when it is missing or older than its sources.
pub fn fake_agent() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let profile = profile_dir();
        let binary = profile.join(format!(
            "rustycrew-fake-agent{}",
            std::env::consts::EXE_SUFFIX
        ));
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fake-agent/src");
        // It tells the version of the workspace, which is in the manifest there.
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
        let newest = std::fs::read_dir(&sources)
            .unwrap()
            .filter_map(|entry| modified(&entry.unwrap().path()))
            .chain(modified(&manifest))
            .max();
        if modified(&binary) <= newest {
            let mut build = Command::new(env!("CARGO"));
            build.args(["build", "-p", "rustycrew-fake-agent", "--target-dir"]);
            build.arg(profile.parent().unwrap());
            if profile.ends_with("release") {
                build.arg("--release");
            }
            assert!(build.status().unwrap().success(), "the fake agent builds");
        }
        binary
    })
}

/// How the system words the exit code of a program.
pub fn exited_with(code: u8) -> String {
    let kind = if cfg!(windows) { "code" } else { "status" };
    format!("exit {kind}: {code}")
}

/// A program that ends at once without a word on its standard output, by the name that
/// errors give it.
pub const MUTE: &str = if cfg!(windows) { "fc" } else { "true" };

/// Has the agent run something that writes to a file as long as it lives, and waits for the
/// first sign. On Linux it leaves the process group too, as agents have their commands do.
pub async fn start_beating(client: &Client, world: &World) {
    let apart = if cfg!(target_os = "linux") {
        "setsid "
    } else {
        ""
    };
    let beat = "for n in $(seq 3000); do echo $n >> beat; sleep 0.1; done";
    client.prompt(&format!("run `{apart}sh -c '{beat}'`")).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while world.file("beat").is_none() {
        assert!(Instant::now() < deadline, "the command never ran");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Waits until nothing writes any more.
pub async fn assert_stops_beating(world: &World) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let before = world.file("beat");
        tokio::time::sleep(Duration::from_millis(600)).await;
        if world.file("beat") == before {
            return;
        }
        assert!(Instant::now() < deadline, "the command survived");
    }
}

/// `target/<profile>`, found from the running test.
fn profile_dir() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    test.ancestors()
        .find(|dir| dir.join(".cargo-lock").is_file())
        .expect("tests run from cargo's target folder")
        .to_owned()
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|meta| meta.modified()).ok()
}

/// A project folder and the fake agent's own data.
pub struct World {
    pub project: TempDir,
    pub home: TempDir,
}

/// A program, an address, and something of each kind that is turned off.
pub fn tooling() -> Tooling {
    let text = |text: &str| text.to_owned();
    let program = Reach::Program {
        command: text("npx"),
        args: vec![text("-y"), text("a b")],
        env: [(text("TOKEN"), text("s3cret"))].into(),
    };
    let address = Reach::Http {
        url: text("https://x/?k=s3cret"),
        headers: [(text("X-Key"), text("s3cret"))].into(),
    };
    let named = |name: &str, how| ServerSpec {
        name: text(name),
        how,
    };
    Tooling {
        servers: vec![named("docs", program), named("web", address)],
        servers_off: vec![text("old")],
        skills_off: vec![text("review")],
        skill_rules: Vec::new(),
    }
}

impl World {
    pub fn new() -> Self {
        Self {
            project: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
        }
    }

    pub fn file(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.project.path().join(name)).ok()
    }

    pub fn spec(&self, driver: Driver, args: &[&str]) -> SessionSpec {
        let home = self.home.path().to_string_lossy().into_owned();
        SessionSpec {
            launch: Launch {
                driver,
                command: fake_agent().to_string_lossy().into_owned(),
                args: args.iter().map(|arg| (*arg).to_owned()).collect(),
                env: [
                    ("RUSTYCREW_FAKE_HOME".to_owned(), home),
                    ("RUSTYCREW_FAKE_SPEED".to_owned(), "20".to_owned()),
                ]
                .into(),
            },
            cwd: self.project.path().to_owned(),
            model: None,
            effort: None,
            tuning: Default::default(),
            mode: PermissionMode::Supervised,
            plan: false,
            resume: None,
            fork: false,
            mcp: None,
            extras: ClaudeExtras::default(),
            tools: Default::default(),
        }
    }
}

/// Everything a session said, and what its rows look like now.
pub struct Client {
    pub session: Session,
    pub events: Vec<AgentEvent>,
    pub rows: Vec<Row>,
    index: HashMap<String, usize>,
    /// Longest wait for one event.
    pub patience: Duration,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub key: String,
    pub parent: Option<String>,
    pub body: ItemBody,
}

pub struct Ended {
    pub status: TurnStatus,
    pub error: Option<String>,
    pub usage: Option<TokenUsage>,
    pub model: Option<String>,
}

impl Client {
    pub async fn start(spec: SessionSpec) -> Self {
        Self {
            session: start(spec).await.unwrap(),
            events: Vec::new(),
            rows: Vec::new(),
            index: HashMap::new(),
            patience: Duration::from_secs(20),
        }
    }

    pub async fn send(&self, command: AgentCommand) {
        self.session.commands.send(command).await.unwrap();
    }

    pub async fn prompt(&self, text: &str) {
        let text = text.to_owned();
        let images = Vec::new();
        self.send(AgentCommand::Prompt(Prompt { text, images }))
            .await;
    }

    pub async fn respond(&self, request_id: &str, answer: RequestAnswer) {
        let request_id = request_id.to_owned();
        self.send(AgentCommand::Respond { request_id, answer })
            .await;
    }

    pub async fn next(&mut self) -> AgentEvent {
        let event = tokio::time::timeout(self.patience, self.session.events.recv())
            .await
            .unwrap_or_else(|_| panic!("silent after {:#?}", self.events.last()))
            .unwrap_or_else(|| panic!("closed after {:#?}", self.events.last()));
        self.apply(&event);
        self.events.push(event.clone());
        event
    }

    fn apply(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::Item { key, parent, body } => {
                let row = Row {
                    key: key.clone(),
                    parent: parent.clone(),
                    body: body.clone(),
                };
                match self.index.get(key) {
                    Some(at) => self.rows[*at] = row,
                    None => {
                        self.index.insert(key.clone(), self.rows.len());
                        self.rows.push(row);
                    }
                }
            }
            AgentEvent::Append { key, text } => {
                let at = self.index[key];
                match &mut self.rows[at].body {
                    ItemBody::Assistant { text: known, .. }
                    | ItemBody::Reasoning { text: known, .. } => known.push_str(text),
                    ItemBody::Tool(call) => call.output.push_str(text),
                    body => panic!("appended to {body:?}"),
                }
            }
            _ => {}
        }
    }

    /// Reads until an event matches.
    pub async fn until<T>(&mut self, mut found: impl FnMut(&AgentEvent) -> Option<T>) -> T {
        loop {
            let event = self.next().await;
            if let Some(value) = found(&event) {
                return value;
            }
        }
    }

    pub async fn ended(&mut self) -> Ended {
        self.until(|event| match event.clone() {
            AgentEvent::TurnEnded {
                status,
                error,
                usage,
                model,
            } => Some(Ended {
                status,
                error: error.map(|error| error.message),
                usage,
                model,
            }),
            AgentEvent::Exited { error } => panic!("exited: {error:?}"),
            _ => None,
        })
        .await
    }

    pub async fn request(&mut self) -> (String, RequestBody) {
        self.until(|event| match event {
            AgentEvent::Request { id, body, .. } => Some((id.clone(), body.clone())),
            AgentEvent::TurnEnded { status, .. } => panic!("ended {status:?} without asking"),
            _ => None,
        })
        .await
    }

    pub async fn exited(&mut self) -> Option<String> {
        let error = self
            .until(|event| match event {
                AgentEvent::Exited { error } => Some(error.clone()),
                _ => None,
            })
            .await;
        assert!(self.session.events.recv().await.is_none(), "the last event");
        error
    }

    /// Runs a turn that asks nothing and returns everything the agent said.
    pub async fn say(&mut self, text: &str) -> String {
        let before = self.rows.len();
        self.prompt(text).await;
        let ended = self.ended().await;
        assert_eq!(ended.status, TurnStatus::Completed, "{:?}", ended.error);
        self.answers(before)
    }

    /// Text of the assistant rows from `first` on, without what subagents said.
    pub fn answers(&self, first: usize) -> String {
        let own = self.rows[first..].iter().filter(|row| row.parent.is_none());
        let texts = own.filter_map(|row| match &row.body {
            ItemBody::Assistant { text, streaming } => {
                assert!(!streaming, "left open: {text}");
                Some(text.as_str())
            }
            _ => None,
        });
        texts.collect::<Vec<_>>().join("\n")
    }

    pub fn tools(&self) -> Vec<&ToolCall> {
        let calls = self.rows.iter().filter_map(|row| match &row.body {
            ItemBody::Tool(call) => Some(call),
            _ => None,
        });
        calls.collect()
    }
}

pub fn efforts(model: &ModelInfo) -> Vec<&str> {
    model
        .efforts
        .iter()
        .map(|effort| effort.id.as_str())
        .collect()
}

pub const ALLOW: RequestAnswer = RequestAnswer::Allow {
    scope: AllowScope::Once,
};

/// A change of settings that leaves plan mode off.
pub fn configure(model: Option<&str>, effort: Option<&str>, mode: PermissionMode) -> AgentCommand {
    AgentCommand::Configure {
        model: model.map(str::to_owned),
        effort: effort.map(str::to_owned),
        tuning: Default::default(),
        mode,
        plan: false,
    }
}

pub fn native_id(client: &Client) -> String {
    let id = client.events.iter().rev().find_map(|event| match event {
        AgentEvent::SessionReady { native_id } => Some(native_id.clone()),
        _ => None,
    });
    id.expect("a conversation id")
}

pub fn notices(client: &Client) -> Vec<(NoticeLevel, String)> {
    let notices = client.rows.iter().filter_map(|row| match &row.body {
        ItemBody::Notice { level, text } => Some((*level, text.clone())),
        _ => None,
    });
    notices.collect()
}

pub fn count(client: &Client, matches: impl Fn(&AgentEvent) -> bool) -> usize {
    client.events.iter().filter(|event| matches(event)).count()
}

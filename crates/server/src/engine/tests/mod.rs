//! The real engine, store, git and agent driver, with a scripted agent that is free.

mod broken;
mod calls;
mod crew;
mod history;
mod list;
mod moving;
mod queue;
mod restart;
mod resume;
mod side;
mod stops;
mod tooling;
mod turns;
mod workspaces;

use super::*;
use crate::{App, Config, auth::Auth, catalog::Catalog, hub::Hub, terminals::Terminals};
use rustycrew_store::Store;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::SystemTime,
};
use tempfile::TempDir;

/// More than any step takes, also on a busy machine.
const PATIENCE: Duration = Duration::from_secs(60);

/// Folders of one test, and a server working in them.
struct World {
    app: Shared,
    project: Project,
    dir: TempDir,
}

/// The fake agent, built when it is missing or older than its sources.
fn fake_agent() -> &'static str {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let test = std::env::current_exe().unwrap();
        let profile = test
            .ancestors()
            .find(|dir| dir.join(".cargo-lock").is_file())
            .expect("tests run from cargo's target folder");
        let binary = profile.join(format!(
            "rustycrew-fake-agent{}",
            std::env::consts::EXE_SUFFIX
        ));
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fake-agent/src");
        if modified(&binary) <= newest(&sources) {
            let mut build = Command::new(env!("CARGO"));
            build.args(["build", "-p", "rustycrew-fake-agent", "--target-dir"]);
            build.arg(profile.parent().unwrap());
            assert!(build.status().unwrap().success(), "the fake agent builds");
        }
        binary.to_str().unwrap().to_owned()
    })
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|meta| meta.modified()).ok()
}

fn newest(dir: &Path) -> Option<SystemTime> {
    let entries = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap());
    let times = entries.map(|entry| match entry.file_type().unwrap().is_dir() {
        true => newest(&entry.path()),
        false => modified(&entry.path()),
    });
    times.max().flatten()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@localhost"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn config(mode: PermissionMode) -> RunConfig {
    RunConfig {
        agent: "fake".into(),
        model: None,
        effort: None,
        mode,
        plan: false,
        options: Default::default(),
    }
}

fn text(text: &str) -> MessageInput {
    MessageInput {
        text: text.into(),
        ..MessageInput::default()
    }
}

fn open_app(data: PathBuf, timing: Timing) -> Shared {
    let config = Config::new(data, "127.0.0.1:0".parse().unwrap());
    std::fs::create_dir_all(config.attachments()).unwrap();
    Arc::new(App {
        boot_id: "boot".into(),
        store: Store::open(&config.database()).unwrap(),
        hub: Hub::new(),
        catalog: Catalog::new(),
        engine: Engine::with_timing(timing),
        terminals: Terminals::new(),
        browser: crate::browser::Browser::default(),
        auth: Auth::new(),
        connect: crate::connect::Connect::default(),
        dictation: Default::default(),
        counting: Default::default(),
        resets: Default::default(),
        awake: Default::default(),
        updates: Default::default(),
        machine: rustycrew_peer::MachineSecret::generate().unwrap(),
        config,
    })
}

impl World {
    async fn new() -> Self {
        Self::with(Timing::default()).await
    }

    /// A project with one commit, and the fake agent as the only one turned on.
    async fn with(timing: Timing) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("project");
        std::fs::create_dir(&folder).unwrap();
        git(&folder, &["init", "-q", "-b", "main"]);
        std::fs::write(folder.join("README.md"), "# Test\n").unwrap();
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "-q", "-m", "first"]);
        let app = open_app(dir.path().join("data"), timing);
        let project = project("prj", &folder);
        app.store.project_save(&project).await.unwrap();
        let world = Self { app, project, dir };
        let agents = ["fake", "other"].map(|id| (id.into(), world.agent(id)));
        let off = ["claude", "codex", "opencode", "gemini", "copilot"].map(|id| {
            let settings = AgentSettings {
                enabled: false,
                ..AgentSettings::default()
            };
            (id.into(), settings)
        });
        world
            .set(|settings| {
                settings.shell = rustycrew_platform::testing::SHELL.into();
                settings.agents = agents.into_iter().chain(off).collect();
            })
            .await;
        Engine::start(&world.app).await.unwrap();
        world
    }

    fn agent(&self, id: &str) -> AgentSettings {
        let home = self.dir.path().join(id);
        AgentSettings {
            driver: Some(Driver::Claude),
            command: fake_agent().into(),
            env: BTreeMap::from([
                (
                    "RUSTYCREW_FAKE_HOME".into(),
                    home.to_str().unwrap().to_owned(),
                ),
                ("RUSTYCREW_FAKE_SPEED".into(), "20".into()),
            ]),
            ..AgentSettings::default()
        }
    }

    async fn set(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.app.store.settings().await.unwrap();
        change(&mut settings);
        self.app.store.settings_save(&settings).await.unwrap();
    }

    async fn set_actions(&mut self, commands: &[&str]) {
        let action = |command: &&str| ProjectAction {
            name: "Prepare".into(),
            command: (*command).into(),
            on_worktree: true,
            ..ProjectAction::default()
        };
        self.project.actions = commands.iter().map(action).collect();
        self.app.store.project_save(&self.project).await.unwrap();
    }

    /// A new server on the same data.
    async fn restart(&mut self) {
        self.app.engine.shutdown(&self.app).await;
        self.app = open_app(self.dir.path().join("data"), self.app.engine.timing);
        Engine::start(&self.app).await.unwrap();
    }

    fn folder(&self) -> &Path {
        Path::new(&self.project.path)
    }

    fn file(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.folder().join(name)).ok()
    }

    fn options(&self, mode: PermissionMode, message: Option<&str>) -> NewThread {
        NewThread {
            project_id: self.project.id.clone(),
            config: config(mode),
            workspace: WorkspaceKind::Local,
            base_branch: None,
            title: None,
            origin: None,
            message: message.map(text),
        }
    }

    async fn create(&self, new: NewThread) -> Reply<Thread> {
        self.app.engine.create(&self.app, new).await
    }

    /// A thread with full access that starts with this message.
    async fn start(&self, message: &str) -> ThreadId {
        self.start_in(PermissionMode::FullAccess, message).await
    }

    async fn start_in(&self, mode: PermissionMode, message: &str) -> ThreadId {
        let new = self.options(mode, Some(message));
        self.create(new).await.unwrap().id
    }

    async fn deliver(&self, id: &ThreadId, message: &str, delivery: Delivery) -> Reply<()> {
        let key = new_id("key");
        let engine = &self.app.engine;
        engine
            .send(&self.app, id, &key, text(message), delivery)
            .await
    }

    async fn send(&self, id: &ThreadId, message: &str) {
        self.deliver(id, message, Delivery::Queue).await.unwrap();
    }

    /// Sends a message and waits for the end of its turn.
    async fn turn(&self, id: &ThreadId, message: &str) -> ThreadView {
        self.send(id, message).await;
        self.settled(id).await
    }

    /// The same in a new session of the agent.
    async fn fresh_turn(&self, id: &ThreadId, message: &str) -> ThreadView {
        let message = MessageInput {
            fresh: true,
            ..text(message)
        };
        let engine = &self.app.engine;
        let sent = engine
            .send(&self.app, id, &new_id("key"), message, Delivery::Steer)
            .await;
        sent.unwrap();
        self.settled(id).await
    }

    async fn view(&self, id: &ThreadId) -> ThreadView {
        self.app.engine.view(&self.app, id, None).await.unwrap()
    }

    /// Waits for a state the thread stays in long enough to be seen.
    async fn until(&self, id: &ThreadId, seen: impl Fn(&ThreadView) -> bool) -> ThreadView {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let view = self.view(id).await;
            if seen(&view) {
                return view;
            }
            assert!(Instant::now() < deadline, "never happened: {view:#?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Waits until nothing goes on in the thread, and checks that nothing was left open.
    async fn settled(&self, id: &ThreadId) -> ThreadView {
        let view = self
            .until(id, |view| {
                let measuring = |turn: &Turn| turn.checkpoint == Checkpoint::Pending;
                let waiting = !view.queue.is_empty() && !view.thread.queue_paused;
                !view.thread.status.is_busy() && !waiting && !view.turns.iter().any(measuring)
            })
            .await;
        assert_eq!(view.requests, []);
        let running = |turn: &Turn| turn.status == TurnStatus::Running || turn.ended_at.is_none();
        assert!(!view.turns.iter().any(running), "{view:#?}");
        let open = |item: &Item| item.body.is_open();
        assert!(!view.items.iter().any(open), "{view:#?}");
        view
    }

    /// Ends an `endless` answer, and waits until everything after it is done too.
    async fn enough(&self, id: &ThreadId) -> ThreadView {
        let sign = self.dir.path().join("fake/enough");
        std::fs::write(&sign, "").unwrap();
        let view = self.settled(id).await;
        std::fs::remove_file(sign).unwrap();
        view
    }

    async fn request(&self, id: &ThreadId) -> Request {
        let view = self.until(id, |view| !view.requests.is_empty()).await;
        assert!(view.thread.status.needs_user());
        view.requests[0].clone()
    }

    async fn respond(&self, request: &Request, answer: RequestAnswer) -> Reply<()> {
        let engine = &self.app.engine;
        engine
            .respond(&self.app, &request.thread_id, &request.id, answer)
            .await
    }

    async fn interrupt(&self, id: &ThreadId) {
        self.app.engine.interrupt(&self.app, id).await.unwrap();
    }

    async fn update(&self, id: &ThreadId, patch: ThreadPatch) -> Reply<Thread> {
        self.app.engine.update(&self.app, id, patch).await
    }

    async fn revert(&self, id: &ThreadId, turn: &Turn, files: bool) -> Reply<()> {
        let engine = &self.app.engine;
        engine.revert(&self.app, id, &turn.id, files).await
    }

    async fn delete(&self, id: &ThreadId, worktree: bool) -> Reply<()> {
        self.app.engine.delete(&self.app, id, worktree).await
    }

    /// Makes every snapshot take this long: git runs the filter on each file that changed.
    fn slow_snapshots(&self, seconds: f32) {
        let filter = format!("sleep {seconds}; cat");
        git(self.folder(), &["config", "filter.slow.clean", &filter]);
        std::fs::write(self.folder().join(".gitattributes"), "*.md filter=slow\n").unwrap();
    }
}

fn project(id: &str, folder: &Path) -> Project {
    Project {
        id: id.into(),
        name: "My Project".into(),
        path: folder.to_str().unwrap().into(),
        is_git: true,
        default_branch: None,
        missing: false,
        position: 0,
        pinned: false,
        created_at: 0,
        default_config: None,
        default_workspace: None,
        actions: Vec::new(),
        scratch: false,
        agent_browser: None,
    }
}

fn is_refused<T>(reply: Reply<T>, code: ErrorCode) -> bool {
    reply.is_err_and(|error| error.code == code)
}

/// What the agent said, one text per row.
fn said(view: &ThreadView) -> Vec<&str> {
    let texts = view.items.iter().filter_map(|item| match &item.body {
        ItemBody::Assistant { text, .. } => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// What the user wrote, and whether during a turn.
fn wrote(view: &ThreadView) -> Vec<(&str, bool)> {
    let texts = view.items.iter().filter_map(|item| match &item.body {
        ItemBody::User { text, state, .. } => Some((text.as_str(), state.is_steer())),
        _ => None,
    });
    texts.collect()
}

fn tools(view: &ThreadView) -> Vec<&ToolCall> {
    let calls = view.items.iter().filter_map(|item| match &item.body {
        ItemBody::Tool(call) => Some(call),
        _ => None,
    });
    calls.collect()
}

fn notices(view: &ThreadView) -> Vec<(NoticeLevel, &str)> {
    let notices = view.items.iter().filter_map(|item| match &item.body {
        ItemBody::Notice { level, text } => Some((*level, text.as_str())),
        _ => None,
    });
    notices.collect()
}

fn statuses(view: &ThreadView) -> Vec<TurnStatus> {
    view.turns.iter().map(|turn| turn.status).collect()
}

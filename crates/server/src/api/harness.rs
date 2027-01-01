//! A server on a temporary folder, with the scripted agent that costs nothing.

use crate::{
    App, Shared,
    auth::Auth,
    browser::Browser,
    catalog::Catalog,
    config::Config,
    engine::{Engine, NewThread, Reply},
    hub::{ClientId, Hub},
    terminals::Terminals,
};
use rustycrew_proto::{rpc::*, *};
use rustycrew_store::Store;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime},
};
use tempfile::TempDir;

/// More than any step takes, also on a busy machine.
pub const PATIENCE: Duration = Duration::from_secs(60);

pub struct World {
    pub app: Shared,
    pub project: Project,
    pub dir: TempDir,
}

/// The fake agent, built when it is missing or older than its sources.
pub fn fake_agent() -> &'static str {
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

pub fn git(dir: &Path, args: &[&str]) -> String {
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

pub fn device(access: Access) -> Device {
    Device {
        id: "dev".into(),
        name: "Test browser".into(),
        access,
        created_at: 0,
        last_seen_at: 0,
        current: true,
        client: ClientKind::Browser,
        approved_by: None,
    }
}

pub fn config(mode: PermissionMode) -> RunConfig {
    RunConfig {
        agent: "fake".into(),
        model: None,
        effort: None,
        mode,
        plan: false,
        options: Default::default(),
    }
}

pub fn text(text: &str) -> MessageInput {
    MessageInput {
        text: text.into(),
        ..MessageInput::default()
    }
}

impl World {
    /// A project folder with one commit, and the fake agent as the only agent turned on.
    pub async fn new() -> Self {
        Self::with(Browser::default()).await
    }

    pub async fn with(browser: Browser) -> Self {
        Self::configured(browser, |_| {}).await
    }

    pub async fn configured(browser: Browser, change: impl FnOnce(&mut Config)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("project").canonicalize_or_create();
        git(&folder, &["init", "-q", "-b", "main"]);
        git(&folder, &["config", "core.autocrlf", "false"]);
        std::fs::write(folder.join("README.md"), "# Test\n").unwrap();
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "-q", "-m", "first"]);
        let data = dir.path().join("data");
        let mut config = Config::new(data, "127.0.0.1:0".parse().unwrap());
        config.local_url = "http://127.0.0.1:4577".into();
        std::fs::create_dir_all(config.attachments()).unwrap();
        change(&mut config);
        let app = Arc::new(App {
            boot_id: "boot".into(),
            store: Store::open(&config.database()).unwrap(),
            hub: Hub::new(),
            catalog: Catalog::new(),
            engine: Engine::new(),
            terminals: Terminals::new(),
            browser,
            auth: Auth::new(),
            connect: crate::connect::Connect::default(),
            dictation: crate::dictation::Dictation::default(),
            counting: Default::default(),
            resets: Default::default(),
            awake: Default::default(),
            updates: Default::default(),
            machine: rustycrew_peer::MachineSecret::generate().unwrap(),
            config,
        });
        let project = Project {
            id: "prj".into(),
            name: "My Project".into(),
            path: folder.to_str().unwrap().into(),
            is_git: true,
            default_branch: Some("main".into()),
            missing: false,
            position: 0,
            pinned: false,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            actions: Vec::new(),
            scratch: false,
            agent_browser: None,
        };
        app.store.project_save(&project).await.unwrap();
        let world = Self { app, project, dir };
        world
            .set(|settings| {
                settings.shell = rustycrew_platform::testing::SHELL.into();
                let fake = AgentSettings {
                    driver: Some(Driver::Claude),
                    command: fake_agent().into(),
                    env: BTreeMap::from([
                        (
                            "RUSTYCREW_FAKE_HOME".into(),
                            world.dir.path().join("fake").to_str().unwrap().into(),
                        ),
                        ("RUSTYCREW_FAKE_SPEED".into(), "20".into()),
                        (
                            "RUSTYCREW_FAKE_PIDS".into(),
                            world.dir.path().join("pids").to_str().unwrap().into(),
                        ),
                    ]),
                    ..AgentSettings::default()
                };
                settings.agents.insert("fake".into(), fake);
                for id in ["claude", "codex", "opencode", "gemini", "copilot"] {
                    let off = AgentSettings {
                        enabled: false,
                        ..AgentSettings::default()
                    };
                    settings.agents.insert(id.into(), off);
                }
                settings.default_config.agent = "fake".into();
            })
            .await;
        Engine::start(&world.app).await.unwrap();
        world
    }

    pub async fn set(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.app.store.settings().await.unwrap();
        change(&mut settings);
        self.app.store.settings_save(&settings).await.unwrap();
    }

    pub fn folder(&self) -> &Path {
        Path::new(&self.project.path)
    }

    /// A call from a device with full access.
    pub async fn call<R: Rpc>(&self, call: R) -> Reply<R::Output> {
        self.call_as(&device(Access::Full), call).await
    }

    /// Saves settings from a client that was sent the stored ones.
    pub async fn save(&self, new: Settings) -> Reply<Settings> {
        let seen = self.app.store.settings().await.unwrap();
        let changes = SettingsPatch::between(&seen.for_client(Access::Full), &new).unwrap();
        self.call(SettingsSave { changes }).await
    }

    pub async fn call_as<R: Rpc>(&self, device: &Device, call: R) -> Reply<R::Output> {
        self.call_from(ClientId(7), device, call).await
    }

    pub async fn call_from<R: Rpc>(
        &self,
        client: ClientId,
        device: &Device,
        call: R,
    ) -> Reply<R::Output> {
        let value = crate::api::dispatch(&self.app, client, device, call.into_call()).await?;
        Ok(serde_json::from_value(value).expect("the reply has the type of its call"))
    }

    pub fn options(&self, mode: PermissionMode, message: Option<&str>) -> NewThread {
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

    /// A thread with this mode that starts with this message, if any.
    pub async fn thread(&self, mode: PermissionMode, message: Option<&str>) -> Thread {
        let new = self.options(mode, message);
        self.app.engine.create(&self.app, new).await.unwrap()
    }

    pub fn kill_agents(&self) {
        for entry in std::fs::read_dir(self.dir.path().join("pids")).unwrap() {
            let file = entry.unwrap();
            let pid = file.file_name().to_str().unwrap().parse().unwrap();
            rustycrew_platform::testing::Process::told_by(pid, &file.path()).kill();
        }
    }

    /// Waits until the thread is idle again.
    pub async fn settled(&self, id: &ThreadId) -> Thread {
        let thread = self
            .app
            .engine
            .wait_settled(&self.app, id, PATIENCE)
            .await
            .unwrap();
        assert!(!thread.status.is_busy(), "{thread:#?}");
        thread
    }

    pub async fn stored(&self, id: &ThreadId) -> Thread {
        self.app
            .store
            .thread(id)
            .await
            .unwrap()
            .expect("the thread exists")
    }

    /// What the user wrote in a thread, in order.
    pub async fn written(&self, id: &ThreadId) -> Vec<String> {
        let (items, _) = self.app.store.items_before(id, None, 500).await.unwrap();
        items
            .into_iter()
            .filter_map(|item| match item.body {
                ItemBody::User { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    /// What the agent said in a thread, in order.
    pub async fn said(&self, id: &ThreadId) -> Vec<String> {
        let (items, _) = self.app.store.items_before(id, None, 500).await.unwrap();
        items
            .into_iter()
            .filter_map(|item| match item.body {
                ItemBody::Assistant { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    /// Calls `check` until it is true.
    pub async fn eventually<F, Fut>(&self, what: &str, mut check: F)
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = bool>,
    {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while !check().await {
            assert!(
                tokio::time::Instant::now() < deadline,
                "never happened: {what}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

trait CanonicalOrCreate {
    fn canonicalize_or_create(self) -> PathBuf;
}

impl CanonicalOrCreate for PathBuf {
    fn canonicalize_or_create(self) -> PathBuf {
        std::fs::create_dir_all(&self).unwrap();
        rustycrew_platform::path::canonicalize(self).unwrap()
    }
}

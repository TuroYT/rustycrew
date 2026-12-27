//! A place to run the program in, and what the tests use to talk to it.

mod agent;
mod chrome;
mod client;
mod connect;
mod http;
mod server;

pub use agent::{ACP, CLAUDE};
pub use chrome::{Chrome, Page};
pub use client::{Client, Refused, assistant_text};
pub use connect::{Browser, Connect, Linking, PASSWORD, Phone};
pub use http::Answer;
pub use rustycrew_platform::testing::Process;
pub use server::{Exit, Server, run};

use rustycrew_platform::testing;
use rustycrew_proto::{rpc::*, *};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tempfile::TempDir;

/// More than any step takes, also when the machine does ten other things.
pub const PATIENCE: Duration = Duration::from_secs(120);
/// How often something that sends no event is looked at again.
const POLL: Duration = Duration::from_millis(20);

/// Programs a server and its agents may find. Real agents of this machine are not among them.
#[cfg(unix)]
const PROGRAMS: [&str; 10] = [
    "git", "sh", "cat", "echo", "env", "ls", "mkdir", "sleep", "stty", "touch",
];

/// The folders of one test: data of the server, a home, a project and the agent's own files.
pub struct World {
    dir: TempDir,
}

impl World {
    pub fn new() -> Self {
        // It may have to be built: not while a connection is open and waits.
        agent::program();
        let world = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        for folder in ["user", "agent", "bin", "shop"] {
            std::fs::create_dir(world.path(folder)).unwrap();
        }
        #[cfg(unix)]
        PROGRAMS.iter().for_each(|program| world.offer(program));
        // Without them Windows does not say where the data of programs is, and no browser starts
        // that is to be steered.
        #[cfg(windows)]
        for folder in ["Local", "Roaming"] {
            std::fs::create_dir_all(world.path("user/AppData").join(folder)).unwrap();
        }
        std::fs::write(
            world.path("user/.gitconfig"),
            "[user]\n\tname = Test\n\temail = test@localhost\n[init]\n\tdefaultBranch = main\n[core]\n\tautocrlf = false\n",
        )
        .unwrap();
        world.git(&["init", "-q", "-b", "main"]);
        std::fs::write(world.project().join("README.md"), "# Shop\n").unwrap();
        world.git(&["add", "."]);
        world.git(&["commit", "-q", "-m", "first"]);
        world
    }

    #[cfg(unix)]
    fn offer(&self, program: &str) {
        let paths = std::env::var_os("PATH").unwrap();
        let found = std::env::split_paths(&paths).map(|folder| folder.join(program));
        let real = found.into_iter().find(|path| path.is_file());
        let real = real.unwrap_or_else(|| panic!("{program} is needed by these tests"));
        std::os::unix::fs::symlink(real, self.path("bin").join(program)).unwrap();
    }

    /// As if the user had never installed it.
    #[cfg(unix)]
    pub fn uninstall(&self, program: &str) {
        std::fs::remove_file(self.path("bin").join(program)).unwrap();
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    /// The data folder.
    pub fn home(&self) -> PathBuf {
        self.path("data")
    }
    /// A git repository with one commit.
    pub fn project(&self) -> PathBuf {
        self.path("shop")
    }

    /// Runs git in the project, outside the server.
    pub fn git(&self, args: &[&str]) -> String {
        git(&self.project(), &self.path("user"), args)
    }

    /// The program, with only what this world contains around it. On Windows it also looks
    /// where programs install themselves, so nothing can be hidden from it there.
    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rustycrew"));
        command
            .args(args)
            .current_dir(self.dir.path())
            .env("RUSTYCREW_HOME", self.home())
            .env("HOME", self.path("user"));
        #[cfg(unix)]
        command
            .env_clear()
            .env("PATH", self.path("bin"))
            .env("HOME", self.path("user"))
            .env("SHELL", self.path("bin/sh"))
            .env("LANG", "C.UTF-8")
            .env("RUSTYCREW_HOME", self.home());
        #[cfg(windows)]
        command
            .env("USERPROFILE", self.path("user"))
            .env("APPDATA", self.path("user/AppData/Roaming"))
            .env("LOCALAPPDATA", self.path("user/AppData/Local"));
        command
    }

    /// Starts a server with both fake agents set up, and a browser paired with full access.
    pub async fn start(&self) -> (Server, Client) {
        self.start_with(&[]).await
    }

    /// The same, with more options of `serve`.
    pub async fn start_with(&self, options: &[&str]) -> (Server, Client) {
        let server = Server::start_with(self, options).await;
        let client = server.pair(self, false).await;
        self.set_up_agents(&client).await;
        (server, client)
    }

    pub async fn set_up_agents(&self, client: &Client) {
        let seen = client.read(|state| state.hello.settings.clone());
        let mut settings = seen.clone();
        settings.agents = agent::settings(&self.path("agent"));
        if cfg!(windows) {
            settings.shell = testing::SHELL.into();
        }
        let changes = SettingsPatch::between(&seen, &settings).unwrap();
        client.call(SettingsSave { changes }).await;
    }

    pub async fn add_project(&self, client: &Client) -> Project {
        let path = self.project().to_str().unwrap().to_owned();
        client.call(ProjectAdd { path }).await
    }

    /// Lets the agents that answer `endless` finish.
    pub fn enough(&self) {
        std::fs::write(self.path("agent/enough"), "").unwrap();
    }

    /// Agents started so far, ended or not.
    pub fn agent_processes(&self) -> Vec<Process> {
        let Ok(entries) = std::fs::read_dir(self.path("agent/pids")) else {
            return Vec::new();
        };
        let files = entries.map(|entry| entry.unwrap());
        files
            .map(|file| {
                let name = file.file_name().into_string().unwrap();
                Process::told_by(name.parse().unwrap(), &file.path())
            })
            .collect()
    }

    /// The process that wrote its number in a file of the project folder.
    pub async fn process_in(&self, file: &Path) -> Process {
        eventually("a program to tell its number", || {
            let text = std::fs::read_to_string(file).ok()?;
            let pid = text.strip_suffix('\n')?.trim().parse().unwrap();
            Some(Process::told_by(pid, file))
        })
        .await
    }
}

impl Drop for World {
    /// A test that failed must not leave agents behind.
    fn drop(&mut self) {
        for process in self.agent_processes() {
            process.kill();
        }
    }
}

pub fn git(folder: &Path, home: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(folder)
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

pub async fn wait_until_gone(processes: &[Process]) {
    eventually("every process to be gone", || {
        (!processes.iter().any(Process::is_alive)).then_some(())
    })
    .await;
}

/// For what happens outside the server, which sends no event about it.
pub async fn eventually<T>(what: &str, look: impl Fn() -> Option<T>) -> T {
    eventually_asked(what, async || look()).await
}

pub async fn eventually_asked<T>(what: &str, mut look: impl AsyncFnMut() -> Option<T>) -> T {
    let found = async {
        loop {
            if let Some(found) = look().await {
                return found;
            }
            tokio::time::sleep(POLL).await;
        }
    };
    tokio::time::timeout(PATIENCE, found)
        .await
        .unwrap_or_else(|_| panic!("waited too long for {what}"))
}

pub fn run_config(agent: &str, mode: PermissionMode) -> RunConfig {
    RunConfig {
        agent: agent.into(),
        model: None,
        effort: None,
        mode,
        plan: false,
        options: Default::default(),
    }
}

pub fn message(text: &str) -> MessageInput {
    MessageInput {
        text: text.into(),
        ..MessageInput::default()
    }
}

/// A new thread in the project folder itself.
pub fn thread_in(project: &Project, agent: &str, mode: PermissionMode) -> ThreadCreate {
    ThreadCreate {
        project_id: project.id.clone(),
        config: run_config(agent, mode),
        workspace: WorkspaceKind::Local,
        base_branch: None,
        start_from_remote: false,
        message: None,
    }
}

type Agents = BTreeMap<AgentId, AgentSettings>;

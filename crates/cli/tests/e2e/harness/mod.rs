//! A place to run the program in, and what the tests use to talk to it.

mod agent;
mod client;
mod http;
mod server;

pub use agent::{ACP, CLAUDE};
pub use client::{Client, Refused, assistant_text};
pub use http::Answer;
pub use server::{Server, run};

use rustix::process::{Pid, Signal, kill_process, test_kill_process};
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
        for program in PROGRAMS {
            world.offer(program);
        }
        std::fs::write(
            world.path("user/.gitconfig"),
            "[user]\n\tname = Test\n\temail = test@localhost\n[init]\n\tdefaultBranch = main\n",
        )
        .unwrap();
        world.git(&["init", "-q", "-b", "main"]);
        std::fs::write(world.project().join("README.md"), "# Shop\n").unwrap();
        world.git(&["add", "."]);
        world.git(&["commit", "-q", "-m", "first"]);
        world
    }

    fn offer(&self, program: &str) {
        let paths = std::env::var_os("PATH").unwrap();
        let found = std::env::split_paths(&paths).map(|folder| folder.join(program));
        let real = found.into_iter().find(|path| path.is_file());
        let real = real.unwrap_or_else(|| panic!("{program} is needed by these tests"));
        std::os::unix::fs::symlink(real, self.path("bin").join(program)).unwrap();
    }

    /// As if the user had never installed it.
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

    /// The program, with only what this world contains around it.
    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rustycrew"));
        command
            .args(args)
            .env_clear()
            .env("PATH", self.path("bin"))
            .env("HOME", self.path("user"))
            .env("SHELL", self.path("bin/sh"))
            .env("LANG", "C.UTF-8")
            .env("RUSTYCREW_HOME", self.home())
            .current_dir(self.dir.path());
        command
    }

    /// Starts a server with both fake agents set up, and a browser paired with full access.
    pub async fn start(&self) -> (Server, Client) {
        let server = Server::start(self).await;
        let client = server.pair(self, false).await;
        self.set_up_agents(&client).await;
        (server, client)
    }

    pub async fn set_up_agents(&self, client: &Client) {
        let mut settings = client.read(|state| state.hello.settings.clone());
        settings.agents = agent::settings(&self.path("agent"));
        client.call(SettingsSave { settings }).await;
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
    pub fn agent_processes(&self) -> Vec<Pid> {
        let Ok(entries) = std::fs::read_dir(self.path("agent/pids")) else {
            return Vec::new();
        };
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.map(|name| pid(&name)).collect()
    }

    /// The process that wrote its number in a file of the project folder.
    pub async fn process_in(&self, file: &Path) -> Pid {
        eventually("a program to tell its number", || {
            let text = std::fs::read_to_string(file).ok()?;
            text.ends_with('\n').then(|| pid(text.trim()))
        })
        .await
    }
}

impl Drop for World {
    /// A test that failed must not leave agents behind.
    fn drop(&mut self) {
        for process in self.agent_processes() {
            let _ = kill_process(process, Signal::KILL);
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

fn pid(text: &str) -> Pid {
    Pid::from_raw(text.parse().unwrap()).unwrap()
}

pub fn is_alive(process: Pid) -> bool {
    test_kill_process(process).is_ok()
}

pub async fn wait_until_gone(processes: &[Pid]) {
    eventually("every process to be gone", || {
        (!processes.iter().any(|process| is_alive(*process))).then_some(())
    })
    .await;
}

/// For what happens outside the server, which sends no event about it.
pub async fn eventually<T>(what: &str, look: impl Fn() -> Option<T>) -> T {
    let found = async {
        loop {
            if let Some(found) = look() {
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

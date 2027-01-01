//! Installing an agent, signing in to it and updating it, from the settings.
//!
//! The client names an agent and an action. The command comes from the table in [`plan`]: nothing
//! that a client or a setting says becomes part of a command line, except the program of the
//! agent, which is started as a program and not read by a shell. It runs in a terminal that the
//! person sees and types in, so a sign-in never passes through RustyCrew.

use super::{Reply, conflict, not_found, paths};
use crate::{Shared, catalog, hub::ClientId, util::internal};
use rustycrew_agents::{
    Launch,
    history::{Source, account_folder},
};
use rustycrew_platform::program::{self, Program};
use rustycrew_proto::{rpc::AgentSetupRun, *};
use rustycrew_term::{TermEvent, TermSpec, Terminal};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};
use tokio::sync::broadcast::error::RecvError;

/// The agents whose own commands are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Claude,
    Codex,
    OpenCode,
    Gemini,
}

impl Tool {
    /// From the program that the entry starts. A program of another name may be anything that
    /// speaks the same protocol, and is left alone.
    fn of(launch: &Launch) -> Option<Self> {
        let name = Path::new(&launch.command).file_stem()?.to_str()?;
        match (name.to_ascii_lowercase().as_str(), launch.driver) {
            ("claude", Driver::Claude) => Some(Self::Claude),
            ("codex", Driver::Codex) => Some(Self::Codex),
            ("opencode", Driver::Acp) => Some(Self::OpenCode),
            ("gemini", Driver::Acp) => Some(Self::Gemini),
            _ => None,
        }
    }
}

/// What the machine has.
struct Machine<'a> {
    windows: bool,
    has: &'a dyn Fn(&str) -> bool,
    /// The person who asks sits in front of it, and not at another device.
    here: bool,
}

/// What a step runs.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Plan {
    /// A line of this table, for `bash` or PowerShell.
    Script(&'static str),
    /// Packages from npm, with the program `npm`.
    Npm(&'static str),
    /// The program of the agent, with these arguments.
    Agent(&'static [&'static str]),
}

fn plan(tool: Tool, action: SetupAction, machine: &Machine) -> Option<Plan> {
    let script = |unix, windows| {
        let (line, tools): (_, &[&str]) = match machine.windows {
            true => (windows, &["powershell"]),
            false => (unix, &["bash", "curl"]),
        };
        tools
            .iter()
            .all(|tool| (machine.has)(tool))
            .then_some(Plan::Script(line))
    };
    let npm = |package| (machine.has)("npm").then_some(Plan::Npm(package));
    match (action, tool) {
        (SetupAction::Install, Tool::Claude) => script(
            "curl -fsSL https://claude.ai/install.sh | bash",
            "irm https://claude.ai/install.ps1 | iex",
        ),
        (SetupAction::Install, Tool::Codex) => script(
            "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh",
            "$env:CODEX_NON_INTERACTIVE='1'; irm https://chatgpt.com/codex/install.ps1 | iex",
        ),
        (SetupAction::Install, Tool::OpenCode) if machine.windows => npm("opencode-ai"),
        (SetupAction::Install, Tool::OpenCode) => {
            script("curl -fsSL https://opencode.ai/install | bash", "")
        }
        (SetupAction::Install, Tool::Gemini) => npm("@google/gemini-cli"),
        (SetupAction::SignIn, Tool::Claude) => Some(Plan::Agent(&["auth", "login"])),
        // The usual sign-in of Codex ends on a page of the machine itself.
        (SetupAction::SignIn, Tool::Codex) if !machine.here => {
            Some(Plan::Agent(&["login", "--device-auth"]))
        }
        (SetupAction::SignIn, Tool::Codex) => Some(Plan::Agent(&["login"])),
        (SetupAction::SignIn, Tool::OpenCode) => Some(Plan::Agent(&["auth", "login"])),
        (SetupAction::Update, Tool::Claude | Tool::Codex) => Some(Plan::Agent(&["update"])),
        (SetupAction::Update, Tool::OpenCode) => Some(Plan::Agent(&["upgrade"])),
        // Gemini CLI signs in inside its own interface, and updates the way it was installed.
        (SetupAction::SignIn | SetupAction::Update, Tool::Gemini) => None,
        (SetupAction::Unknown, _) => None,
    }
}

impl Plan {
    /// As a person would type it.
    fn shown(&self, command: &str) -> String {
        match self {
            Self::Script(line) => (*line).to_owned(),
            Self::Npm(package) => format!("npm install -g {package}"),
            Self::Agent(args) => format!("{command} {}", args.join(" ")),
        }
    }

    /// The program to start, found in the folders of `path`.
    fn program(&self, command: &str, path: &OsStr) -> Option<Program> {
        let start = |name: &str, args: &[&str]| {
            let mut program = match cfg!(windows) {
                true => program::resolve(OsStr::new(name), path)?,
                false => Program {
                    path: program::find(OsStr::new(name), path)?,
                    args: Vec::new(),
                },
            };
            program.args.extend(args.iter().map(OsString::from));
            Some(program)
        };
        match self {
            // A download that fails must not count as an empty script that went well.
            Self::Script(line) if !cfg!(windows) => {
                start("bash", &["-c", &format!("set -o pipefail; {line}")])
            }
            Self::Script(line) => start(
                "powershell",
                &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", line],
            ),
            Self::Npm(package) => start("npm", &["install", "-g", package]),
            Self::Agent(args) => start(command, args),
        }
    }
}

/// An entry of the settings and what is known about it.
struct Entry {
    launch: Launch,
    status: AgentStatus,
    path: OsString,
    here: bool,
}

impl Entry {
    async fn find(app: &Shared, client: ClientId, agent: &AgentId) -> Reply<Self> {
        let settings = app.store.settings().await.map_err(internal)?;
        let mut all = catalog::described(&settings).into_iter();
        let Some((_, launch)) = all.find(|(id, _)| id == agent) else {
            return Err(not_found("This agent is no longer in the settings."));
        };
        // One that is turned off is not looked at, so nothing is known about it.
        let status = app.catalog.get(agent).map(|info| info.status);
        let own = launch.env.get("PATH").map(OsString::from);
        Ok(Self {
            launch,
            status: status.unwrap_or(AgentStatus::Checking),
            path: own.unwrap_or_else(program::search_path),
            here: app.hub.is_local(client),
        })
    }

    /// The program that does it and the command to show, when it makes sense now.
    fn step(&self, action: SetupAction) -> Option<(Program, String)> {
        let missing = matches!(self.status, AgentStatus::Missing { .. });
        let waits = matches!(self.status, AgentStatus::Disabled | AgentStatus::Checking);
        let command = self.launch.command.as_str();
        // A path that leads nowhere is for the user to correct.
        let is_name = Path::new(command).components().count() == 1;
        let fits = match action {
            SetupAction::Install => missing && is_name,
            _ => !missing && !waits,
        };
        if !fits {
            return None;
        }
        let has = |name: &str| program::find(OsStr::new(name), &self.path).is_some();
        let machine = Machine {
            windows: cfg!(windows),
            has: &has,
            here: self.here,
        };
        let plan = plan(Tool::of(&self.launch)?, action, &machine)?;
        Some((plan.program(command, &self.path)?, plan.shown(command)))
    }

    /// What tells the program which account it is for. Its keys and other variables stay out of
    /// a terminal that shows what it is given.
    fn account(&self) -> BTreeMap<String, String> {
        const PLACES: [&str; 6] = [
            "CODEX_SQLITE_HOME",
            "HOME",
            "USERPROFILE",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
        ];
        let own = account_folder(self.launch.driver).map(|(variable, _)| variable);
        let env = self.launch.env.iter();
        env.filter(|(name, _)| own == Some(name.as_str()) || PLACES.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }
}

pub async fn get(app: &Shared, client: ClientId, agent: &AgentId) -> Reply<AgentSetup> {
    let entry = Entry::find(app, client, agent).await?;
    let folder = Source::of(&entry.launch).map(|source| source.root().display().to_string());
    let steps = [
        SetupAction::Install,
        SetupAction::SignIn,
        SetupAction::Update,
    ]
    .into_iter()
    .filter_map(|action| {
        let (_, command) = entry.step(action)?;
        Some(AgentStep { action, command })
    })
    .collect();
    Ok(AgentSetup { folder, steps })
}

pub async fn run(app: &Shared, client: ClientId, call: AgentSetupRun) -> Reply<TerminalInfo> {
    let entry = Entry::find(app, client, &call.agent).await?;
    let Some((program, command)) = entry.step(call.action) else {
        return Err(conflict(
            "This cannot be done for the agent now. Check the agents again, or use a terminal.",
        ));
    };
    let mut env = BTreeMap::new();
    if call.action == SetupAction::SignIn {
        env = entry.account();
        // Codex refuses to start without it.
        if let Some(source) = Source::of(&entry.launch).filter(|_| !env.is_empty()) {
            super::accounts::create(&[source.root().to_owned()])?;
        }
    }
    env.insert("PATH".into(), entry.path.to_string_lossy().into_owned());
    let title = match catalog::is_built_in(call.agent.as_str()) {
        true => command,
        false => format!("{}: {command}", call.agent),
    };
    let spec = TermSpec {
        // Not a project: its settings have no say in this.
        cwd: start_folder()?,
        shell: String::new(),
        env,
        cols: call.cols,
        rows: call.rows,
        command: None,
    };
    let terminals = &app.terminals;
    let (info, started) = terminals
        .run(app, call.project_id, &title, spec, program)
        .await?;
    if let Some(terminal) = started {
        let app = app.clone();
        tokio::spawn(async move {
            ended(terminal).await;
            app.catalog.refresh(&app).await;
        });
    }
    Ok(info)
}

fn start_folder() -> Reply<PathBuf> {
    let home = paths::home()?;
    Ok(match home.is_dir() {
        true => home,
        false => std::env::temp_dir(),
    })
}

/// Returns when the program is over, or its terminal was closed.
async fn ended(terminal: Terminal) {
    let mut attachment = terminal.attach();
    // Holding on to it would keep a closed terminal alive.
    drop(terminal);
    while attachment.exit_code.is_none() {
        match attachment.events.recv().await {
            Ok(TermEvent::Exited { .. }) | Err(RecvError::Closed) => return,
            Ok(TermEvent::Output { .. }) | Err(RecvError::Lagged(_)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::harness::*;
    use rustycrew_proto::rpc::AgentSetupGet;

    const ACTIONS: [SetupAction; 3] = [
        SetupAction::Install,
        SetupAction::SignIn,
        SetupAction::Update,
    ];

    fn launch(driver: Driver, command: &str) -> Launch {
        Launch {
            driver,
            command: command.into(),
            args: Vec::new(),
            env: BTreeMap::new(),
        }
    }

    #[test]
    fn only_programs_that_are_known_have_commands() {
        for (driver, command, tool) in [
            (Driver::Claude, "claude", Some(Tool::Claude)),
            (Driver::Claude, "/opt/a b/claude", Some(Tool::Claude)),
            (Driver::Codex, "codex.exe", Some(Tool::Codex)),
            (Driver::Acp, "gemini", Some(Tool::Gemini)),
            (Driver::Acp, "claude", None),
            (Driver::Claude, "my-claude", None),
            (Driver::Claude, "npx", None),
            (Driver::Claude, "", None),
            (Driver::Unknown, "claude", None),
        ] {
            assert_eq!(Tool::of(&launch(driver, command)), tool, "{command}");
        }
    }

    #[test]
    fn each_system_has_its_commands() {
        let shown = |tool, action, windows, here, tools: &[&str]| {
            let has = |name: &str| tools.contains(&name);
            let machine = Machine {
                windows,
                has: &has,
                here,
            };
            plan(tool, action, &machine).map(|plan| plan.shown("prog"))
        };
        let all = ["bash", "curl", "powershell", "npm"];
        let install = |tool, windows| shown(tool, SetupAction::Install, windows, true, &all);
        assert_eq!(
            install(Tool::Claude, false).as_deref(),
            Some("curl -fsSL https://claude.ai/install.sh | bash")
        );
        assert_eq!(
            install(Tool::Claude, true).as_deref(),
            Some("irm https://claude.ai/install.ps1 | iex")
        );
        assert!(
            install(Tool::Codex, false)
                .unwrap()
                .ends_with("CODEX_NON_INTERACTIVE=1 sh")
        );
        assert!(install(Tool::Codex, true).unwrap().contains("install.ps1"));
        assert_eq!(
            install(Tool::OpenCode, true).as_deref(),
            Some("npm install -g opencode-ai")
        );
        // Without the tools it needs, a step is not offered.
        for tool in [Tool::Claude, Tool::Codex, Tool::OpenCode, Tool::Gemini] {
            for windows in [false, true] {
                assert_eq!(
                    shown(tool, SetupAction::Install, windows, true, &["curl"]),
                    None
                );
            }
            assert_eq!(shown(tool, SetupAction::Unknown, false, true, &all), None);
        }
        let login = |here| shown(Tool::Codex, SetupAction::SignIn, false, here, &[]);
        assert_eq!(login(true).as_deref(), Some("prog login"));
        assert_eq!(login(false).as_deref(), Some("prog login --device-auth"));
        assert_eq!(
            shown(Tool::Gemini, SetupAction::SignIn, false, true, &all),
            None
        );
        assert_eq!(
            shown(Tool::OpenCode, SetupAction::Update, false, true, &[]).as_deref(),
            Some("prog upgrade")
        );
    }

    #[test]
    fn a_step_is_offered_only_when_it_makes_sense() {
        let hint = String::new;
        let offered = |command: &str, status: AgentStatus| {
            let entry = Entry {
                launch: launch(Driver::Claude, command),
                status,
                path: "/nonexistent".into(),
                here: true,
            };
            ACTIONS.map(|action| entry.step(action).is_some())
        };
        // Nothing is found in that folder, so nothing can run.
        for status in [
            AgentStatus::Ready,
            AgentStatus::Missing { hint: hint() },
            AgentStatus::SignedOut { hint: hint() },
        ] {
            assert_eq!(offered("claude", status), [false; 3]);
        }
    }

    #[test]
    fn a_sign_in_gets_the_account_and_no_secret() {
        let mut launch = launch(Driver::Claude, "claude");
        for name in [
            "CLAUDE_CONFIG_DIR",
            "HOME",
            "ANTHROPIC_API_KEY",
            "CODEX_HOME",
        ] {
            launch.env.insert(name.into(), "x".into());
        }
        let entry = Entry {
            launch,
            status: AgentStatus::Ready,
            path: OsString::new(),
            here: true,
        };
        let names: Vec<_> = entry.account().into_keys().collect();
        assert_eq!(names, ["CLAUDE_CONFIG_DIR", "HOME"]);
    }

    /// A program called `claude` that is not it: it writes down how it was started.
    #[cfg(unix)]
    fn stand_in(world: &World, script: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let bin = world.dir.path().join("bin dir");
        std::fs::create_dir_all(&bin).unwrap();
        let file = bin.join("claude");
        std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
        file.to_str().unwrap().to_owned()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_second_account_signs_in_to_its_own_folder_in_a_terminal() {
        let world = World::new().await;
        let folder = world.dir.path().join("account $(touch hacked) 'é'");
        let out = world.dir.path().join("out");
        let script = format!(
            "case \"$1\" in auth) printf '%s|%s|%s' \"$*\" \"$CLAUDE_CONFIG_DIR\" \"$API_KEY\" > '{}'; read line; exit 4;; esac; echo no; exit 1",
            out.display()
        );
        let command = stand_in(&world, &script);
        let mut settings = world.app.store.settings().await.unwrap();
        settings.agents.insert(
            "work".into(),
            AgentSettings {
                driver: Some(Driver::Claude),
                command: command.clone(),
                env: [
                    ("CLAUDE_CONFIG_DIR".into(), folder.to_str().unwrap().into()),
                    ("API_KEY".into(), "s3cret".into()),
                ]
                .into(),
                ..AgentSettings::default()
            },
        );
        world.save(settings).await.unwrap();
        assert!(folder.is_dir(), "the account has its folder from the start");
        // The stand-in is no agent: its state is an error, for which signing in may help.
        world.app.catalog.refresh(&world.app).await;
        let agent = AgentId::new("work");
        let get = || {
            world.call(AgentSetupGet {
                agent: agent.clone(),
            })
        };
        let setup = get().await.unwrap();
        assert_eq!(setup.folder.as_deref(), folder.to_str());
        assert_eq!(setup.step(SetupAction::Install), None);
        let shown = &setup.step(SetupAction::SignIn).unwrap().command;
        assert_eq!(*shown, format!("{command} auth login"));

        let run = || {
            world.call(AgentSetupRun {
                agent: agent.clone(),
                action: SetupAction::SignIn,
                project_id: world.project.id.clone(),
                cols: 80,
                rows: 24,
            })
        };
        // Two clicks give one terminal.
        let (first, second) = tokio::join!(run(), run());
        let (first, second) = (first.unwrap(), second.unwrap());
        assert_eq!(first.id, second.id);
        world
            .eventually("it was started", async || {
                std::fs::read_to_string(&out).is_ok_and(|text| text.ends_with('|'))
            })
            .await;
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            format!("auth login|{}|", folder.display())
        );
        world.app.terminals.input(&first.id, "Cg==").unwrap();
        world
            .eventually("it ended", async || {
                let all = world.app.terminals.list();
                all.iter()
                    .any(|one| one.id == first.id && one.exit_code == Some(4))
            })
            .await;
        // Once it is over, it can be done again.
        assert_ne!(run().await.unwrap().id, first.id);
    }

    #[tokio::test]
    async fn what_cannot_be_done_is_refused() {
        let world = World::new().await;
        let run = |agent: &str, action| {
            world.call(AgentSetupRun {
                agent: agent.into(),
                action,
                project_id: world.project.id.clone(),
                cols: 80,
                rows: 24,
            })
        };
        // Turned off, not a program that is known, and not there.
        for action in ACTIONS {
            assert_eq!(
                run("claude", action).await.unwrap_err().code,
                ErrorCode::Conflict
            );
            assert_eq!(
                run("fake", action).await.unwrap_err().code,
                ErrorCode::Conflict
            );
            assert_eq!(
                run("gone", action).await.unwrap_err().code,
                ErrorCode::NotFound
            );
        }
        assert!(world.app.terminals.list().is_empty());
        let gone = AgentSetupGet {
            agent: "gone".into(),
        };
        assert_eq!(
            world.call(gone).await.unwrap_err().code,
            ErrorCode::NotFound
        );
        let setup = world
            .call(AgentSetupGet {
                agent: "fake".into(),
            })
            .await
            .unwrap();
        assert!(setup.steps.is_empty());
    }
}

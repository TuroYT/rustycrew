//! Claude Code, driven through `stream-json` and its control protocol.
//!
//! One long-lived process per session. [`machine`] holds the conversation, this file
//! the process: launching, replacing and ending it.
//!
//! A turn that started always ends with `TurnEnded`, before `Exited` when the process
//! dies. Rows of background tasks may still change between turns.

mod branches;
mod extras;
mod guard;
pub(crate) mod history;
mod machine;
#[cfg(test)]
mod replay;
mod tasks;
mod tools;
mod usage;
mod workflow;
pub use tools::output_file;

pub(crate) use crate::text::one_line;
use crate::{
    process::{Output, Process},
    tooling::ServersFile,
    *,
};
use extras::Browser;
use machine::{Config, Machine};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::{Instant, sleep_until};

/// Starting may include connecting to the user's own MCP servers.
const START_LIMIT: Duration = Duration::from_secs(60);
/// Time to save the conversation before being told to stop.
const EXIT_GRACE: Duration = Duration::from_secs(5);
const TOKEN_VAR: &str = "RUSTYCREW_MCP_TOKEN";

pub fn capabilities() -> Capabilities {
    Capabilities {
        steer: true,
        resume: true,
        fork: true,
        images: true,
        plan: true,
        mcp: true,
        stop_tasks: true,
        modes: PermissionMode::ALL.to_vec(),
        disabled_modes: Vec::new(),
    }
}

pub async fn start(spec: SessionSpec) -> Result<Session, AgentError> {
    let config = Config::new(
        spec.model.clone(),
        spec.effort.clone(),
        spec.tuning.clone(),
        spec.mode,
        spec.plan,
    );
    let (process, servers_file) = launch(&spec, &config, spec.resume.as_deref(), spec.fork)?;
    let mut machine = Machine::new(&spec.cwd, config, spec.resume.is_some());
    if has_settings(&spec.launch.args) {
        machine.ask_settings_at_start();
    }
    machine.expect_browser(Browser::expected(spec.extras, &spec.launch.args).await);
    for obstacle in extras::obstacles(spec.extras, &spec.tools, &spec.launch.args) {
        machine.warn(obstacle);
    }
    for warning in &spec.tools.warnings {
        machine.warn(warning.clone());
    }
    let (commands, inbox) = mpsc::channel(256);
    let (outlet, events) = mpsc::channel(1024);
    let driver = Driver {
        spec,
        process,
        servers_file,
        machine,
        inbox,
        outlet,
        start_deadline: Instant::now() + START_LIMIT,
    };
    tokio::spawn(driver.run());
    Ok(Session { commands, events })
}

struct Driver {
    spec: SessionSpec,
    process: Process,
    /// Until Claude Code has read it.
    servers_file: Option<ServersFile>,
    machine: Machine,
    inbox: mpsc::Receiver<AgentCommand>,
    outlet: mpsc::Sender<AgentEvent>,
    start_deadline: Instant,
}

/// Why a session is over.
enum End {
    /// Nobody holds the session any more.
    Dropped,
    Requested,
    Failed(String),
}

impl Driver {
    async fn run(mut self) {
        self.machine.connect();
        let error = match self.drive().await {
            // Dropping the process kills it.
            End::Dropped => return,
            End::Requested => None,
            End::Failed(error) => Some(error),
        };
        self.servers_file = None;
        self.process.shutdown(EXIT_GRACE).await;
        self.machine.end(error);
        self.flush().await;
    }

    async fn drive(&mut self) -> End {
        loop {
            if self.machine.is_initialized() {
                self.servers_file = None;
            }
            if !self.flush().await {
                return End::Dropped;
            }
            if self.machine.is_refused() {
                return End::Failed("Claude Code could not start".to_owned());
            }
            if self.machine.wants_restart() {
                if let Err(error) = self.restart().await {
                    return End::Failed(error.to_string());
                }
                continue;
            }
            tokio::select! {
                command = self.inbox.recv() => match command {
                    None => return End::Dropped,
                    Some(command) => {
                        let last = matches!(command, AgentCommand::Shutdown);
                        self.machine.command(command);
                        if last {
                            self.flush().await;
                            return End::Requested;
                        }
                    }
                },
                output = self.process.next() => match output {
                    Output::Line(line) => self.machine.frame(&line),
                    Output::Exited(exit) => return End::Failed(exit.describe()),
                },
                () = sleep_until(self.start_deadline), if !self.machine.is_initialized() => {
                    let limit = START_LIMIT.as_secs();
                    return End::Failed(format!(
                        "{} did not start within {limit} seconds. Is it Claude Code?",
                        self.spec.launch.command
                    ));
                }
            }
        }
    }

    /// Continues the conversation in a new process with the current settings.
    async fn restart(&mut self) -> Result<(), AgentError> {
        self.process.shutdown(EXIT_GRACE).await;
        let config = self.machine.config();
        (self.process, self.servers_file) = match self.machine.native_id() {
            Some(id) => launch(&self.spec, config, Some(id), false),
            None => launch(
                &self.spec,
                config,
                self.spec.resume.as_deref(),
                self.spec.fork,
            ),
        }?;
        self.start_deadline = Instant::now() + START_LIMIT;
        self.machine.connect();
        Ok(())
    }

    /// Returns whether somebody still listens.
    async fn flush(&mut self) -> bool {
        let effects = self.machine.take();
        let outbox = self.process.outbox();
        for frame in effects.frames {
            // Fails once the process ended, which `next` reports.
            let _ = outbox.send(frame.to_string());
        }
        for event in effects.events {
            if self.outlet.send(event).await.is_err() {
                return false;
            }
        }
        true
    }
}

fn launch(
    spec: &SessionSpec,
    config: &Config,
    resume: Option<&str>,
    fork: bool,
) -> Result<(Process, Option<ServersFile>), AgentError> {
    let mut launch = spec.launch.clone();
    // Task lists are off by default outside Claude Code's own interface.
    launch
        .env
        .entry("CLAUDE_CODE_ENABLE_TODO_TOOLS".to_owned())
        .or_insert_with(|| "1".to_owned());
    if let Some(mcp) = &spec.mcp {
        launch.env.insert(TOKEN_VAR.to_owned(), mcp.bearer.clone());
    }
    // Windows has no such user: an administrator is not refused.
    #[cfg(windows)]
    let root = false;
    #[cfg(unix)]
    let root = rustix::process::geteuid().is_root();
    #[cfg(windows)]
    name_git_bash(&mut launch);
    let mut args = arguments(config, resume, fork, root);
    let (servers, servers_file) = servers(&spec.tools, spec.mcp.as_ref())?;
    args.extend(servers);
    if servers_file.is_some() {
        launch.env.extend([ServersFile::variable()]);
    }
    let mut settings = config.settings();
    extras::apply(spec.extras, &mut launch, &mut args, &mut settings);
    extras::leave_out(&spec.tools, &mut launch, &mut settings);
    if !settings.is_empty() && !has_settings(&spec.launch.args) {
        args.extend(["--settings".to_owned(), Value::Object(settings).to_string()]);
    }
    Ok((Process::spawn(&launch, &args, &spec.cwd)?, servers_file))
}

/// The arguments that name the MCP servers. Those of the settings hold keys and go into a file.
fn servers(
    tools: &Tooling,
    mcp: Option<&McpEndpoint>,
) -> Result<(Vec<String>, Option<ServersFile>), AgentError> {
    let mut servers = tools.claude_servers();
    let in_file = !servers.is_empty();
    if let Some(mcp) = mcp {
        // Other users can read command lines: the token itself stays in the environment.
        let own = json!({
            "type": "http",
            "url": mcp.url,
            "headers": { "Authorization": format!("Bearer ${{{TOKEN_VAR}}}") },
        });
        servers.insert("rustycrew".to_owned(), own);
    }
    if servers.is_empty() {
        return Ok((Vec::new(), None));
    }
    let config = json!({ "mcpServers": servers });
    let option = |value: String| vec!["--mcp-config".to_owned(), value];
    if !in_file {
        return Ok((option(config.to_string()), None));
    }
    let file = ServersFile::write(&config).map_err(|error| {
        AgentError::Protocol(format!(
            "The file with the MCP servers could not be written: {error}"
        ))
    })?;
    Ok((option(file.path.to_string_lossy().into_owned()), Some(file)))
}

/// Claude Code runs its commands in Git Bash, which it only looks for in the usual place.
#[cfg(windows)]
fn name_git_bash(launch: &mut Launch) {
    const NAME: &str = "CLAUDE_CODE_GIT_BASH_PATH";
    let is_named = std::env::var_os(NAME).is_some()
        || launch.env.keys().any(|key| key.eq_ignore_ascii_case(NAME));
    if !is_named && let Some(bash) = rustycrew_platform::program::git_bash() {
        let bash = bash.to_string_lossy().into_owned();
        launch.env.insert(NAME.into(), bash);
    }
}

/// Claude Code only takes one `--settings`, and the user's own comes first.
fn has_settings(args: &[String]) -> bool {
    args.iter()
        .any(|arg| arg == "--settings" || arg.starts_with("--settings="))
}

fn arguments(config: &Config, resume: Option<&str>, fork: bool, root: bool) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--permission-prompt-tool",
        "stdio",
        "--permission-mode",
        config.native_mode(),
    ]
    .map(str::to_owned)
    .into();
    // Allows switching to full access later without a new process. Claude Code refuses
    // it for root, where it must not prevent the other modes from starting.
    if !root || config.mode == PermissionMode::FullAccess {
        args.push("--allow-dangerously-skip-permissions".to_owned());
    }
    let mut option = |name: &str, value: &str| args.extend([name.to_owned(), value.to_owned()]);
    if let Some(model) = &config.model {
        option("--model", model);
    }
    if let Some(effort) = &config.effort {
        option("--effort", effort);
    }
    if let Some(id) = resume {
        option("--resume", id);
        if fork {
            args.push("--fork-session".to_owned());
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(mode: PermissionMode, plan: bool) -> Config {
        let tuning = Tuning::default();
        Config::new(
            Some("default".into()),
            Some("low".into()),
            tuning,
            mode,
            plan,
        )
    }

    #[test]
    fn arguments_follow_the_configuration() {
        let supervised = config(PermissionMode::Supervised, false);
        let text = arguments(&supervised, Some("id"), true, false).join(" ");
        assert!(text.contains("--permission-mode default --allow-dangerously"));
        assert!(text.contains("--effort low"));
        assert!(text.ends_with("--resume id --fork-session"));
        assert!(!text.contains("--model"), "default is not a model");
    }

    #[test]
    fn servers_of_the_settings_go_into_a_file_beside_the_own_one() {
        let mcp = McpEndpoint {
            url: "http://127.0.0.1:1/mcp".into(),
            bearer: "s3cret".into(),
        };
        let none = Tooling::default();
        let (args, file) = servers(&none, None).unwrap();
        assert!(args.is_empty() && file.is_none());

        // Nothing to hide, so nothing is written.
        let (args, file) = servers(&none, Some(&mcp)).unwrap();
        assert!(file.is_none());
        assert_eq!(args[0], "--mcp-config");
        assert!(args[1].contains("Bearer ${RUSTYCREW_MCP_TOKEN}") && !args[1].contains("s3cret"));

        let tools = Tooling {
            servers: vec![ServerSpec {
                name: "docs".into(),
                how: Reach::Http {
                    url: "https://x/?k=s3cret".into(),
                    headers: Default::default(),
                },
            }],
            ..Tooling::default()
        };
        for (mcp, count) in [(Some(&mcp), 2), (None, 1)] {
            let (args, file) = servers(&tools, mcp).unwrap();
            let file = file.unwrap();
            assert_eq!(args, ["--mcp-config", file.path.to_str().unwrap()]);
            let sent = std::fs::read_to_string(&file.path).unwrap();
            let sent: Value = serde_json::from_str(&sent).unwrap();
            assert_eq!(sent["mcpServers"].as_object().unwrap().len(), count);
            assert_eq!(sent["mcpServers"]["docs"]["url"], "https://x/?k=s3cret");
        }
    }

    #[test]
    fn the_settings_of_the_user_are_recognised() {
        let has =
            |args: &[&str]| has_settings(&args.iter().map(|a| (*a).into()).collect::<Vec<_>>());
        assert!(!has(&[]));
        assert!(!has(&["--settings-x", "settings"]));
        assert!(has(&["--verbose", "--settings", "f.json"]));
        assert!(has(&["--settings=f.json"]));
    }

    #[test]
    fn root_only_gets_full_access_on_request() {
        let flag = "--allow-dangerously-skip-permissions".to_owned();
        for (mode, plan, root, expected) in [
            (PermissionMode::Supervised, false, true, false),
            (PermissionMode::FullAccess, false, true, true),
            (PermissionMode::Auto, true, false, true),
        ] {
            let args = arguments(&config(mode, plan), None, true, root);
            assert_eq!(args.contains(&flag), expected);
            assert_eq!(args.contains(&"plan".to_owned()), plan);
            assert!(!args.contains(&"--fork-session".to_owned()));
        }
    }
}

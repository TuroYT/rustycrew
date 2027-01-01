//! Claude Code, driven through `stream-json` and its control protocol.
//!
//! One long-lived process per session. [`machine`] holds the conversation, this file
//! the process: launching, replacing and ending it.
//!
//! A turn that started always ends with `TurnEnded`, before `Exited` when the process
//! dies. Rows of background tasks may still change between turns.

mod branches;
mod extras;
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
    *,
};
use extras::Browser;
use machine::{Config, Machine};
use serde_json::{Map, Value, json};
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
    let process = launch(&spec, &config, spec.resume.as_deref(), spec.fork)?;
    let mut machine = Machine::new(&spec.cwd, config, spec.resume.is_some());
    if has_settings(&spec.launch.args) {
        machine.ask_settings_at_start();
    }
    machine.expect_browser(Browser::expected(spec.extras, &spec.launch.args).await);
    for obstacle in extras::obstacles(spec.extras, &spec.tools, &spec.launch.args) {
        machine.warn(obstacle);
    }
    let (commands, inbox) = mpsc::channel(256);
    let (outlet, events) = mpsc::channel(1024);
    let driver = Driver {
        spec,
        process,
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
        self.process.shutdown(EXIT_GRACE).await;
        self.machine.end(error);
        self.flush().await;
    }

    async fn drive(&mut self) -> End {
        loop {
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
        self.process = match self.machine.native_id() {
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
) -> Result<Process, AgentError> {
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
    let (servers, values) = spec.tools.claude_servers();
    launch.env.extend(values);
    let mut args = arguments(config, resume, fork, spec.mcp.as_ref(), servers, root);
    let mut settings = config.settings();
    extras::apply(spec.extras, &mut launch, &mut args, &mut settings);
    extras::leave_out(&spec.tools, &mut launch, &mut settings);
    if !settings.is_empty() && !has_settings(&spec.launch.args) {
        args.extend(["--settings".to_owned(), Value::Object(settings).to_string()]);
    }
    Process::spawn(&launch, &args, &spec.cwd)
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

fn arguments(
    config: &Config,
    resume: Option<&str>,
    fork: bool,
    mcp: Option<&McpEndpoint>,
    mut servers: Map<String, Value>,
    root: bool,
) -> Vec<String> {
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
    if let Some(mcp) = mcp {
        // Other users can read command lines: the token itself stays in the environment.
        let own = json!({
            "type": "http",
            "url": mcp.url,
            "headers": { "Authorization": format!("Bearer ${{{TOKEN_VAR}}}") },
        });
        servers.insert("rustycrew".to_owned(), own);
    }
    if !servers.is_empty() {
        let config = json!({ "mcpServers": servers });
        option("--mcp-config", &config.to_string());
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
        let mcp = McpEndpoint {
            url: "http://127.0.0.1:1/mcp".into(),
            bearer: "secret".into(),
        };
        let supervised = config(PermissionMode::Supervised, false);
        let args = arguments(&supervised, Some("id"), true, Some(&mcp), Map::new(), false);
        let text = args.join(" ");
        assert!(text.contains("--permission-mode default --allow-dangerously"));
        assert!(text.contains("--effort low"));
        assert!(text.ends_with("--resume id --fork-session"));
        assert!(text.contains("Bearer ${RUSTYCREW_MCP_TOKEN}"));
        assert!(!text.contains("secret"), "tokens stay out of command lines");
        assert!(!text.contains("--model"), "default is not a model");
        assert!(
            arguments(&supervised, None, false, None, Map::new(), false)
                .iter()
                .all(|arg| arg != "--mcp-config")
        );
    }

    #[test]
    fn servers_of_the_settings_stand_beside_the_own_one() {
        let mcp = McpEndpoint {
            url: "http://127.0.0.1:1/mcp".into(),
            bearer: "secret".into(),
        };
        let mut servers = Map::new();
        servers.insert("docs".into(), json!({ "type": "stdio" }));
        for (mcp, count) in [(Some(&mcp), 2), (None, 1)] {
            let config = config(PermissionMode::Supervised, false);
            let args = arguments(&config, None, false, mcp, servers.clone(), false);
            let at = args.iter().position(|arg| arg == "--mcp-config").unwrap();
            let sent: Value = serde_json::from_str(&args[at + 1]).unwrap();
            assert_eq!(sent["mcpServers"].as_object().unwrap().len(), count);
            assert_eq!(sent["mcpServers"]["docs"]["type"], "stdio");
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
            let args = arguments(&config(mode, plan), None, true, None, Map::new(), root);
            assert_eq!(args.contains(&flag), expected);
            assert_eq!(args.contains(&"plan".to_owned()), plan);
            assert!(!args.contains(&"--fork-session".to_owned()));
        }
    }
}

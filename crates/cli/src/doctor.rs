//! `rustycrew doctor`: what RustyCrew needs, and what is wrong with it.

use crate::{HomeArgs, client::Client};
use rustycrew_platform::program;
use rustycrew_proto::{AgentInfo, AgentStatus, GhTool, Settings, rpc::AgentsRefresh};
use rustycrew_server::{
    Config,
    assets::Assets,
    catalog,
    config::{DEFAULT_PORT, HomeLock},
};
use rustycrew_store::Store;
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
};
use tokio::net::TcpListener;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    Good,
    /// Something optional is missing.
    Note,
    /// RustyCrew cannot work like this.
    Bad,
}

#[derive(Debug, PartialEq, Eq)]
struct Finding {
    level: Level,
    subject: String,
    detail: String,
}

fn finding(level: Level, subject: &str, detail: impl Into<String>) -> Finding {
    Finding {
        level,
        subject: subject.into(),
        detail: detail.into(),
    }
}

pub async fn run(args: HomeArgs) -> anyhow::Result<ExitCode> {
    let home = args.resolve()?;
    println!("Data folder {}\n", home.display());
    let client = Client::connect(&home).await?;
    let mut findings = vec![check_web().await];
    let agents = match &client {
        Some(client) => {
            findings.push(finding(
                Level::Good,
                "Server",
                format!("running at {}", client.running.url),
            ));
            findings.push(finding(Level::Good, "Database", "in use by the server"));
            client.call(AgentsRefresh {}).await?
        }
        None => {
            findings.push(check_port().await);
            let (database, settings) = check_database(&home).await;
            findings.push(database);
            catalog::check(&settings).await
        }
    };
    let tools = rustycrew_git::tools().await;
    findings.push(check_git(tools.git));
    findings.push(check_gh(tools.gh));
    if cfg!(windows) {
        findings.push(check_git_bash(program::git_bash()));
    }
    findings.extend(agents.iter().map(check_agent));
    if !agents
        .iter()
        .any(|agent| agent.status == AgentStatus::Ready)
    {
        findings.push(finding(
            Level::Bad,
            "Agents",
            "none is ready: install and sign in to at least one",
        ));
    }

    let width = findings.iter().map(|f| f.subject.chars().count()).max();
    let width = width.unwrap_or(0);
    for Finding {
        level,
        subject,
        detail,
    } in &findings
    {
        let mark = match level {
            Level::Good => "ok  ",
            Level::Note => "note",
            Level::Bad => "BAD ",
        };
        println!("{mark}  {subject:width$}  {detail}");
    }
    let healthy = findings.iter().all(|finding| finding.level != Level::Bad);
    Ok(if healthy {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

async fn check_web() -> Finding {
    if Assets::default().is_built().await {
        finding(Level::Good, "Web client", "included")
    } else {
        finding(
            Level::Bad,
            "Web client",
            "missing: run `trunk build --release` in crates/web, then build the server again",
        )
    }
}

async fn check_port() -> Finding {
    let address = SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT));
    match TcpListener::bind(address).await {
        Ok(_) => finding(Level::Good, "Port", format!("{DEFAULT_PORT} is free")),
        Err(error) => finding(
            Level::Note,
            "Port",
            format!("{DEFAULT_PORT} cannot be used ({error}), start with --port"),
        ),
    }
}

async fn check_database(home: &Path) -> (Finding, Settings) {
    match read_settings(home).await {
        Ok(Some(settings)) => (finding(Level::Good, "Database", "readable"), settings),
        Ok(None) => (
            finding(Level::Good, "Database", "created at the first start"),
            Settings::default(),
        ),
        Err(error) => (
            finding(Level::Bad, "Database", format!("{error:#}")),
            Settings::default(),
        ),
    }
}

async fn read_settings(home: &Path) -> anyhow::Result<Option<Settings>> {
    let database = Config::new(home.to_owned(), ([127, 0, 0, 1], 0).into()).database();
    if !database.exists() {
        return Ok(None);
    }
    let _lock = HomeLock::acquire(home)?;
    Ok(Some(Store::open(&database)?.settings().await?))
}

fn check_agent(agent: &AgentInfo) -> Finding {
    let (level, detail) = match &agent.status {
        AgentStatus::Ready => (
            Level::Good,
            agent.version.clone().unwrap_or_else(|| "ready".into()),
        ),
        AgentStatus::Checking => (Level::Note, "did not answer in time".into()),
        AgentStatus::Missing { hint } => (Level::Note, format!("not installed. {hint}")),
        AgentStatus::SignedOut { hint } => (Level::Note, format!("signed out. {hint}")),
        AgentStatus::Error { message } => (Level::Note, message.clone()),
        AgentStatus::Disabled => (Level::Note, "turned off in the settings".into()),
        AgentStatus::Unknown => (Level::Note, "in a state this version does not know".into()),
    };
    finding(level, &agent.name, detail.trim())
}

fn check_git(found: Option<String>) -> Finding {
    match found {
        Some(version) => finding(Level::Good, "git", version),
        None => finding(
            Level::Bad,
            "git",
            "not found: install it from https://git-scm.com",
        ),
    }
}

fn check_git_bash(found: Option<PathBuf>) -> Finding {
    match found {
        Some(path) => finding(Level::Good, "Git Bash", path.display().to_string()),
        None => finding(
            Level::Note,
            "Git Bash",
            "not found: Claude Code runs its commands in it. It comes with Git for Windows, \
             see https://git-scm.com. If it is elsewhere, name bash.exe in \
             CLAUDE_CODE_GIT_BASH_PATH",
        ),
    }
}

fn check_gh(found: Option<GhTool>) -> Finding {
    match found {
        None => finding(
            Level::Note,
            "gh",
            "not found: needed only to open pull requests, see https://cli.github.com",
        ),
        Some(gh) if gh.signed_in == Some(true) => {
            finding(Level::Good, "gh", format!("{}, signed in", gh.version))
        }
        Some(_) => finding(Level::Note, "gh", "signed out: run `gh auth login`"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_broken_database_is_reported_and_a_missing_one_is_fine() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(check_database(home.path()).await.0.level, Level::Good);
        std::fs::write(
            home.path().join("rustycrew.sqlite"),
            "not a database, really",
        )
        .unwrap();
        assert_eq!(check_database(home.path()).await.0.level, Level::Bad);
    }
}

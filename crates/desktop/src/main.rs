//! RustyCrew in a window of its own: the same web client as in a browser, with a server
//! that starts and stops with it, or with the one already running.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod backend;
#[cfg(target_os = "linux")]
mod drop;
#[cfg(unix)]
mod environment;
mod folder;
mod instance;
mod leave;
mod links;
mod local;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod menu;
mod message;
#[cfg(target_os = "linux")]
mod shortcut;
mod site;
mod view;
mod window;

use anyhow::Context;
use clap::Parser;
use folder::Folder;
use rustycrew_server::Config;
use std::{path::PathBuf, process::ExitCode};
use tracing_appender::{
    non_blocking::WorkerGuard,
    rolling::{Builder, Rotation},
};
use tracing_subscriber::EnvFilter;

const PROGRAM: &str = "rustycrew-desktop";
/// The name of the `.desktop` file and of the icon, which desktops look up by the window.
#[cfg(target_os = "linux")]
const APP_ID: &str = "io.github.turoyt.RustyCrew";
const LOG_DAYS: usize = 7;

/// RustyCrew in a window of its own.
#[derive(Debug, Parser)]
#[command(name = PROGRAM, version)]
struct Args {
    /// Data folder [default: ~/.local/share/rustycrew]
    #[arg(long, env = "RUSTYCREW_HOME", value_name = "FOLDER")]
    home: Option<PathBuf>,
    /// Add RustyCrew to the applications menu of your desktop, then exit
    #[cfg(target_os = "linux")]
    #[arg(long)]
    add_to_menu: bool,
    /// Remove RustyCrew from the applications menu, then exit
    #[cfg(target_os = "linux")]
    #[arg(long, conflicts_with = "add_to_menu")]
    remove_from_menu: bool,
    /// Set by the program itself once it has the environment of a terminal.
    #[cfg(unix)]
    #[arg(long, hide = true)]
    environment_ready: bool,
}

impl Args {
    fn home(&self) -> anyhow::Result<PathBuf> {
        let home = match &self.home {
            Some(home) if !home.as_os_str().is_empty() => home.clone(),
            _ => Config::default_home()
                .context("cannot find your home folder, set one with --home")?,
        };
        std::path::absolute(&home)
            .with_context(|| format!("cannot use the data folder {}", home.display()))
    }
}

fn main() -> ExitCode {
    match run(&Args::parse()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> anyhow::Result<ExitCode> {
    #[cfg(target_os = "linux")]
    if args.add_to_menu || args.remove_from_menu {
        shortcut::change(args.add_to_menu)?;
        return Ok(ExitCode::SUCCESS);
    }
    let folder = Folder::create(&args.home()?)?;
    let Some(instance) = instance::claim(&folder)? else {
        // The window that was already open is in front now.
        return Ok(ExitCode::SUCCESS);
    };
    #[cfg(unix)]
    let instance = if args.environment_ready {
        instance
    } else {
        environment::restart_with_shell_path(instance, &folder)?
    };
    let _log = start_logging(&folder)?;
    app::run(folder, instance)
}

/// To `logs/` in the data folder, where the server on its own writes too.
fn start_logging(folder: &Folder) -> anyhow::Result<WorkerGuard> {
    let logs = folder.logs();
    rustycrew_server::config::create_private_dir(&logs)
        .with_context(|| format!("cannot create {}", logs.display()))?;
    let file = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("desktop")
        .filename_suffix("log")
        .max_log_files(LOG_DAYS)
        .build(&logs)
        .with_context(|| format!("cannot write logs in {}", logs.display()))?;
    let (file, guard) = tracing_appender::non_blocking(file);
    tracing_subscriber::fmt()
        .with_writer(file)
        .with_ansi(false)
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    Ok(guard)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn the_command_line_is_consistent() {
        Args::command().debug_assert();
        assert!(Args::try_parse_from([PROGRAM, "--fly"]).is_err());
    }

    #[test]
    fn the_data_folder_is_absolute() {
        let home = |home: &str| {
            let mut args = Args::try_parse_from([PROGRAM]).unwrap();
            args.home = Some(home.into());
            args.home().unwrap()
        };
        assert!(home("relative").is_absolute());
        assert!(home("").is_absolute());
    }
}

//! The `rustycrew` command.

mod browser;
mod client;
mod connect;
mod devices;
mod doctor;
#[cfg(all(test, not(windows)))]
mod guide;
mod import;
mod pair;
mod serve;
mod service;
mod status;

use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use rustycrew_server::Config;
use std::{path::PathBuf, process::ExitCode};

/// Run a crew of coding agents from any browser.
///
/// Without a command, starts the server and opens the browser.
#[derive(Debug, Parser)]
#[command(name = "rustycrew", version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    serve: serve::ServeArgs,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start the server and open the browser
    Serve(serve::ServeArgs),
    /// Let another device in: prints a link and its QR code
    Pair(pair::PairArgs),
    /// Tell whether the server is running, and where
    Status(status::StatusArgs),
    /// List or remove paired devices
    #[command(subcommand)]
    Devices(devices::DevicesCommand),
    /// Reach this machine from anywhere, through a Connect server of your own
    #[command(subcommand)]
    Connect(connect::ConnectCommand),
    /// Keep the server running in the background
    #[command(subcommand)]
    Service(service::ServiceCommand),
    /// Take over the projects, agents and settings of T3 Code
    #[command(name = "import-t3-code")]
    Import(import::ImportArgs),
    /// Check everything RustyCrew needs on this machine
    Doctor(HomeArgs),
}

const HOME_HELP: &str = if cfg!(windows) {
    r"Data folder [default: %LOCALAPPDATA%\rustycrew]"
} else {
    "Data folder [default: ~/.local/share/rustycrew]"
};

#[derive(Clone, Debug, Args)]
struct HomeArgs {
    #[arg(long, env = "RUSTYCREW_HOME", value_name = "FOLDER", help = HOME_HELP)]
    home: Option<PathBuf>,
}

impl HomeArgs {
    /// Absolute, so that a background service finds the same folder.
    fn resolve(&self) -> anyhow::Result<PathBuf> {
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
    // Before any thread: the worker caps its own memory.
    rustycrew_server::pdf_worker().unwrap_or_else(command)
}

#[tokio::main]
async fn command() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command.unwrap_or(Command::Serve(cli.serve)) {
        Command::Serve(args) => serve::run(args).await,
        Command::Pair(args) => pair::run(args).await,
        Command::Status(args) => status::run(args).await,
        Command::Devices(command) => devices::run(command).await,
        Command::Connect(command) => connect::run(command).await,
        Command::Service(command) => service::run(command).await,
        Command::Import(args) => import::run(args).await,
        Command::Doctor(args) => doctor::run(args).await,
    };
    result.unwrap_or_else(|error| {
        eprintln!("error: {error:#}");
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(line: &str) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(line.split_whitespace())
    }

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn serving_is_the_default_and_takes_the_same_options() {
        assert!(parse("rustycrew").unwrap().command.is_none());
        assert_eq!(parse("rustycrew --port 5000").unwrap().serve.port, 5000);
        let Some(Command::Serve(args)) = parse("rustycrew serve --port 5000 --no-open")
            .unwrap()
            .command
        else {
            panic!("not serve")
        };
        assert!(args.no_open && args.port == 5000);
        assert!(parse("rustycrew --port 99999").is_err());
        assert!(parse("rustycrew serve --host example.com").is_err());
        assert!(parse("rustycrew serve --allow-host https://crew.example").is_err());
        assert!(parse("rustycrew fly").is_err());
        parse("rustycrew devices revoke dev_1 --home /x").unwrap();
        parse("rustycrew connect link connect.example.com --home /x").unwrap();
        assert!(parse("rustycrew connect link").is_err());
        let Some(Command::Import(args)) = parse("rustycrew import-t3-code --folder /x")
            .unwrap()
            .command
        else {
            panic!("not import")
        };
        assert!(!args.yes && args.folder.is_some());
    }

    #[test]
    fn the_data_folder_is_absolute() {
        let home = |home: &str| {
            HomeArgs {
                home: Some(home.into()),
            }
            .resolve()
            .unwrap()
        };
        let absolute = if cfg!(windows) { r"C:\x" } else { "/x" };
        assert_eq!(home(absolute), PathBuf::from(absolute));
        assert!(home("relative").is_absolute());
        assert!(home("").is_absolute());
    }
}

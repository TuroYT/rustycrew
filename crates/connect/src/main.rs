//! The `rustycrew-connect` program.

use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use rustycrew_connect::{
    Config, Server, backup,
    config::{DEFAULT_LISTEN, Options},
};
use rustycrew_platform::stop::Asks;
use std::{
    fs::File,
    io::{self, IsTerminal, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};
use tracing_subscriber::EnvFilter;

/// Reach your RustyCrew machines from anywhere, through a server of your own.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(flatten)]
    data: Data,
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    options: Options,
}

#[derive(Args)]
struct Data {
    /// Folder of the database
    #[arg(
        long,
        global = true,
        env = "RUSTYCREW_CONNECT_DATA",
        value_name = "FOLDER",
        default_value = "/data"
    )]
    data: PathBuf,
}

#[derive(Subcommand)]
enum Command {
    /// Tell whether the server of this computer answers
    Healthcheck {
        #[arg(long, env = "RUSTYCREW_CONNECT_LISTEN", default_value = DEFAULT_LISTEN)]
        listen: SocketAddr,
    },
    /// Print a code with which the owner chooses a new password
    ResetOwner,
    /// Copy the database, also while the server runs
    Backup {
        /// File to write, or - for the standard output
        to: PathBuf,
    },
    /// Put a backup back at the next start. Ends every session
    Restore {
        /// File to read, or - for the standard input
        from: PathBuf,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let data = &cli.data.data;
    let result = match cli.command {
        None => serve(&cli.options, data.clone()),
        Some(Command::Healthcheck { listen }) => healthcheck(listen),
        Some(Command::ResetOwner) => reset_owner(data),
        Some(Command::Backup { to }) => write_backup(data, &to),
        Some(Command::Restore { from }) => read_backup(data, &from),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rustycrew-connect: {error:#}");
            ExitCode::FAILURE
        }
    }
}

#[tokio::main]
async fn serve(options: &Options, data: PathBuf) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_env("RUSTYCREW_LOG").unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(io::stdout().is_terminal())
        .init();
    let config = Config::new(options, data)?;
    let mut asks = Asks::new().context("cannot listen to signals")?;
    let server = Server::bind(config).await?;
    server.run(async move { asks.next().await }).await
}

/// For the container, whose image has no other program to ask with.
fn healthcheck(listen: SocketAddr) -> anyhow::Result<()> {
    const PATIENCE: Duration = Duration::from_secs(3);
    let ip = match listen.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    };
    let address = SocketAddr::new(ip, listen.port());
    let mut stream = TcpStream::connect_timeout(&address, PATIENCE)
        .with_context(|| format!("nothing answers at {address}"))?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
    let mut answer = String::new();
    stream.take(4096).read_to_string(&mut answer)?;
    let status = answer.split(' ').nth(1).unwrap_or_default();
    anyhow::ensure!(status == "200", "the server is not well: status {status}");
    Ok(())
}

fn reset_owner(data: &Path) -> anyhow::Result<()> {
    let code = backup::reset_owner(data)?;
    println!("Reset code: {code}");
    println!("Open /reset at the address of your Connect server and type it there.");
    println!("It works once, within an hour.");
    Ok(())
}

fn write_backup(data: &Path, to: &Path) -> anyhow::Result<()> {
    if to == Path::new("-") {
        return backup::backup(data, &mut io::stdout().lock());
    }
    let mut file = rustycrew_platform::private::create_new(to)
        .with_context(|| format!("cannot create {}", to.display()))?;
    backup::backup(data, &mut file)?;
    file.sync_all().context("cannot write the backup")
}

fn read_backup(data: &Path, from: &Path) -> anyhow::Result<()> {
    if from == Path::new("-") {
        backup::restore(data, &mut io::stdin().lock())?;
    } else {
        let file = File::open(from).with_context(|| format!("cannot open {}", from.display()));
        backup::restore(data, &mut file?)?;
    }
    println!("The backup is ready. Restart Connect to put it in place.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_well_formed() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        let parse = |line: &str| Cli::try_parse_from(line.split(' ')).map(|cli| cli.command);
        assert!(matches!(
            parse("rustycrew-connect reset-owner"),
            Ok(Some(Command::ResetOwner))
        ));
        assert!(matches!(
            parse("rustycrew-connect --data /tmp/a backup -"),
            Ok(Some(Command::Backup { .. }))
        ));
        assert!(parse("rustycrew-connect --url https://a.example").is_ok());
    }
}

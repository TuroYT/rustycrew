//! `rustycrew serve`: runs the server in the foreground.

use crate::{HomeArgs, browser};
use anyhow::Context;
use clap::Args;
use rustycrew_platform::stop::Asks;
use rustycrew_proto::Access;
use rustycrew_server::{
    Config,
    auth::{Auth, normalize_host},
    config::{DEFAULT_PORT, create_private_dir},
    http::Server,
    updates,
};
use std::{
    io::{self, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::ExitCode,
};
use tokio::sync::oneshot;
use tracing_appender::{
    non_blocking::WorkerGuard,
    rolling::{Builder, Rotation},
};
use tracing_subscriber::{EnvFilter, Layer, layer::SubscriberExt, util::SubscriberInitExt};

const LOG_DAYS: usize = 7;

#[derive(Clone, Debug, Args)]
pub struct ServeArgs {
    /// Address to listen on. 0.0.0.0 lets other devices of your network connect
    #[arg(long, env = "RUSTYCREW_HOST", value_name = "ADDRESS", default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
    pub host: IpAddr,
    /// Port to listen on. 0 picks a free one
    #[arg(long, env = "RUSTYCREW_PORT", default_value_t = DEFAULT_PORT)]
    pub port: u16,
    /// Host name to accept besides localhost and addresses, e.g. of a reverse proxy, repeatable
    #[arg(long, env = "RUSTYCREW_ALLOW_HOST", value_name = "NAME", value_delimiter = ',', value_parser = host_name)]
    pub allow_host: Vec<String>,
    /// Do not open the browser
    #[arg(long)]
    pub no_open: bool,
    /// Dictate through this server on this computer instead of OpenRouter, for tests
    #[arg(
        long,
        env = "RUSTYCREW_TEST_OPENROUTER",
        hide = true,
        value_name = "PORT"
    )]
    pub test_openrouter: Option<u16>,
    /// Look for new versions on this computer instead of GitHub, for tests
    #[arg(
        long,
        env = "RUSTYCREW_TEST_RELEASES",
        hide = true,
        value_name = "PORT"
    )]
    pub test_releases: Option<u16>,
    #[command(flatten)]
    pub home: HomeArgs,
}

fn host_name(text: &str) -> Result<String, String> {
    normalize_host(text).ok_or_else(|| "expected a host name alone, like crew.example.com".into())
}

pub async fn run(args: ServeArgs) -> anyhow::Result<ExitCode> {
    let home = args.home.resolve()?;
    let mut config = Config::new(home.clone(), SocketAddr::new(args.host, args.port));
    config.allowed_hosts = args.allow_host;
    if let Some(port) = args.test_openrouter {
        config.openrouter = format!("http://127.0.0.1:{port}");
    }
    config.count_history = true;
    config.keep_awake = true;
    config.releases = match args.test_releases {
        Some(port) => format!("http://127.0.0.1:{port}"),
        None => updates::GITHUB.into(),
    };

    let _log = start_logging(&home)?;
    // From here on, so that being asked early is not missed.
    let asks = Asks::new().context("cannot listen to Ctrl+C")?;
    let server = Server::bind(config).await?;
    let address = server.local_addr();
    let url = server.app.config.local_url.clone();
    tracing::info!(%address, version = env!("CARGO_PKG_VERSION"), "server started");
    println!("RustyCrew is running at {url}");
    if !address.ip().is_loopback() {
        warn_about_network(address);
    }

    if args.no_open {
        println!("Run `rustycrew pair` to let a browser in.");
    } else {
        let pairing = Auth::create_pairing(&server.app, &url, Access::Full, None).await?;
        if browser::open(&pairing.url) {
            println!("Opening your browser.");
        } else {
            println!(
                "Open this link within 15 minutes. It works once:\n\n  {}\n",
                pairing.url
            );
        }
    }
    println!("Press Ctrl+C to stop.");

    let (stop, stopped) = oneshot::channel();
    tokio::spawn(watch_signals(asks, stop));
    server
        .run(async {
            let _ = stopped.await;
        })
        .await?;
    tracing::info!("server stopped");
    Ok(ExitCode::SUCCESS)
}

fn warn_about_network(address: SocketAddr) {
    let reach = if address.ip().is_unspecified() {
        "every network this machine is on".to_owned()
    } else {
        format!("the network of {}", address.ip())
    };
    eprintln!(
        "warning: reachable from {reach}. A paired device can run any command as you, and\n\
         plain HTTP can be read on the way. Use it on networks you trust, or behind HTTPS."
    );
}

/// Warnings go to the terminal, everything else to `logs/` in the data folder.
fn start_logging(home: &Path) -> anyhow::Result<WorkerGuard> {
    let folder = log_folder(home);
    create_private_dir(&folder).with_context(|| format!("cannot create {}", folder.display()))?;
    let file = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("rustycrew")
        .filename_suffix("log")
        .max_log_files(LOG_DAYS)
        .build(&folder)
        .with_context(|| format!("cannot write logs in {}", folder.display()))?;
    let (file, guard) = tracing_appender::non_blocking(file);
    let filter =
        |default: &str| EnvFilter::try_from_default_env().unwrap_or_else(|_| default.into());
    let terminal = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(false)
        .with_filter(filter("warn"));
    let file = tracing_subscriber::fmt::layer()
        .with_writer(file)
        .with_ansi(false)
        .with_filter(filter("info"));
    tracing_subscriber::registry()
        .with(terminal)
        .with(file)
        .try_init()?;
    Ok(guard)
}

pub fn log_folder(home: &Path) -> PathBuf {
    home.join("logs")
}

/// The first time stops politely, the second at once.
async fn watch_signals(mut asks: Asks, stop: oneshot::Sender<()>) {
    asks.next().await;
    // The terminal may be the reason, and gone.
    let _ = writeln!(
        io::stderr(),
        "Stopping. Press Ctrl+C again to stop at once."
    );
    let _ = stop.send(());
    asks.next().await;
    std::process::exit(130);
}

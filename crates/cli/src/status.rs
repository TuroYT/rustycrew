//! `rustycrew status`.

use crate::{HomeArgs, client::Client};
use clap::Args;
use rustycrew_proto::rpc::ServerAddresses;
use serde::Serialize;
use std::process::ExitCode;

/// What service managers use for "not running".
const NOT_RUNNING: u8 = 3;

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Print one JSON object
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    home: HomeArgs,
}

#[derive(Serialize)]
struct Status {
    running: bool,
    home: String,
    #[serde(flatten)]
    server: Option<ServerStatus>,
}

#[derive(Serialize)]
struct ServerStatus {
    url: String,
    pid: u32,
    name: String,
    version: String,
    /// Where other devices can reach it.
    addresses: Vec<String>,
}

pub async fn run(args: StatusArgs) -> anyhow::Result<ExitCode> {
    let home = args.home.resolve()?;
    let server = match Client::connect(&home).await? {
        Some(client) => Some(ServerStatus {
            addresses: client.call(ServerAddresses {}).await?,
            url: client.running.url,
            pid: client.running.pid,
            name: client.session.server_name,
            version: client.session.server_version,
        }),
        None => None,
    };
    let status = Status {
        running: server.is_some(),
        home: home.display().to_string(),
        server,
    };
    if args.json {
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        print(&status);
    }
    Ok(if status.running {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(NOT_RUNNING)
    })
}

fn print(status: &Status) {
    let Some(server) = &status.server else {
        println!("Not running (data folder {}).", status.home);
        return;
    };
    println!("Running at {}", server.url);
    for address in server.addresses.iter().filter(|a| **a != server.url) {
        println!("  also at {address}");
    }
    println!("Version {} on {}", server.version, server.name);
    println!("Process {}, data folder {}", server.pid, status.home);
}

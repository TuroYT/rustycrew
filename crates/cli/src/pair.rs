//! `rustycrew pair`: a one-time link for another device.

use crate::{HomeArgs, client::Client};
use clap::Args;
use rustycrew_proto::{
    Access, Pairing,
    rpc::{PairingCreate, ServerAddresses},
};
use std::{io::IsTerminal, process::ExitCode};

/// Light border scanners need around a code, in modules.
const BORDER: usize = 4;

#[derive(Debug, Args)]
pub struct PairArgs {
    /// The device can watch but change nothing
    #[arg(long)]
    read_only: bool,
    /// Address the device will open, e.g. https://crew.example.com
    /// [default: this machine's address on the network]
    #[arg(long, value_name = "URL")]
    address: Option<String>,
    #[command(flatten)]
    home: HomeArgs,
}

pub async fn run(args: PairArgs) -> anyhow::Result<ExitCode> {
    let client = Client::expect(&args.home.resolve()?).await?;
    let origin = match args.address {
        Some(address) => address,
        None => reachable(&client).await?,
    };
    let access = if args.read_only {
        Access::ReadOnly
    } else {
        Access::Full
    };
    let pairing = client.call(PairingCreate { origin, access }).await?;
    print(&pairing, access);
    Ok(ExitCode::SUCCESS)
}

async fn reachable(client: &Client) -> anyhow::Result<String> {
    let addresses = client.call(ServerAddresses {}).await?;
    Ok(addresses
        .into_iter()
        .find(|address| !is_local(address))
        .unwrap_or_else(|| client.running.url.clone()))
}

fn is_local(url: &str) -> bool {
    let host = url.split("://").nth(1).unwrap_or(url);
    ["127.", "localhost", "[::1]"]
        .iter()
        .any(|name| host.starts_with(name))
}

fn print(pairing: &Pairing, access: Access) {
    if std::io::stdout().is_terminal() {
        println!("\n{}", qr_lines(&pairing.qr));
    }
    println!("{}\n", pairing.url);
    println!("Code: {}", pairing.code);
    let allowed = match access {
        Access::Full => "The device will have full access: it can run any command as you.",
        Access::ReadOnly => "The device will only be able to watch.",
    };
    println!("Works once, within 15 minutes. {allowed}");
    if is_local(&pairing.url) {
        println!(
            "\nThis link only works on this machine. To let another device in, start the server\n\
             with `rustycrew serve --host 0.0.0.0`, or pass --address if it is behind a proxy."
        );
    }
}

/// Two rows of modules per line. Colours are explicit, since a code printed light on
/// dark is unreadable to many scanners.
pub fn qr_lines(modules: &[Vec<bool>]) -> String {
    let side = modules.len() + 2 * BORDER;
    let dark = |x: usize, y: usize| {
        let at = |i: usize| i.checked_sub(BORDER);
        at(y)
            .and_then(|y| modules.get(y))
            .zip(at(x))
            .and_then(|(row, x)| row.get(x).copied())
            .unwrap_or(false)
    };
    (0..side)
        .step_by(2)
        .map(|y| {
            let row: String = (0..side)
                .map(|x| match (dark(x, y), dark(x, y + 1)) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                })
                .collect();
            format!("\x1b[30;107m{row}\x1b[0m\n")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses_are_told_apart() {
        for local in [
            "http://127.0.0.1:4577",
            "http://localhost:1",
            "http://[::1]:4577",
        ] {
            assert!(is_local(local), "{local}");
        }
        for remote in ["http://192.168.1.4:4577", "https://crew.example.com", ""] {
            assert!(!is_local(remote), "{remote}");
        }
    }

    #[test]
    fn codes_are_drawn_two_rows_at_a_time_with_a_border() {
        let text = qr_lines(&[
            vec![true, false, true],
            vec![true, true, false],
            vec![false, false, true],
        ]);
        let rows: Vec<&str> = text
            .lines()
            .map(|line| {
                line.trim_start_matches("\x1b[30;107m")
                    .trim_end_matches("\x1b[0m")
            })
            .collect();
        assert_eq!(rows.len(), 6);
        assert!(rows.iter().all(|row| row.chars().count() == 11));
        assert_eq!(rows[2], "    █▄▀    ");
        assert_eq!(rows[3], "      ▀    ");
        assert!(rows[0].trim().is_empty() && rows[5].trim().is_empty());
    }
}

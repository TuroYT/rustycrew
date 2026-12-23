//! `rustycrew devices`: works with the server, or on its database when it is stopped.

use crate::{HomeArgs, client::Client};
use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use rustycrew_proto::{
    Access, Device, DeviceId, Millis,
    rpc::{DeviceRevoke, DevicesList},
};
use rustycrew_server::{Config, config::HomeLock};
use rustycrew_store::Store;
use std::{path::Path, process::ExitCode, time::SystemTime};

#[derive(Debug, Subcommand)]
pub enum DevicesCommand {
    /// Show every paired device
    List(HomeArgs),
    /// Cut a device off at once
    Revoke(RevokeArgs),
}

#[derive(Debug, Args)]
pub struct RevokeArgs {
    /// Id shown by `rustycrew devices list`, or its last characters
    id: String,
    #[command(flatten)]
    home: HomeArgs,
}

pub async fn run(command: DevicesCommand) -> anyhow::Result<ExitCode> {
    match command {
        DevicesCommand::List(home) => {
            let devices = Devices::open(&home.resolve()?).await?.list().await?;
            print!("{}", table(&devices, now()));
        }
        DevicesCommand::Revoke(args) => {
            let access = Devices::open(&args.home.resolve()?).await?;
            let devices = access.list().await?;
            let device = find(&devices, &args.id)?;
            access.revoke(&device.id).await?;
            println!("{} can no longer connect.", device.name);
        }
    }
    Ok(ExitCode::SUCCESS)
}

enum Devices {
    Running(Client),
    Stopped {
        store: Store,
        /// Keeps a server from starting meanwhile.
        _lock: HomeLock,
    },
}

impl Devices {
    async fn open(home: &Path) -> anyhow::Result<Self> {
        if let Some(client) = Client::connect(home).await? {
            return Ok(Self::Running(client));
        }
        let database = Config::new(home.to_owned(), ([127, 0, 0, 1], 0).into()).database();
        if !database.exists() {
            bail!("there is no RustyCrew data in {}", home.display());
        }
        let _lock = HomeLock::acquire(home)?;
        let store = Store::open(&database).context("cannot open the database")?;
        Ok(Self::Stopped { store, _lock })
    }

    async fn list(&self) -> anyhow::Result<Vec<Device>> {
        match self {
            Self::Running(client) => client.call(DevicesList {}).await,
            Self::Stopped { store, .. } => Ok(store.devices().await?),
        }
    }

    async fn revoke(&self, id: &DeviceId) -> anyhow::Result<()> {
        match self {
            Self::Running(client) => client.call(DeviceRevoke { id: id.clone() }).await,
            Self::Stopped { store, .. } => Ok(store.device_delete(id).await?),
        }
    }
}

/// Ids start with a time, so their ends tell them apart.
fn find<'a>(devices: &'a [Device], id: &str) -> anyhow::Result<&'a Device> {
    let id = id.trim();
    if id.is_empty() {
        bail!("give the id of a device");
    }
    if let Some(device) = devices.iter().find(|device| device.id.as_str() == id) {
        return Ok(device);
    }
    let mut matching = devices.iter().filter(|d| d.id.as_str().ends_with(id));
    match (matching.next(), matching.next()) {
        (Some(device), None) => Ok(device),
        (None, _) => bail!("no device has the id {id}, see `rustycrew devices list`"),
        _ => bail!("several device ids end with {id}, give more characters"),
    }
}

fn now() -> Millis {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as Millis)
}

fn table(devices: &[Device], now: Millis) -> String {
    if devices.is_empty() {
        return "No device is paired.\n".into();
    }
    let width = |of: fn(&Device) -> &str| {
        let lengths = devices.iter().map(|device| of(device).chars().count());
        lengths.max().unwrap_or(0)
    };
    let ids = width(|device| device.id.as_str());
    let names = width(|device| &device.name);
    devices
        .iter()
        .map(|device| {
            let access = match device.access {
                Access::Full => "full access",
                Access::ReadOnly => "read-only",
            };
            let seen = ago(now - device.last_seen_at);
            format!(
                "{:ids$}  {:names$}  {access:11}  last seen {seen}\n",
                device.id.as_str(),
                device.name
            )
        })
        .collect()
}

fn ago(elapsed: Millis) -> String {
    let minutes = elapsed / 60_000;
    match minutes {
        ..1 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        _ => format!("{} d ago", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str) -> Device {
        Device {
            id: id.into(),
            name: name.into(),
            access: Access::Full,
            created_at: 0,
            last_seen_at: 0,
            current: false,
        }
    }

    #[test]
    fn devices_are_found_by_id_or_by_a_unique_end() {
        let devices = [
            device("dev_aa1", "A"),
            device("dev_ba1", "B"),
            device("a1", "C"),
        ];
        let name = |id: &str| find(&devices, id).map(|device| device.name.as_str());
        assert_eq!(name("dev_aa1").unwrap(), "A");
        assert_eq!(name("ba1").unwrap(), "B");
        assert_eq!(name("a1").unwrap(), "C");
        assert!(name("1").unwrap_err().to_string().contains("several"));
        assert!(name("x").unwrap_err().to_string().contains("no device"));
        assert!(name(" ").is_err());
    }

    #[test]
    fn the_table_lines_up_whatever_the_names() {
        assert_eq!(table(&[], 0), "No device is paired.\n");
        let text = table(&[device("a", "é"), device("bbb", "Phone")], 3 * 60 * 60_000);
        let columns: Vec<_> = text
            .lines()
            .map(|line| line.split("full").next().unwrap().chars().count())
            .collect();
        assert_eq!(columns[0], columns[1]);
        assert!(text.contains("last seen 3 h ago"));
    }

    #[test]
    fn elapsed_time_is_rounded_down() {
        let minute = 60_000;
        for (elapsed, text) in [
            (-5, "just now"),
            (minute - 1, "just now"),
            (minute, "1 min ago"),
            (60 * minute - 1, "59 min ago"),
            (60 * minute, "1 h ago"),
            (1440 * minute, "1 d ago"),
        ] {
            assert_eq!(ago(elapsed), text);
        }
    }
}

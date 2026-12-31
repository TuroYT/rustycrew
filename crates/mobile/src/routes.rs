//! The ways to a machine: its own addresses first, then the user's Connect server.

use crate::{
    address::Address,
    connect::Relay,
    error::CoreError,
    machines::Record,
    remote::{Net, Opened, Reached},
};
use rustycrew_i18n::t;
use rustycrew_peer::Goal;
use serde::Serialize;
use std::{fmt, time::Duration};
use tokio::{
    task::JoinSet,
    time::{Instant, sleep},
};

/// How long the machine's own addresses are tried alone.
const HEAD_START: Duration = Duration::from_millis(300);

/// Which way leads to the machine, for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
    LocalNetwork,
    Tailscale,
    /// Another address of the machine itself.
    Direct,
    Connect,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Route {
    pub kind: RouteKind,
    /// Of the machine, or its page at the Connect server.
    pub address: String,
}

/// Where a machine is reached.
#[derive(Clone, Debug)]
pub(crate) enum Place {
    Direct(Address),
    Connect(Relay),
}

impl Place {
    pub fn kind(&self) -> RouteKind {
        match self {
            Self::Connect(_) => RouteKind::Connect,
            Self::Direct(address) if address.is_tailscale() => RouteKind::Tailscale,
            Self::Direct(address) if address.is_local() => RouteKind::LocalNetwork,
            Self::Direct(_) => RouteKind::Direct,
        }
    }

    pub fn route(&self) -> Route {
        let address = match self {
            Self::Direct(address) => address.to_string(),
            Self::Connect(relay) => relay.page(),
        };
        Route {
            kind: self.kind(),
            address,
        }
    }

    /// The machine's own address, when it answered there.
    pub fn direct(&self) -> Option<&Address> {
        match self {
            Self::Direct(address) => Some(address),
            Self::Connect(_) => None,
        }
    }

    /// How the machine is called before it has said its name.
    pub fn machine(&self) -> String {
        match self {
            Self::Direct(address) => address.to_string(),
            Self::Connect(relay) => relay.name.clone(),
        }
    }

    /// What the frames that open a circuit call the machine.
    pub fn target(&self) -> &str {
        match self {
            Self::Direct(_) => "",
            Self::Connect(relay) => &relay.machine,
        }
    }
}

/// The server that answers there, for what the user reads.
impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Direct(address) => address.fmt(f),
            Self::Connect(relay) => f.write_str(&relay.origin),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ways {
    All,
    /// Without Connect.
    Direct,
}

impl Net {
    /// Tries the machine's own addresses at once, and Connect a moment later or as soon as they
    /// have all failed. Keeps the first at which the machine proves its key.
    pub async fn race(&self, machine: &Record, ways: Ways) -> Result<Reached, CoreError> {
        let mut attempts = JoinSet::new();
        for address in machine.routes() {
            let (net, key) = (self.clone(), machine.key);
            attempts
                .spawn(async move { net.reach(&Place::Direct(address), Goal::Connect(key)).await });
        }
        let mut worst = CoreError::Unreachable {
            address: machine.name.clone(),
            reason: t!("no address is known", "aucune adresse connue").into(),
        };
        let mut waits_for_connect = ways == Ways::All;
        let head_start = if attempts.is_empty() {
            Duration::ZERO
        } else {
            HEAD_START
        };
        let mut connect = std::pin::pin!(sleep(head_start));
        loop {
            let attempt = tokio::select! {
                () = &mut connect, if waits_for_connect => {
                    waits_for_connect = false;
                    let (net, machine) = (self.clone(), machine.clone());
                    attempts.spawn(async move { net.reach_through_connect(&machine).await });
                    continue;
                }
                Some(attempt) = attempts.join_next() => attempt,
                else => return Err(worst),
            };
            match attempt {
                Ok(Ok(reached)) => return Ok(reached),
                Ok(Err(error)) if error.weight() >= worst.weight() => worst = error,
                Ok(Err(_)) | Err(_) => {}
            }
            if attempts.is_empty() {
                connect.as_mut().reset(Instant::now());
            }
        }
    }

    /// [`Self::race`], then the proof of this phone.
    pub async fn connect(&self, machine: &Record, ways: Ways) -> Result<Opened, CoreError> {
        let reached = self.race(machine, ways).await?;
        self.enter(reached, machine).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_route_is_named_after_its_address() {
        for (address, kind) in [
            ("192.168.1.4", RouteKind::LocalNetwork),
            ("desk.local", RouteKind::LocalNetwork),
            ("100.101.102.103", RouteKind::Tailscale),
            ("[fd7a:115c:a1e0::1]", RouteKind::Tailscale),
            ("desk.example.ts.net", RouteKind::Tailscale),
            ("desk.example.com", RouteKind::Direct),
            ("203.0.113.1", RouteKind::Direct),
        ] {
            let place = Place::Direct(Address::parse(address).unwrap());
            assert_eq!(place.kind(), kind, "{address}");
        }
    }
}

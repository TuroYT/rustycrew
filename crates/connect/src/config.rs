//! What the environment says: secrets and infrastructure only. The rest is in the settings
//! of the application.

use crate::address::Proxies;
use anyhow::{Context, bail};
use clap::Args;
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};
use url::{Host, Url};

#[derive(Clone, Debug, Args)]
pub struct Options {
    /// Address that people open, for instance https://connect.example.com
    #[arg(long, env = "RUSTYCREW_CONNECT_URL", value_name = "URL")]
    pub url: Option<String>,
    /// Address and port to listen on
    #[arg(
        long,
        env = "RUSTYCREW_CONNECT_LISTEN",
        value_name = "ADDRESS",
        default_value = DEFAULT_LISTEN
    )]
    pub listen: SocketAddr,
    /// Proxies whose word is taken for the address of a visitor, as addresses or networks
    /// with commas between them [default: loopback and private addresses]
    #[arg(long, env = "RUSTYCREW_CONNECT_TRUSTED_PROXIES", value_name = "LIST")]
    pub trusted_proxies: Option<String>,
}

pub const DEFAULT_LISTEN: &str = "0.0.0.0:8080";

/// The options, once checked.
#[derive(Clone, Debug)]
pub struct Config {
    /// As browsers write it in `Origin`.
    pub origin: String,
    pub listen: SocketAddr,
    pub proxies: Proxies,
    pub data: PathBuf,
}

impl Config {
    pub fn new(options: &Options, data: PathBuf) -> anyhow::Result<Self> {
        let proxies = match options.trusted_proxies.as_deref().map(str::trim) {
            None | Some("") => Proxies::default(),
            Some(list) => Proxies::parse(list).context("RUSTYCREW_CONNECT_TRUSTED_PROXIES")?,
        };
        let url = options.url.as_deref().context(
            "RUSTYCREW_CONNECT_URL is missing. Set it to the address that people open, for \
             instance https://connect.example.com",
        )?;
        Ok(Self {
            origin: origin(url).context("RUSTYCREW_CONNECT_URL")?,
            listen: options.listen,
            proxies,
            data,
        })
    }

    pub fn database(&self) -> PathBuf {
        database(&self.data)
    }
}

pub fn database(data: &Path) -> PathBuf {
    data.join("connect.sqlite")
}

/// Browsers keep the session cookie on HTTPS only, and on the computer itself.
fn origin(address: &str) -> anyhow::Result<String> {
    let example = "write it like https://connect.example.com";
    let url = Url::parse(address.trim())
        .map_err(|error| anyhow::anyhow!("\"{address}\" is not an address ({error}): {example}"))?;
    let local = match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => bail!("\"{address}\" has no host name: {example}"),
    };
    match url.scheme() {
        "https" => {}
        "http" if local => {}
        _ => bail!("the address must start with https://: {example}"),
    }
    let bare = url.path() == "/" && url.query().is_none() && url.fragment().is_none();
    if !bare || !url.username().is_empty() || url.password().is_some() {
        bail!("Connect needs a host name of its own, without a path or anything else: {example}");
    }
    Ok(url.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_become_origins() {
        for (address, expected) in [
            ("https://connect.example.com", "https://connect.example.com"),
            (
                " https://Connect.Example.com/ ",
                "https://connect.example.com",
            ),
            (
                "https://connect.example.com:443",
                "https://connect.example.com",
            ),
            ("https://10.0.0.5:8443", "https://10.0.0.5:8443"),
            ("http://localhost:8080", "http://localhost:8080"),
            ("http://[::1]:8080", "http://[::1]:8080"),
        ] {
            assert_eq!(origin(address).unwrap(), expected);
        }
    }

    #[test]
    fn addresses_that_cannot_work_are_refused() {
        for address in [
            "",
            "connect.example.com",
            "http://connect.example.com",
            "ftp://connect.example.com",
            "https://example.com/connect",
            "https://example.com/?a=1",
            "https://user@example.com",
            "data:text/plain,a",
        ] {
            assert!(origin(address).is_err(), "{address}");
        }
    }
}

//! What the environment says: secrets and infrastructure only. The rest is in the settings
//! of the application.

use crate::address::Proxies;
use anyhow::Context;
use clap::Args;
use rustycrew_connect_api::address::origin;
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};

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
            origin: origin(url)
                .map_err(anyhow::Error::msg)
                .context("RUSTYCREW_CONNECT_URL")?,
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

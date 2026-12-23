use std::{net::SocketAddr, path::PathBuf};

#[derive(Clone, Debug)]
pub struct Config {
    /// Data folder.
    pub home: PathBuf,
    pub bind: SocketAddr,
    /// Host names accepted besides loopback names and IP addresses, e.g. behind a reverse proxy.
    pub allowed_hosts: Vec<String>,
    /// Shown to clients. The machine's host name by default.
    pub server_name: String,
    /// Address agents use to reach the MCP endpoint. Filled once the port is bound.
    pub local_url: String,
}

impl Config {
    pub fn database(&self) -> PathBuf {
        self.home.join("rustycrew.sqlite")
    }
    pub fn attachments(&self) -> PathBuf {
        self.home.join("attachments")
    }
    pub fn worktrees(&self) -> PathBuf {
        self.home.join("worktrees")
    }
}

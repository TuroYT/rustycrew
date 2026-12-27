//! The servers that a thread started and that a person may want to see.

use super::Browser;
use crate::{Shared, api::not_found, util::internal};
use rustycrew_platform::ports;
use rustycrew_proto::*;
use std::path::PathBuf;

impl Browser {
    /// Those of its terminals, and programs at work in its folder, which an agent started.
    /// Windows does not tell where a program works: there it is those of the terminals.
    pub async fn servers(
        &self,
        app: &Shared,
        thread: &ThreadId,
    ) -> Result<Vec<DevServer>, RpcError> {
        let thread = app.store.thread(thread).await.map_err(internal)?;
        let thread = thread.ok_or_else(|| not_found("This thread no longer exists."))?;
        let own = app.config.bind.port();
        let (app, id) = (app.clone(), thread.id);
        let folder = thread.workspace.path;
        let found = tokio::task::spawn_blocking(move || {
            // The system names the real folder, without links.
            let folder = std::fs::canonicalize(&folder).unwrap_or_else(|_| folder.into());
            let mut found = ports::listeners();
            found.retain(|one| {
                let is_here = |place: &PathBuf| place.starts_with(&folder);
                one.folder.as_ref().is_some_and(is_here) || app.terminals.hold(&id, one.pid)
            });
            found.retain(|one| one.port != own && one.pid != std::process::id());
            found
        });
        let mut servers: Vec<DevServer> = found
            .await
            .map_err(internal)?
            .into_iter()
            .map(|one| DevServer {
                port: one.port,
                program: one.program,
            })
            .collect();
        servers.dedup_by_key(|one| one.port);
        Ok(servers)
    }
}

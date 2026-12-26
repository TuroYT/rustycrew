//! The link of this machine to a RustyCrew Connect server, by which its devices reach it from
//! anywhere. See `docs/CONNECT.md`.
//!
//! The machine dials out and opens no port. [`adding`] gets it into an account, and [`keep`] holds
//! the socket from then on. What travels on it is what `/peer` carries, encrypted end to end.

mod adding;
pub(crate) mod dial;
mod upkeep;

pub(crate) use adding::start;
pub(crate) use upkeep::keep;

use crate::{
    Config, Shared,
    api::{Reply, conflict},
    auth::Auth,
    config::{connect_token, write_private},
    util::internal,
};
use adding::Pending;
use anyhow::Context;
use rustycrew_connect_api::link::plain;
use rustycrew_proto::{BrowserRule, ConnectLink, ConnectState, ConnectStatus, ConnectUnlinked};
use rustycrew_store::{ConnectAccount, Store};
use std::{
    fs, io,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::watch;

/// Longest text of the server that is shown.
const MAX_SHOWN: usize = 300;

/// Text that the server sent, before it is shown in a terminal or a page.
fn shown(text: &str) -> String {
    plain(text, MAX_SHOWN)
}

pub struct Connect {
    state: Mutex<State>,
    /// The link to keep. Whoever holds the socket follows it.
    link: watch::Sender<Option<Arc<Link>>>,
}

#[derive(Default)]
struct State {
    health: Health,
    request: Option<Pending>,
    browsers: BrowserRule,
}

/// A server that has this machine in its list.
#[derive(Debug, PartialEq, Eq)]
struct Link {
    account: ConnectAccount,
    /// By which the server knows the machine. `None` when its file is lost: the machine then
    /// stays away until it is linked again.
    token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Health {
    state: ConnectState,
    problem: Option<String>,
}

impl Default for Health {
    fn default() -> Self {
        Self {
            state: ConnectState::Connecting,
            problem: None,
        }
    }
}

impl Default for Connect {
    fn default() -> Self {
        Self {
            state: Mutex::default(),
            link: watch::Sender::new(None),
        }
    }
}

impl Connect {
    pub(crate) async fn load(config: &Config, store: &Store) -> anyhow::Result<Self> {
        let connect = Self::default();
        connect.state().browsers = store.connect_browsers().await?;
        let Some(account) = store.connect().await? else {
            return Ok(connect);
        };
        let path = connect_token(&config.home);
        // Only Connect needs this file: without it, everything else goes on.
        let token = match fs::read_to_string(&path) {
            Ok(token) => Some(token.trim().to_owned()),
            Err(error) => {
                tracing::error!(
                    "not connecting to {}: cannot read {}: {error}",
                    account.url,
                    path.display()
                );
                let problem = format!(
                    "{} cannot be read ({error}), and holds what this machine needs to connect. Link the machine again. If the file is there, you can also make it readable and restart RustyCrew.",
                    path.display()
                );
                connect.set_health(ConnectState::Removed, Some(problem));
                None
            }
        };
        connect
            .link
            .send_replace(Some(Arc::new(Link { account, token })));
        Ok(connect)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_health(&self, state: ConnectState, problem: Option<String>) {
        self.state().health = Health { state, problem };
    }

    pub(crate) fn status(&self) -> ConnectStatus {
        let link = self.link.borrow().clone();
        let state = self.state();
        ConnectStatus {
            link: link.map(|link| ConnectLink {
                url: link.account.url.clone(),
                account: link.account.account.clone(),
                state: state.health.state,
                problem: state.health.problem.clone(),
            }),
            request: state.request.as_ref().map(Pending::shown),
            browsers: state.browsers,
        }
    }

    /// What browsers may do that come through Connect.
    pub(crate) fn browsers(&self) -> BrowserRule {
        self.state().browsers
    }

    /// Those that are connected keep what they had, for now.
    pub(crate) fn set_rule(&self, rule: BrowserRule) {
        self.state().browsers = rule;
    }

    /// The page of this machine on the server at `origin`, if it is linked there.
    pub(crate) fn page_at(&self, origin: &str) -> Option<String> {
        let link = self.link.borrow();
        let account = &link.as_ref()?.account;
        (account.url == origin && !account.machine.is_empty())
            .then(|| format!("{origin}/m/{}", account.machine))
    }

    /// Whether another request to `url` makes sense now.
    fn may_start(&self, url: &str) -> Reply<()> {
        let Some(link) = self.link.borrow().clone() else {
            return Ok(());
        };
        let account = &link.account;
        if account.url == url && self.state().health.state == ConnectState::Removed {
            return Ok(());
        }
        Err(conflict(format!(
            "This machine is already linked to {} as {}. Unlink it first, with `rustycrew connect unlink` or in Settings > Sharing & access.",
            account.url, account.account
        )))
    }
}

/// The user said yes and the server noted it: from now on the link is kept.
async fn adopt(app: &Shared, account: ConnectAccount, token: String) -> anyhow::Result<()> {
    write_private(&connect_token(&app.config.home), token.as_bytes())
        .context("cannot write connect.token in the data folder")?;
    app.store.connect_set(Some(account.clone())).await?;
    tracing::info!(url = account.url, account = account.account, "linked");
    app.connect.set_health(ConnectState::Connecting, None);
    let link = Link {
        account,
        token: Some(token),
    };
    app.connect.link.send_replace(Some(Arc::new(link)));
    Ok(())
}

/// Browsers that come through Connect connect again by themselves, and get what `rule` leaves.
pub(crate) async fn set_browsers(app: &Shared, rule: BrowserRule) -> Reply<ConnectStatus> {
    let stored = app.store.connect_browsers_set(rule).await;
    stored.map_err(internal)?;
    app.connect.set_rule(rule);
    Auth::end_connect_browsers(app).await?;
    tracing::info!(?rule, "rule for browsers through Connect changed");
    Ok(app.connect.status())
}

/// Ends the link at once, whether the server can be reached or not.
pub(crate) async fn unlink(app: &Shared) -> Reply<Option<ConnectUnlinked>> {
    let Some(link) = app.connect.link.borrow().clone() else {
        return Ok(None);
    };
    forget(&app.config.home, &app.store)
        .await
        .map_err(internal)?;
    let told = app.connect.state().health.state == ConnectState::Online;
    // Whoever holds the socket now says goodbye and closes it.
    app.connect.link.send_replace(None);
    tracing::info!(url = link.account.url, "unlinked");
    Ok(Some(ConnectUnlinked {
        url: link.account.url.clone(),
        told,
    }))
}

/// Forgets the link of a data folder, also of one that no server uses.
pub async fn forget(home: &Path, store: &Store) -> anyhow::Result<()> {
    store.connect_set(None).await?;
    match fs::remove_file(connect_token(home)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(error).context("cannot remove connect.token from the data folder")
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::harness::World;

    #[tokio::test]
    async fn a_token_that_cannot_be_read_keeps_only_connect_away() {
        let world = World::new().await;
        let account = ConnectAccount {
            url: "https://connect.example.com".into(),
            account: "zoe".into(),
            machine: String::new(),
        };
        let store = &world.app.store;
        store.connect_set(Some(account.clone())).await.unwrap();
        let config = &world.app.config;
        let path = connect_token(&config.home);
        let refused = async || {
            let connect = Connect::load(config, store).await.unwrap();
            let link = connect.status().link.unwrap();
            assert_eq!(link.state, ConnectState::Removed);
            assert!(link.problem.unwrap().contains(&*path.to_string_lossy()));
            connect.may_start(&account.url).unwrap();
        };
        refused().await;
        // Not a file, and not text.
        fs::create_dir(&path).unwrap();
        refused().await;
        fs::remove_dir(&path).unwrap();
        fs::write(&path, [0xff]).unwrap();
        refused().await;

        fs::write(&path, "secret\n").unwrap();
        let connect = Connect::load(config, store).await.unwrap();
        let link = connect.link.borrow().clone().unwrap();
        assert_eq!(link.token.as_deref(), Some("secret"));
        assert_eq!(
            connect.status().link.unwrap().state,
            ConnectState::Connecting
        );
    }
}

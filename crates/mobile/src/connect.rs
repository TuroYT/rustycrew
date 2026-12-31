//! The user's own Connect server: the session of this phone there, the list of machines, and the
//! sockets that reach them. See `docs/CONNECT.md`.
//!
//! Connect is not trusted: which machine answers is decided by its pinned key alone.

use crate::{
    error::CoreError,
    http::{Answer, Site},
    machines::Record,
    remote::{Net, Reached},
    routes::Place,
};
use rustycrew_connect_api::{
    Machine, SignIn,
    address::origin,
    link::{LIST_PATIENCE, MachineList, plain},
};
use rustycrew_i18n::t;
use rustycrew_peer::Goal;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, collections::HashMap, fmt, time::Duration};

const SESSION: &str = "__Host-rustycrew_connect";
/// Of a phone that signed in before. It opens nothing.
const BROWSER: &str = "__Host-rustycrew_browser";
const PATIENCE: Duration = Duration::from_secs(10);
/// Longest name of a machine that is shown.
const MAX_NAME: usize = 64;

/// What the vault keeps. It has no `Debug`: the cookies must not reach a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Account {
    pub origin: String,
    pub name: String,
    /// `None` when signed out.
    session: Option<String>,
    /// The server ended the session, and the user did not ask for it.
    #[serde(default)]
    ended: bool,
    /// Kept after signing out: with it, strangers who try passwords under this name cannot lock
    /// this phone out.
    browser: Option<String>,
    /// What the server calls the machines, by their public keys.
    #[serde(default)]
    ids: BTreeMap<String, String>,
}

impl Account {
    pub fn cookies(&self) -> String {
        let pairs = [(SESSION, &self.session), (BROWSER, &self.browser)];
        let pairs = pairs
            .iter()
            .filter_map(|(name, value)| Some(format!("{name}={}", value.as_ref()?)));
        pairs.collect::<Vec<_>>().join("; ")
    }

    #[cfg(test)]
    pub fn nobody(origin: &str) -> Self {
        Self {
            origin: origin.to_owned(),
            name: String::new(),
            session: None,
            ended: false,
            browser: None,
            ids: BTreeMap::new(),
        }
    }

    #[cfg(test)]
    pub fn with_session(origin: &str, answer: &Answer) -> Self {
        Self {
            session: answer.cookie(SESSION),
            ..Self::nobody(origin)
        }
    }

    fn learn(&mut self, machines: &[Machine]) {
        let mut machines: Vec<_> = machines.iter().filter(|m| !m.key.is_empty()).collect();
        // Should two have one key, the one that is online is the one to call.
        machines.sort_by_key(|machine| machine.online);
        self.ids = machines
            .into_iter()
            .map(|machine| (machine.key.clone(), machine.id.clone()))
            .collect();
    }
}

/// The Connect server of this phone.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ConnectAccount {
    /// Such as `https://connect.example.com`.
    pub address: String,
    pub name: String,
    pub signed_in: bool,
    /// The server ended the session: it expired, or was ended from another device, or the
    /// account was disabled. Signing in says which.
    pub ended: bool,
}

impl From<&Account> for ConnectAccount {
    fn from(account: &Account) -> Self {
        Self {
            address: account.origin.clone(),
            name: account.name.clone(),
            signed_in: account.session.is_some(),
            ended: account.ended,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SignedIn {
    pub account: ConnectAccount,
    /// The server that this phone has left and that did not hear of it.
    pub still_listed_at: Option<String>,
}

/// A machine in the list of the account.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ConnectMachine {
    /// For [`crate::PairingLink::machine`].
    pub id: String,
    /// Its name, with a number when another one has the same.
    pub title: String,
    pub online: bool,
    /// Milliseconds since 1970. `None` when it was never online.
    pub last_seen_at: Option<i64>,
    /// The [`crate::Machine::id`] when it approved this phone.
    pub approved: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ConnectMachines {
    /// To ask for the next list with.
    pub tag: String,
    pub machines: Vec<ConnectMachine>,
}

/// One machine behind Connect, and the session that asks for it.
#[derive(Clone)]
pub(crate) struct Relay {
    pub origin: String,
    /// What the server calls the machine.
    pub machine: String,
    pub name: String,
    session: String,
    cookies: String,
}

impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Relay({})", self.page())
    }
}

impl Relay {
    /// The address of the machine for browsers.
    pub fn page(&self) -> String {
        format!("{}/m/{}", self.origin, self.machine)
    }

    pub fn cookies(&self) -> &str {
        &self.cookies
    }
}

/// Reads what people type: `https://` may be missing.
fn typed_origin(address: &str) -> Result<String, CoreError> {
    let address = address.trim();
    let address = if address.contains("://") {
        address.to_owned()
    } else {
        format!("https://{address}")
    };
    origin(&address).map_err(CoreError::BadConnect)
}

/// Numbers the machines that call themselves the same, the oldest first, as the pages of Connect
/// do.
fn titled(mut machines: Vec<Machine>, approved: &[String]) -> Vec<ConnectMachine> {
    machines.sort_by_cached_key(|m| (m.name.to_lowercase(), m.added_at, m.id.clone()));
    let mut seen: HashMap<String, usize> = HashMap::new();
    let titled = machines.into_iter().map(|machine| {
        let name = plain(&machine.name, MAX_NAME);
        let number = seen.entry(name.to_lowercase()).or_default();
        *number += 1;
        ConnectMachine {
            title: match *number {
                1 => name,
                number => format!("{name} ({number})"),
            },
            online: machine.online,
            last_seen_at: machine.last_seen_at,
            approved: approved.iter().find(|id| **id == machine.key).cloned(),
            id: machine.id,
        }
    });
    titled.collect()
}

impl Net {
    fn site<'a>(&'a self, account: &'a Account) -> Site<'a> {
        Site {
            tls: &self.tls,
            origin: &account.origin,
            cookies: account.cookies(),
        }
    }

    pub async fn sign_in(
        &self,
        address: &str,
        name: &str,
        password: String,
        device_name: &str,
        replace: bool,
    ) -> Result<SignedIn, CoreError> {
        let origin = typed_origin(address)?;
        let before = self.machines.account().await;
        let other = before.as_ref().filter(|account| account.origin != origin);
        if let Some(other) = other.filter(|account| account.session.is_some() && !replace) {
            return Err(CoreError::OtherConnect(other.origin.clone()));
        }
        let here = before.clone().filter(|account| account.origin == origin);
        let mut account = Account {
            origin,
            name: name.trim().to_owned(),
            // The server ends the session that this one replaces.
            session: here.as_ref().and_then(|account| account.session.clone()),
            ended: false,
            browser: here.as_ref().and_then(|account| account.browser.clone()),
            ids: BTreeMap::new(),
        };
        let form = SignIn {
            name: account.name.clone(),
            password,
            browser: device_name.to_owned(),
        };
        let site = self.site(&account);
        let answer = site.post("/api/sign-in", &form, PATIENCE).await?;
        let answer = answer.accepted()?;
        let session = answer.cookie(SESSION);
        account.session = Some(session.ok_or_else(|| CoreError::NotConnect {
            address: account.origin.clone(),
            reason: t!("it gave no session", "aucune session n’a été donnée").into(),
        })?);
        account.browser = answer.cookie(BROWSER).or(account.browser);
        self.machines.set_account(account.clone()).await?;
        let still_listed_at = match before.filter(|_| here.is_none()) {
            Some(before) if !self.end_session(&before).await => Some(before.origin),
            _ => None,
        };
        // Without it the first connection asks for the list itself.
        let _ = self.list(&account, "").await;
        Ok(SignedIn {
            account: ConnectAccount::from(&account),
            still_listed_at,
        })
    }

    /// Forgets the session here, and there when the server answers. Returns whether it did.
    /// The machines keep their approvals.
    pub async fn sign_out(&self) -> Result<bool, CoreError> {
        let Some(account) = self.machines.account().await else {
            return Ok(true);
        };
        let mut left = account.clone();
        left.session = None;
        left.ended = false;
        left.ids.clear();
        self.machines.set_account(left).await?;
        Ok(self.end_session(&account).await)
    }

    async fn end_session(&self, account: &Account) -> bool {
        if account.session.is_none() {
            return true;
        }
        let site = self.site(account);
        let answer = site.post("/api/sign-out", &(), PATIENCE).await;
        answer.and_then(Answer::accepted).is_ok()
    }

    /// The account, when it has a session.
    async fn signed_in(&self) -> Option<Account> {
        let account = self.machines.account().await;
        account.filter(|account| account.session.is_some())
    }

    /// The machines, once their list differs from the one of the tag `known`, or after a while.
    pub async fn machines_of_connect(&self, known: &str) -> Result<ConnectMachines, CoreError> {
        let Some(account) = self.signed_in().await else {
            let account = self.machines.account().await;
            return Err(CoreError::SignedOut(
                account.map_or_else(String::new, |account| account.origin),
            ));
        };
        let list = self.list(&account, known).await?;
        let approved = self.machines.all().await;
        let approved: Vec<_> = approved.into_iter().map(|machine| machine.id).collect();
        Ok(ConnectMachines {
            tag: list.tag,
            machines: titled(list.machines, &approved),
        })
    }

    async fn list(&self, account: &Account, known: &str) -> Result<MachineList, CoreError> {
        let path = format!("/api/machines?known={known}");
        let patience = PATIENCE + Duration::from_secs(LIST_PATIENCE);
        let answer = self.site(account).get(&path, patience).await?;
        if answer.is_signed_out() {
            self.session_ended(account.session.as_deref()).await;
            return Err(CoreError::SignedOut(account.origin.clone()));
        }
        let list: MachineList = answer.accepted()?.read()?;
        self.machines
            .update_account(|now| {
                if now.session == account.session {
                    now.learn(&list.machines);
                }
            })
            .await?;
        Ok(list)
    }

    /// The server does not know `session` any more. A newer one is left alone.
    async fn session_ended(&self, session: Option<&str>) {
        let noted = self.machines.update_account(|account| {
            if account.session.as_deref() == session {
                account.session = None;
                account.ended = true;
            }
        });
        // When it cannot be saved, the next connection hears the same again.
        let _ = noted.await;
    }

    /// Notes what the end of a connection says about the session there.
    pub async fn heed(&self, place: &Place, error: &CoreError) {
        if let (Place::Connect(relay), CoreError::SignedOut(_)) = (place, error) {
            self.session_ended(Some(&relay.session)).await;
        }
    }

    /// Whether a Connect server can be asked for machines, or has to be signed in to again.
    pub async fn has_connect(&self) -> bool {
        let account = self.machines.account().await;
        account.is_some_and(|account| account.session.is_some() || account.ended)
    }

    /// Where the machine was in the last list of the server.
    pub async fn known_in_connect(&self, machine: &Record) -> Option<Place> {
        let account = self.signed_in().await?;
        let id = account.ids.get(&machine.id())?;
        Some(relay(&account, id, &machine.name))
    }

    pub async fn reach_through_connect(&self, machine: &Record) -> Result<Reached, CoreError> {
        let nowhere = || CoreError::Unreachable {
            address: machine.name.clone(),
            reason: t!("no address is known", "aucune adresse connue").into(),
        };
        let account = self.machines.account().await.ok_or_else(nowhere)?;
        if account.session.is_none() {
            return Err(if account.ended {
                CoreError::SignedOut(account.origin)
            } else {
                nowhere()
            });
        }
        let key = machine.id();
        let known = account.ids.get(&key).cloned();
        if let Some(id) = &known {
            let place = relay(&account, id, &machine.name);
            match self.reach(&place, Goal::Connect(machine.key)).await {
                // It may have been linked again, under another id.
                Err(CoreError::NotListed(_)) => {}
                reached => return reached,
            }
        }
        let list = self.list(&account, "").await?;
        let mut fresh = account.clone();
        fresh.learn(&list.machines);
        match fresh.ids.get(&key) {
            Some(id) if known.as_ref() != Some(id) => {
                let place = relay(&account, id, &machine.name);
                self.reach(&place, Goal::Connect(machine.key)).await
            }
            _ => Err(CoreError::NotListed(machine.name.clone())),
        }
    }

    /// Where to pair with the machine `id` of the server at `address`.
    pub async fn relay_to(&self, address: &str, id: &str) -> Result<Place, CoreError> {
        let account = self.signed_in().await;
        let account = account
            .filter(|account| account.origin == address)
            .ok_or_else(|| CoreError::NeedsConnect(address.to_owned()))?;
        let list = self.list(&account, "").await?;
        let machine = list.machines.iter().find(|machine| machine.id == id);
        let name = machine.map_or(t!("This machine", "Cette machine").into(), |machine| {
            plain(&machine.name, MAX_NAME)
        });
        Ok(relay(&account, id, &name))
    }
}

fn relay(account: &Account, machine: &str, name: &str) -> Place {
    Place::Connect(Relay {
        origin: account.origin.clone(),
        machine: machine.to_owned(),
        name: name.to_owned(),
        session: account.session.clone().unwrap_or_default(),
        cookies: account.cookies(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(id: &str, name: &str, added_at: i64) -> Machine {
        Machine {
            id: id.into(),
            name: name.into(),
            version: "1".into(),
            key: format!("key {id}"),
            online: false,
            added_at,
            last_seen_at: None,
        }
    }

    fn account() -> Account {
        Account {
            session: Some("s".into()),
            browser: Some("b".into()),
            ..Account::nobody("https://c.example.com")
        }
    }

    #[test]
    fn addresses_of_servers_are_read_as_people_type_them() {
        for typed in [
            "c.example.com",
            " https://C.example.com/ ",
            "https://c.example.com:443",
        ] {
            assert_eq!(
                typed_origin(typed),
                Ok("https://c.example.com".into()),
                "{typed}"
            );
        }
        for typed in ["", "http://c.example.com", "c.example.com/m/a", "a b"] {
            let read = typed_origin(typed);
            assert!(matches!(read, Err(CoreError::BadConnect(_))), "{typed}");
        }
    }

    #[test]
    fn only_the_cookies_that_exist_are_sent() {
        let mut account = account();
        assert_eq!(
            account.cookies(),
            "__Host-rustycrew_connect=s; __Host-rustycrew_browser=b"
        );
        account.session = None;
        assert_eq!(account.cookies(), "__Host-rustycrew_browser=b");
        account.browser = None;
        assert_eq!(account.cookies(), "");
    }

    #[test]
    fn machines_of_one_name_are_numbered_and_known_ones_marked() {
        let list = vec![
            machine("b", "Desk", 2),
            machine("a", "desk", 1),
            machine("c", "attic\u{202e}", 3),
        ];
        let shown: Vec<_> = titled(list, &["key b".into()])
            .into_iter()
            .map(|m| (m.id, m.title, m.approved))
            .collect();
        assert_eq!(
            shown,
            [
                ("c".into(), "attic".into(), None),
                ("a".into(), "desk".into(), None),
                ("b".into(), "Desk (2)".into(), Some("key b".into())),
            ]
        );
        assert!(titled(Vec::new(), &[]).is_empty());
    }

    #[test]
    fn of_two_machines_with_one_key_the_one_online_is_called() {
        let twin = |id: &str, online| Machine {
            key: "k".into(),
            online,
            ..machine(id, "desk", 1)
        };
        let mut account = account();
        for list in [
            [twin("a", true), twin("b", false)],
            [twin("b", false), twin("a", true)],
        ] {
            account.learn(&list);
            assert_eq!(account.ids.get("k").map(String::as_str), Some("a"));
        }
        let old = Machine {
            key: String::new(),
            ..machine("a", "desk", 1)
        };
        account.learn(&[old]);
        assert!(account.ids.is_empty());
    }
}

//! Machines that wait to be added. In memory only: a request ends with its socket.

use crate::codes;
use rustycrew_connect_api::{
    Millis,
    link::{LINK_CODE_CHARS, LINK_MINUTES, LinkOffer, LinkStep},
};
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::oneshot;

/// Requests at once from one address, and in all.
const MOST_OF_ADDRESS: usize = 8;
const MOST: usize = 500;
/// How long the browser that asked can still learn how it ended.
const REMEMBERED: Millis = 5 * 60 * 1000;
pub const LIFETIME: Millis = LINK_MINUTES as Millis * 60 * 1000;

#[derive(Default)]
pub struct Links(Mutex<HashMap<String, Pending>>);

/// What a machine says of itself.
#[derive(Clone, Debug)]
pub struct Machine {
    pub name: String,
    pub system: String,
    pub version: String,
}

/// Who wants a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asker {
    pub account: String,
    pub account_name: String,
    /// The digest of the token of its session, to be looked at again.
    pub session: String,
    pub browser: String,
    pub address: IpAddr,
}

struct Pending {
    machine: Machine,
    address: IpAddr,
    /// `address`, or its network.
    household: IpAddr,
    expires_at: Millis,
    /// The account that asked first. Nobody else sees the request from then on.
    account: Option<String>,
    tell: Option<oneshot::Sender<Asker>>,
    /// The id of the machine, or why it was not added.
    outcome: Option<Result<String, String>>,
}

/// The side of the machine. The request ends when this is dropped.
pub struct Request {
    links: Arc<Links>,
    code: String,
}

impl Links {
    fn pending(&self, now: Millis) -> MutexGuard<'_, HashMap<String, Pending>> {
        let mut pending = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        pending.retain(|_, request| request.expires_at > now);
        pending
    }

    /// `None` when too many wait already. Returns the code as it is typed, too.
    pub fn add(
        self: &Arc<Self>,
        machine: Machine,
        address: IpAddr,
        household: IpAddr,
        now: Millis,
    ) -> Option<(String, Request, oneshot::Receiver<Asker>)> {
        let mut pending = self.pending(now);
        let waits = |p: &&Pending| p.outcome.is_none() && p.household == household;
        let of_address = pending.values().filter(waits).count();
        if of_address >= MOST_OF_ADDRESS || pending.len() >= MOST {
            return None;
        }
        let (shown, code) = loop {
            let shown = codes::random::<LINK_CODE_CHARS>();
            let code = codes::canonical(&shown);
            if !pending.contains_key(&code) {
                break (shown, code);
            }
        };
        let (tell, asked) = oneshot::channel();
        pending.insert(
            code.clone(),
            Pending {
                machine,
                address,
                household,
                expires_at: now + LIFETIME,
                account: None,
                tell: Some(tell),
                outcome: None,
            },
        );
        let request = Request {
            links: self.clone(),
            code,
        };
        Some((shown, request, asked))
    }

    /// What the browser of an account sees of a request.
    pub fn look(&self, typed: &str, account: &str, now: Millis) -> Option<LinkOffer> {
        let pending = self.pending(now);
        let request = pending.get(&codes::canonical(typed))?;
        if request.account.as_deref().is_some_and(|a| a != account) {
            return None;
        }
        let Machine {
            name,
            system,
            version,
        } = request.machine.clone();
        Some(LinkOffer {
            name,
            system,
            version,
            address: request.address.to_string(),
            expires_at: request.expires_at,
            step: match (&request.outcome, &request.account) {
                (Some(Ok(machine)), _) => LinkStep::Linked {
                    machine: machine.clone(),
                },
                (Some(Err(message)), _) => LinkStep::Refused {
                    message: message.clone(),
                },
                (None, Some(_)) => LinkStep::Asked,
                (None, None) => LinkStep::Waiting,
            },
        })
    }

    /// Asks for a machine. False when there is no such request for this account.
    pub fn ask(&self, typed: &str, asker: Asker, now: Millis) -> bool {
        let mut pending = self.pending(now);
        let Some(request) = pending.get_mut(&codes::canonical(typed)) else {
            return false;
        };
        match &request.account {
            Some(account) => *account == asker.account,
            None => {
                request.account = Some(asker.account.clone());
                // Fails when the machine is just leaving, which the browser learns next.
                let _ = request.tell.take().map(|tell| tell.send(asker));
                true
            }
        }
    }
}

impl Request {
    /// Says how it ended to the browser that asked.
    pub fn finish(self, outcome: Result<String, String>, now: Millis) {
        if let Some(request) = self.links.pending(now).get_mut(&self.code) {
            request.outcome = Some(outcome);
            request.expires_at = now + REMEMBERED;
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        let mut pending = self.links.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(request) = pending.get_mut(&self.code) else {
            return;
        };
        if request.account.is_none() {
            pending.remove(&self.code);
        } else if request.outcome.is_none() {
            request.outcome = Some(Err("The machine left before it answered.".into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 7));
    const AWAY: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 8));

    fn machine() -> Machine {
        Machine {
            name: "desk".into(),
            system: "Linux".into(),
            version: "0.1.0".into(),
        }
    }

    fn asker(account: &str) -> Asker {
        Asker {
            account: account.into(),
            account_name: account.into(),
            session: "digest".into(),
            browser: "Firefox".into(),
            address: AWAY,
        }
    }

    #[test]
    fn the_first_account_to_ask_is_the_only_one() {
        let links = Arc::new(Links::default());
        let (code, request, mut asked) = links.add(machine(), HOME, HOME, 0).unwrap();
        assert_eq!(code.len(), 9);
        let typed = code.to_lowercase().replace('-', " ");
        let step = |account: &str| links.look(&typed, account, 1).map(|offer| offer.step);
        assert_eq!(step("ada"), Some(LinkStep::Waiting));
        assert_eq!(step("eve"), Some(LinkStep::Waiting));
        assert!(!links.ask("0000-0000", asker("ada"), 1));
        assert!(links.ask(&typed, asker("ada"), 1));
        assert!(!links.ask(&typed, asker("eve"), 1));
        assert!(links.ask(&typed, asker("ada"), 1), "pressed twice");
        assert_eq!(asked.try_recv().unwrap(), asker("ada"));
        assert_eq!((step("ada"), step("eve")), (Some(LinkStep::Asked), None));
        request.finish(Ok("m1".into()), 1);
        let machine = "m1".into();
        assert_eq!(step("ada"), Some(LinkStep::Linked { machine }));
        assert_eq!(step("eve"), None);
        assert!(links.look(&typed, "ada", REMEMBERED + 1).is_none());
    }

    #[test]
    fn a_machine_that_leaves_ends_its_request() {
        let links = Arc::new(Links::default());
        let (code, request, _) = links.add(machine(), HOME, HOME, 0).unwrap();
        drop(request);
        assert!(links.look(&code, "ada", 1).is_none());
        let (code, request, _) = links.add(machine(), HOME, HOME, 0).unwrap();
        assert!(links.ask(&code, asker("ada"), 1));
        drop(request);
        let step = links.look(&code, "ada", 1).unwrap().step;
        assert!(matches!(step, LinkStep::Refused { .. }));
    }

    #[test]
    fn requests_end_with_time_and_are_counted() {
        let links = Arc::new(Links::default());
        let add = |home, now| links.add(machine(), home, home, now);
        let mut kept = vec![add(HOME, 0).unwrap()];
        assert!(links.look(&kept[0].0, "ada", LIFETIME - 1).is_some());
        assert!(links.look(&kept[0].0, "ada", LIFETIME).is_none());
        for _ in 0..MOST_OF_ADDRESS {
            kept.push(add(HOME, LIFETIME).unwrap());
        }
        assert!(add(HOME, LIFETIME).is_none());
        assert!(add(AWAY, LIFETIME).is_some());
        kept.pop();
        assert!(add(HOME, LIFETIME).is_some());
    }
}

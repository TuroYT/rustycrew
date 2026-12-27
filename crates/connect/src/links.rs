//! Machines that wait to be added. In memory only: a request ends with its socket.

use crate::{
    address::{household, network},
    codes,
    util::now,
};
use rustycrew_connect_api::{
    Millis,
    link::{LINK_CODE_CHARS, LINK_MINUTES, LinkOffer, LinkStep},
};
use std::{
    cmp::Reverse,
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::oneshot;

/// Requests at once from one address, from one network, and in all. Those that ended count as
/// long as they are remembered, or one machine after the other would fill the list.
const MOST_OF_ADDRESS: usize = 8;
const MOST_OF_NETWORK: usize = 32;
const MOST: usize = 500;
/// Requests that one account can hold at once: those it has looked at are not evicted, and
/// those it has asked for wait for their machine.
const MOST_OF_ACCOUNT: usize = 8;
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
    expires_at: Millis,
    /// The account that asked first. Nobody else sees the request from then on.
    account: Option<String>,
    /// The account that was the first to see it, which keeps it in the list.
    seen_by: Option<String>,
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

    /// `None` when too many of this address wait already. Returns the code as it is typed, too.
    ///
    /// Asking needs no account, so strangers can fill the list. It then loses a request that
    /// nobody has looked at, of the network that has the most, rather than refuse the next one.
    pub fn add(
        self: &Arc<Self>,
        machine: Machine,
        address: IpAddr,
        now: Millis,
    ) -> Option<(String, Request, oneshot::Receiver<Asker>)> {
        let mut pending = self.pending(now);
        let held = |of: fn(IpAddr) -> IpAddr| {
            let of_it = |p: &&Pending| of(p.address) == of(address);
            pending.values().filter(of_it).count()
        };
        if held(household) >= MOST_OF_ADDRESS || held(network) >= MOST_OF_NETWORK {
            return None;
        }
        if pending.len() >= MOST {
            let code = most_useless(&pending)?;
            // Its machine learns it, because `tell` is dropped.
            pending.remove(&code);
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
                expires_at: now + LIFETIME,
                account: None,
                seen_by: None,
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
        let mut pending = self.pending(now);
        let seen = |p: &&Pending| p.seen_by.as_deref() == Some(account);
        let has_room = pending.values().filter(seen).count() < MOST_OF_ACCOUNT;
        let request = pending.get_mut(&codes::canonical(typed))?;
        if request.account.as_deref().is_some_and(|a| a != account) {
            return None;
        }
        if request.seen_by.is_none() && has_room {
            request.seen_by = Some(account.to_owned());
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
        let claimed = |p: &&Pending| p.account.as_ref() == Some(&asker.account);
        let has_room = pending.values().filter(claimed).count() < MOST_OF_ACCOUNT;
        let Some(request) = pending.get_mut(&codes::canonical(typed)) else {
            return false;
        };
        match &request.account {
            Some(account) => *account == asker.account,
            None if !has_room => false,
            None => {
                request.account = Some(asker.account.clone());
                // Fails when the machine is just leaving, which the browser learns next.
                let _ = request.tell.take().map(|tell| tell.send(asker));
                true
            }
        }
    }
}

/// The code of the oldest request that has ended. Without one, of the oldest that nobody has
/// looked at, of the network with the most.
fn most_useless(pending: &HashMap<String, Pending>) -> Option<String> {
    let ended = pending.iter().filter(|(_, p)| p.outcome.is_some());
    if let Some((code, _)) = ended.min_by_key(|(_, p)| p.expires_at) {
        return Some(code.clone());
    }
    let unknown = || {
        pending
            .iter()
            .filter(|(_, p)| p.seen_by.is_none() && p.account.is_none())
    };
    let mut crowds: HashMap<IpAddr, usize> = HashMap::new();
    for (_, request) in unknown() {
        *crowds.entry(network(request.address)).or_default() += 1;
    }
    unknown()
        .max_by_key(|(_, p)| (crowds.get(&network(p.address)), Reverse(p.expires_at)))
        .map(|(code, _)| code.clone())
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
        } else {
            if request.outcome.is_none() {
                request.outcome = Some(Err("The machine left before it answered.".into()));
            }
            request.expires_at = request.expires_at.min(now() + REMEMBERED);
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
        let (code, request, mut asked) = links.add(machine(), HOME, 0).unwrap();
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
        let (code, request, _) = links.add(machine(), HOME, 0).unwrap();
        drop(request);
        assert!(links.look(&code, "ada", 1).is_none());
        let (code, request, _) = links.add(machine(), HOME, 0).unwrap();
        assert!(links.ask(&code, asker("ada"), 1));
        drop(request);
        let step = links.look(&code, "ada", 1).unwrap().step;
        assert!(matches!(step, LinkStep::Refused { .. }));
    }

    #[test]
    fn requests_end_with_time_and_are_counted() {
        let links = Arc::new(Links::default());
        let add = |home, now| links.add(machine(), home, now);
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

    #[test]
    fn a_network_cannot_keep_the_others_out() {
        let links = Arc::new(Links::default());
        let of = |network: usize, home: usize| -> IpAddr {
            format!("2001:db8:{network:x}:{home:x}::1").parse().unwrap()
        };
        let mut kept = Vec::new();
        let mut add = |address, now| {
            let (code, request, asked) = links.add(machine(), address, now)?;
            kept.push(request);
            Some((code, asked))
        };
        // One household gets 8, and its network 32.
        let first = add(of(0, 0), 0).unwrap();
        for index in 1..MOST_OF_NETWORK {
            assert!(add(of(0, index / MOST_OF_ADDRESS), 1).is_some(), "{index}");
        }
        assert!(add(of(0, 9), 1).is_none());
        // A real machine, whose page is open, and another that is older than all that follow.
        let (seen, _seen) = add(HOME, 1).unwrap();
        let (unseen, _unseen) = add(AWAY, 1).unwrap();
        assert!(links.look(&seen, "ada", 1).is_some());
        for index in MOST_OF_NETWORK + 2..MOST {
            assert!(add(of(1 + index / 16, index % 4), 2).is_some(), "{index}");
        }
        let (mut gone, still_here) = (first.1, |code: &str| links.look(code, "ada", 3).is_some());
        assert!(gone.try_recv() == Err(oneshot::error::TryRecvError::Empty));
        // Full: the newcomer comes in, and the oldest of the largest network leaves.
        let (newest, _newest) = add("192.0.2.1".parse().unwrap(), 3).unwrap();
        assert!(gone.try_recv() == Err(oneshot::error::TryRecvError::Closed));
        assert!(!still_here(&first.0));
        assert!(still_here(&newest) && still_here(&seen) && still_here(&unseen));
        assert_eq!(links.pending(3).len(), MOST);
    }

    #[test]
    fn one_account_holds_few_requests() {
        let links = Arc::new(Links::default());
        let mut kept = Vec::new();
        for index in 0..=MOST_OF_ACCOUNT {
            let address = IpAddr::from([198, 51, 100, (index / 8) as u8]);
            let (code, request, asked) = links.add(machine(), address, 0).unwrap();
            assert!(links.look(&code, "eve", 0).is_some());
            let taken = links.ask(&code, asker("eve"), 0);
            assert_eq!(taken, index < MOST_OF_ACCOUNT, "{index}");
            kept.push((code, request, asked));
        }
        let (last, ..) = &kept[MOST_OF_ACCOUNT];
        assert!(links.ask(last, asker("ada"), 0));
    }

    #[test]
    fn what_has_ended_still_counts_and_leaves_first() {
        let links = Arc::new(Links::default());
        let ended = |address: IpAddr, account: &str| {
            let (code, request, _) = links.add(machine(), address, 0)?;
            assert!(links.look(&code, account, 0).is_some());
            let taken = links.ask(&code, asker(account), 0);
            request.finish(Ok("m1".into()), 0);
            Some(taken)
        };
        for _ in 0..MOST_OF_ADDRESS {
            assert_eq!(ended(HOME, "eve"), Some(true));
        }
        assert_eq!(ended(HOME, "ada"), None, "the address");
        assert_eq!(ended(AWAY, "eve"), Some(false), "the account");

        // A full list makes room with one that has ended.
        let mut kept = Vec::new();
        // Read on its own line: the list stays locked as long as the guard lives.
        let held = links.pending(0).len();
        for index in held..MOST {
            let address = IpAddr::from([198, 51, (index / 8) as u8, 1]);
            let (code, request, _) = links.add(machine(), address, 0).unwrap();
            assert!(links.look(&code, &format!("ada{}", index / 8), 0).is_some());
            kept.push(request);
        }
        assert!(links.add(machine(), AWAY, 0).is_some());
    }

    #[test]
    fn a_machine_that_leaves_is_not_remembered_for_long() {
        let links = Arc::new(Links::default());
        let start = now();
        let (code, request, _) = links.add(machine(), HOME, start).unwrap();
        assert!(links.ask(&code, asker("ada"), start));
        drop(request);
        assert!(links.look(&code, "ada", now()).is_some());
        assert!(links.look(&code, "ada", now() + REMEMBERED).is_none());
    }

    #[test]
    fn a_list_that_people_look_at_is_full() {
        let links = Arc::new(Links::default());
        let mut kept = Vec::new();
        for index in 0..MOST {
            let address = IpAddr::from([198, 51, (index / 8) as u8, 1]);
            let (code, request, _) = links.add(machine(), address, 0).unwrap();
            assert!(links.look(&code, &format!("ada{}", index / 8), 0).is_some());
            kept.push(request);
        }
        assert!(links.add(machine(), HOME, 0).is_none());
    }
}

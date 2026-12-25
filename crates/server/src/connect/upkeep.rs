//! Holding the socket to the Connect server: dialling, waiting, and dialling again.

use super::{
    Link,
    dial::{self, DialError, Socket},
};
use crate::{
    Shared,
    http::peer::{Arrival, Carrier, Ending, MAX_FRAME},
    util::random_bytes,
};
use futures_util::{SinkExt, StreamExt, future::ready};
use rustycrew_connect_api::link::{CLOSE_NOT_ALLOWED, CLOSE_REPLACED, CLOSE_UNLINKED};
use rustycrew_proto::ConnectState;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::watch,
    time::{Instant, sleep, timeout},
};
use tokio_tungstenite::tungstenite::{
    self, Message,
    protocol::{CloseFrame, frame::coding::CloseCode},
};

const SHORTEST: Duration = Duration::from_millis(500);
const LONGEST: Duration = Duration::from_secs(10);
/// Between attempts that need somebody to do something first.
const RARELY: Duration = Duration::from_secs(5 * 60);
/// A socket that lived this long was a good one: the next wait is short again.
const STEADY: Duration = Duration::from_secs(10);
const FAREWELL: Duration = Duration::from_secs(1);

type Links = watch::Receiver<Option<Arc<Link>>>;

/// Keeps the machine online for as long as this server runs, whatever it is linked to.
pub(crate) async fn keep(app: Shared, carrier: Carrier) {
    let links = app.connect.link.subscribe();
    tokio::select! {
        () = follow(&app, &carrier, links) => {}
        // A socket that is open says goodbye by itself, within the time given to it.
        () = async {
            carrier.stopped().await;
            sleep(2 * FAREWELL).await;
        } => {}
    }
}

async fn follow(app: &Shared, carrier: &Carrier, mut links: Links) {
    loop {
        let link = links.borrow_and_update().clone();
        if let Some(link) = link {
            stay_online(app, carrier, &link, &mut links).await;
        } else if links.changed().await.is_err() {
            return;
        }
    }
}

/// Why there is no socket any more, and when to try again.
struct Setback {
    state: ConnectState,
    problem: Option<String>,
    rarely: bool,
}

impl Setback {
    fn soon(problem: impl Into<String>) -> Self {
        Self {
            state: ConnectState::Offline,
            problem: Some(problem.into()),
            rarely: false,
        }
    }

    fn rarely(state: ConnectState, problem: impl Into<String>) -> Self {
        Self {
            state,
            problem: Some(problem.into()),
            rarely: true,
        }
    }

    fn removed(url: &str) -> Self {
        Self::rarely(
            ConnectState::Removed,
            format!(
                "This machine was removed from the list at {url}. Link it again, or unlink it here."
            ),
        )
    }
}

/// Until the link is replaced or removed.
async fn stay_online(app: &Shared, carrier: &Carrier, link: &Arc<Link>, links: &mut Links) {
    let mut wait = Backoff::default();
    let url = &link.account.url;
    let mut said = None;
    loop {
        let dialled = tokio::select! {
            dialled = dial::open(url, "/link/machine", &link.token, MAX_FRAME) => dialled,
            _ = links.changed() => return,
        };
        let started = Instant::now();
        let setback = match dialled {
            Ok(socket) => {
                let Some(setback) = hold(app, carrier, url, socket, links).await else {
                    return;
                };
                setback
            }
            Err(DialError::NotAllowed) => Setback::removed(url),
            Err(DialError::Failed(message)) => Setback::soon(message),
        };
        if started.elapsed() >= STEADY {
            wait = Backoff::default();
        }
        if said != setback.problem {
            tracing::warn!(
                url,
                "not connected: {}",
                setback.problem.as_deref().unwrap_or("-")
            );
            said.clone_from(&setback.problem);
        }
        app.connect.set_health(setback.state, setback.problem);
        let pause = if setback.rarely { RARELY } else { wait.next() };
        tokio::select! {
            () = sleep(pause) => {}
            _ = links.changed() => return,
        }
    }
}

/// Serves the clients that come by this socket. `None` when the link was replaced or removed.
async fn hold(
    app: &Shared,
    carrier: &Carrier,
    url: &str,
    socket: Socket,
    links: &mut Links,
) -> Option<Setback> {
    let (mut sink, stream) = socket.split();
    let said = AtomicU16::new(0);
    let stream = stream.map(|message| arrival(message, &said));
    let online = || {
        tracing::info!(url, "connected");
        app.connect.set_health(ConnectState::Online, None);
    };
    let end = {
        let mut frames = (&mut sink)
            .with(|frame: Vec<u8>| ready(Ok::<_, tungstenite::Error>(Message::binary(frame))));
        tokio::select! {
            end = carrier.carry(stream, &mut frames, online) => Some(end),
            _ = links.changed() => None,
        }
    };
    let code = match end {
        // Replaced by another link, or by none.
        None if links.borrow().is_some() => CloseCode::Normal,
        None => CLOSE_UNLINKED.into(),
        Some(Ending::Stopping) => CloseCode::Away,
        Some(_) => CloseCode::Normal,
    };
    let goodbye = CloseFrame {
        code,
        reason: "".into(),
    };
    let _ = timeout(FAREWELL, sink.send(Message::Close(Some(goodbye)))).await;
    Some(setback(url, end?, said.into_inner()))
}

fn arrival(message: Result<Message, tungstenite::Error>, said: &AtomicU16) -> Arrival {
    match message {
        Ok(Message::Binary(bytes)) => Arrival::Frame(bytes.into()),
        Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => Arrival::Life,
        Ok(Message::Text(_)) => Arrival::Noise,
        Ok(Message::Close(frame)) => {
            if let Some(frame) = frame {
                said.store(frame.code.into(), Ordering::Relaxed);
            }
            Arrival::End
        }
        Err(_) => Arrival::End,
    }
}

/// What to make of the end of a socket. `said` is the close code of the server, or zero.
fn setback(url: &str, end: Ending, said: u16) -> Setback {
    match (end, said) {
        (_, CLOSE_NOT_ALLOWED) => Setback::removed(url),
        (_, CLOSE_REPLACED) => Setback::rarely(
            ConnectState::Offline,
            "Another computer uses the identity of this machine, probably a copy of its data folder. Unlink one of them, delete machine.key there, and link it again.",
        ),
        (Ending::Versions { they_are_old: true }, _) => Setback::rarely(
            ConnectState::Offline,
            format!("The Connect server at {url} is too old for this machine. Update it."),
        ),
        (Ending::Versions { .. }, _) => Setback::rarely(
            ConnectState::Offline,
            format!(
                "This machine is too old for the Connect server at {url}. Update RustyCrew here."
            ),
        ),
        (Ending::Broken, _) => {
            Setback::soon(format!("{url} does not answer like a Connect server."))
        }
        _ => Setback::soon(format!("The connection to {url} was lost.")),
    }
}

/// Waits between attempts: twice as long each time, and spread so that machines which lost the
/// same server do not all come back at once.
#[derive(Default)]
struct Backoff {
    failures: u32,
}

impl Backoff {
    fn next(&mut self) -> Duration {
        let [spread] = random_bytes();
        let longest = SHORTEST
            .saturating_mul(2u32.saturating_pow(self.failures))
            .min(LONGEST);
        self.failures = self.failures.saturating_add(1);
        longest / 2 + longest * u32::from(spread) / 512
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_double_up_to_a_limit_and_spread() {
        let mut wait = Backoff::default();
        for longest in [500, 1000, 2000, 4000, 8000, 10_000, 10_000] {
            let waited = wait.next().as_millis();
            assert!(
                (longest / 2..=longest).contains(&waited),
                "{waited} of {longest}"
            );
        }
        wait.failures = u32::MAX;
        assert!(wait.next() <= LONGEST);
        let waits: std::collections::HashSet<_> =
            (0..100).map(|_| Backoff::default().next()).collect();
        assert!(waits.len() > 10);
    }

    #[test]
    fn what_needs_a_person_is_tried_rarely() {
        let url = "https://connect.example.com";
        let of = |end, said| setback(url, end, said);
        let removed = of(Ending::Gone, CLOSE_NOT_ALLOWED);
        assert!(removed.rarely && removed.state == ConnectState::Removed);
        let copy = of(Ending::Gone, CLOSE_REPLACED);
        assert!(copy.rarely && copy.state == ConnectState::Offline);
        let old = of(Ending::Versions { they_are_old: true }, 0);
        assert!(old.rarely && old.problem.unwrap().contains("Update it"));
        let old = of(
            Ending::Versions {
                they_are_old: false,
            },
            1002,
        );
        assert!(old.rarely && old.problem.unwrap().contains("RustyCrew here"));
        for (end, said) in [(Ending::Gone, 0), (Ending::Gone, 1001), (Ending::Silent, 0)] {
            assert!(!of(end, said).rarely);
        }
    }
}

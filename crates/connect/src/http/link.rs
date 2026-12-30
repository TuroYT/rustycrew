//! The sockets of machines and of clients, on the [`Relay`](crate::relay::Relay).

use super::{Failure, Reply, SESSION, Shared, Visitor, cookie_digest, from_our_page, now};
use crate::{
    limits::{Chatter, Key},
    relay::{Ending, Joined, Party},
    store::Seen,
    util::digest,
};
use axum::{
    extract::{
        State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    response::Response,
};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use rustycrew_connect_api::link::{
    CLOSE_DISABLED, CLOSE_NOT_ALLOWED, CLOSE_REPLACED, CLOSE_UNLINKED, STATUS_DISABLED, plain,
};
use rustycrew_peer::{CloseCode, HEADER, MAX_PAYLOAD, SILENCE};
use rustycrew_proto::ErrorCode;
use std::time::Duration;
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout};

const MAX_FRAME: usize = HEADER + MAX_PAYLOAD;
/// How often the right to be here is looked at again. A session or a machine that is ended
/// here loses its sockets at once: this is for what expires, or is changed in the database.
const RECHECK: Duration = Duration::from_secs(10 * 60);
/// How long the last frames may take to leave.
const FAREWELL: Duration = Duration::from_secs(1);
const MAX_VERSION: usize = 32;

/// How a socket proves its right to be here.
enum Pass {
    /// The digest of the token of a machine.
    Machine(String),
    /// The digest of the token of a session.
    Session(String),
}

/// The token of a machine. Browsers cannot send one with a WebSocket, and always say where
/// their page is from.
pub(super) fn bearer(headers: &HeaderMap) -> Reply<String> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "))
        .filter(|token| !token.is_empty() && !headers.contains_key(header::ORIGIN));
    match token {
        Some(token) => Ok(digest(token)),
        None => Err(Failure::new(
            StatusCode::UNAUTHORIZED,
            ErrorCode::Forbidden,
            "This address is for the machines of RustyCrew.",
        )),
    }
}

pub(super) async fn machine(
    State(app): State<Shared>,
    visitor: Visitor,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Reply<Response> {
    let token = bearer(&headers)?;
    let machine = match app.store.machine(token.clone()).await? {
        Seen::Machine(machine) => machine,
        gone => return Err(kept_out(&gone)),
    };
    // Before anything is written.
    let keys = [Key::Sockets(machine.account.clone())];
    app.limits.take(&keys, now()).map_err(super::too_many)?;
    let party = Party::Machine {
        id: machine.id.clone(),
    };
    let joined = app
        .relay
        .join(&machine.account, party)
        .ok_or_else(crowded)?;
    // The account may have been disabled since the token was looked up.
    let seen = app.store.machine_seen(token.clone(), now()).await?;
    if !matches!(seen, Seen::Machine(_)) {
        return Err(kept_out(&seen));
    }
    if let Some(version) = version(&headers) {
        let note = app.store.machine_version(machine.id.clone(), version);
        note.await?;
    }
    tracing::info!(machine = machine.id, address = %visitor, "machine connected");
    let slowed = slowed(&app, machine.account).await?;
    Ok(open(app, joined, Pass::Machine(token), slowed, upgrade))
}

/// What the machine runs, from its `User-Agent`.
fn version(headers: &HeaderMap) -> Option<String> {
    let agent = headers.get(header::USER_AGENT)?.to_str().ok()?;
    let version = plain(agent.strip_prefix("rustycrew/")?, MAX_VERSION);
    (!version.is_empty()).then_some(version)
}

pub(super) async fn client(
    State(app): State<Shared>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Reply<Response> {
    // Browsers do not apply the same-origin policy to WebSockets.
    if !from_our_page(&app, &headers) {
        return Err(Failure::forbidden("Open this server at its own address."));
    }
    let visit = super::entry::visit(&app, &headers).await?;
    let (Some(visit), Some(token)) = (visit, cookie_digest(&headers, SESSION)) else {
        return Err(super::signed_out());
    };
    let party = Party::Client {
        session: visit.session,
    };
    let joined = app.relay.join(&visit.account.id, party);
    let joined = joined.ok_or_else(crowded)?;
    // The session may have ended, or the member been disabled, since it was looked up.
    if super::entry::visit(&app, &headers).await?.is_none() {
        return Err(super::signed_out());
    }
    let slowed = slowed(&app, visit.account.id).await?;
    Ok(open(app, joined, Pass::Session(token), slowed, upgrade))
}

/// The account, when its sockets are slowed: every account but that of the owner.
async fn slowed(app: &Shared, account: String) -> Reply<Option<String>> {
    Ok((!app.store.is_owner(account.clone()).await?).then_some(account))
}

/// A machine that may come back later is told apart from one that has to be linked again.
fn kept_out(seen: &Seen) -> Failure {
    if *seen == Seen::Disabled {
        return Failure::new(
            StatusCode::from_u16(STATUS_DISABLED).unwrap_or(StatusCode::LOCKED),
            ErrorCode::Forbidden,
            "The owner of this server disabled the account of this machine.",
        );
    }
    Failure::new(
        StatusCode::UNAUTHORIZED,
        ErrorCode::Forbidden,
        "This machine is not in the list any more. Link it again.",
    )
}

fn crowded() -> Failure {
    Failure::new(
        StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::Conflict,
        "This account has too many open connections. Close some pages, then try again.",
    )
}

fn open(
    app: Shared,
    joined: Joined,
    pass: Pass,
    slowed: Option<String>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade
        .max_message_size(MAX_FRAME)
        .max_frame_size(MAX_FRAME)
        .on_upgrade(async move |socket| {
            let end = drive(&app, &joined, &pass, slowed.as_deref(), socket).await;
            tracing::debug!(?end, "socket ended");
            if let Pass::Machine(token) = &pass {
                depart(&app, token, end).await;
            }
        })
}

/// Notes when a machine was last here, or forgets it if its user asked for that.
async fn depart(app: &Shared, token: &str, end: End) {
    let machine = match app.store.machine_seen(token.to_owned(), now()).await {
        Ok(Seen::Machine(machine)) if end == End::Unlinked => machine,
        Ok(_) => return,
        Err(error) => return tracing::error!("cannot note that a machine left: {error:#}"),
    };
    match app
        .store
        .remove_machine(machine.account, machine.id.clone())
        .await
    {
        Ok(_) => tracing::info!(machine = machine.id, "machine unlinked by its user"),
        Err(error) => tracing::error!("cannot remove a machine: {error:#}"),
    }
    app.relay.list_changed();
}

/// Why a socket ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Gone,
    /// The user of the machine unlinked it.
    Unlinked,
    Stopping,
    Silent,
    Broken,
    /// Too many pings.
    Noisy,
    Ended(Ending),
}

impl End {
    fn close_frame(self) -> Option<CloseFrame> {
        let (code, reason) = match self {
            Self::Gone | Self::Unlinked => return None,
            Self::Stopping => (1001, "The server is stopping."),
            Self::Broken => (1002, "This is not the protocol of this server."),
            Self::Noisy => (1008, "Too many pings."),
            Self::Silent => (4408, "No sign of life."),
            Self::Ended(Ending::NotAllowed) => (CLOSE_NOT_ALLOWED, "Not allowed any more."),
            Self::Ended(Ending::Disabled) => (CLOSE_DISABLED, "This account is disabled."),
            Self::Ended(Ending::Replaced) => (CLOSE_REPLACED, "Another copy has connected."),
            Self::Ended(Ending::Renewed) => (4408, "Replaced by a newer connection."),
        };
        Some(CloseFrame {
            code,
            reason: reason.into(),
        })
    }
}

async fn drive(
    app: &Shared,
    joined: &Joined,
    pass: &Pass,
    slowed: Option<&str>,
    socket: WebSocket,
) -> End {
    let (mut sink, stream) = socket.split();
    let mut stopping = app.stopping.clone();
    let end = tokio::select! {
        end = joined.ended() => End::Ended(end),
        _ = stopping.wait_for(|stopping| *stopping) => End::Stopping,
        end = read(app, joined, pass, slowed, stream) => end,
        end = write(joined, &mut sink) => end,
        end = keep_time(app, joined, pass) => end,
    };
    let last = async {
        while let Some(frame) = joined.next_frame() {
            if sink.send(Message::Binary(frame.into())).await.is_err() {
                return;
            }
        }
        if let Some(frame) = end.close_frame() {
            let _ = sink.send(Message::Close(Some(frame))).await;
        }
    };
    if end != End::Gone {
        let _ = timeout(FAREWELL, last).await;
    }
    end
}

async fn read(
    app: &Shared,
    joined: &Joined,
    pass: &Pass,
    slowed: Option<&str>,
    mut stream: impl Stream<Item = Result<Message, axum::Error>> + Unpin,
) -> End {
    let mut chatter = Chatter::new(Instant::now());
    loop {
        let Ok(message) = timeout(patience(joined), stream.next()).await else {
            return End::Silent;
        };
        let bytes = match message {
            Some(Ok(Message::Binary(bytes))) => bytes,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {
                if chatter.allows(Instant::now()) {
                    continue;
                }
                return End::Noisy;
            }
            Some(Ok(Message::Text(_))) => return End::Broken,
            Some(Ok(Message::Close(Some(frame))))
                if frame.code == CLOSE_UNLINKED && matches!(pass, Pass::Machine(_)) =>
            {
                return End::Unlinked;
            }
            Some(Ok(Message::Close(_)) | Err(_)) | None => return End::Gone,
        };
        if let Some(account) = slowed {
            // Not reading is the brake: the other end fills its socket and waits.
            let wait = app.throttle.take(account, bytes.len(), Instant::now());
            // Even a sleep of no time waits for the next tick of the timer.
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
        }
        match joined.receive(&bytes) {
            Ok(None) => {}
            Ok(Some(absent)) => {
                let code = match has_machine(app, pass, absent.machine).await {
                    Ok(true) => CloseCode::Offline,
                    Ok(false) => CloseCode::NotFound,
                    Err(error) => {
                        tracing::error!("cannot look a machine up: {error:#}");
                        CloseCode::Busy
                    }
                };
                joined.refuse(absent.circuit, code);
            }
            Err(fault) => {
                tracing::debug!("socket refused: {fault}");
                return End::Broken;
            }
        }
    }
}

async fn has_machine(app: &Shared, pass: &Pass, machine: String) -> anyhow::Result<bool> {
    let Pass::Session(token) = pass else {
        return Ok(false);
    };
    match app.store.visit(token.clone(), now()).await? {
        Some(visit) => app.store.has_machine(visit.account.id, machine).await,
        None => Ok(false),
    }
}

async fn write(joined: &Joined, sink: &mut (impl Sink<Message> + Unpin)) -> End {
    loop {
        let Some(frame) = joined.next_frame() else {
            joined.has_work().await;
            continue;
        };
        match timeout(patience(joined), sink.send(Message::Binary(frame.into()))).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => return End::Gone,
            Err(_) => return End::Silent,
        }
    }
}

/// How long the other end may say nothing. A phone in the background asks for few pings, and is
/// given that much more time.
fn patience(joined: &Joined) -> Duration {
    let pace = *joined.pace.borrow();
    SILENCE.max(pace * 2 + Duration::from_secs(5))
}

/// Pings, and looks again whether the other end may be here. The first look is at once: it
/// may have lost that right just before it joined.
async fn keep_time(app: &Shared, joined: &Joined, pass: &Pass) -> End {
    let mut pace = joined.pace.clone();
    let next = |pace: &tokio::sync::watch::Receiver<Duration>| Instant::now() + *pace.borrow();
    let mut ping = next(&pace);
    let mut looks = interval_at(Instant::now(), RECHECK);
    looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = sleep_until(ping) => {
                joined.ping();
                ping = next(&pace);
            }
            Ok(()) = pace.changed() => ping = next(&pace),
            _ = looks.tick() => match barred(app, pass).await {
                Ok(None) => {}
                Ok(Some(why)) => return End::Ended(why),
                Err(error) => tracing::error!("cannot look a session up: {error:#}"),
            },
        }
    }
}

/// Why the other end may not be here any more, if so.
async fn barred(app: &Shared, pass: &Pass) -> anyhow::Result<Option<Ending>> {
    Ok(match pass {
        Pass::Machine(token) => match app.store.machine_seen(token.clone(), now()).await? {
            Seen::Machine(_) => None,
            Seen::Disabled => Some(Ending::Disabled),
            Seen::Unknown => Some(Ending::NotAllowed),
        },
        Pass::Session(token) => match app.store.visit(token.clone(), now()).await? {
            Some(_) => None,
            None => Some(Ending::NotAllowed),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_our_own_agents_only() {
        let version = |agent: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::USER_AGENT, agent.parse().unwrap());
            version(&headers)
        };
        assert_eq!(version("rustycrew/0.2.0").as_deref(), Some("0.2.0"));
        assert_eq!(version("rustycrew/"), None);
        assert_eq!(version("curl/8"), None);
        let long = version(&format!("rustycrew/{}", "1".repeat(99)));
        assert_eq!(long.unwrap().len(), MAX_VERSION);
        assert_eq!(super::version(&HeaderMap::new()), None);
    }
}

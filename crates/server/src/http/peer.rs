//! `GET /peer`: the encrypted link of `docs/CONNECT.md`, on a WebSocket of its own.
//!
//! `rustycrew-peer` holds the protocol and knows neither sockets nor time. Here a [`Port`]
//! guards its link, [`run`] drives it over a socket, and each circuit is a task of its own (see
//! [`circuit`]) that does for its device what a WebSocket does for a browser.

mod asked;
mod circuit;
mod port;
mod requests;
mod tally;
mod watch;

pub(super) use requests::Carried;

use super::{Failure, Web, calls::every, origin};
use crate::{auth::network_of, util::random_bytes};
use axum::{
    extract::{
        ConnectInfo, State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::Response,
};
use futures_util::{Sink, SinkExt, Stream, StreamExt, future::ready};
use port::{Asked, Port};
use rustycrew_peer::{
    CloseCode, Greeting, HANDSHAKE_TIME, HEADER, LinkError, MAX_PAYLOAD, MAX_UNFINISHED,
    PING_EVERY, SILENCE, Versions,
};
use rustycrew_proto::{DeviceId, ErrorCode};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tally::{Share, Tally};
use tokio::{
    sync::mpsc,
    task::JoinSet,
    time::{Instant, sleep_until, timeout},
};

pub(crate) const MAX_FRAME: usize = HEADER + MAX_PAYLOAD;
/// Bytes of messages that one device may have on their way in, over all its connections.
const MAX_HELD: usize = 16 * 1024 * 1024;
/// Unfinished handshakes of all who come through one proxy on this machine.
pub(super) const MAX_THROUGH_PROXY: usize = 64;
/// How often a link that this machine dialled looks at the clocks, how far they may differ, and
/// how long the other end may then take to answer.
const CLOCK_LOOKS: Duration = Duration::from_secs(5);
const CLOCK_DRIFT: Duration = Duration::from_secs(15);
const AFTER_SLEEP: Duration = Duration::from_secs(3);
/// How long the last frames may take to leave.
const FAREWELL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug)]
pub(super) struct Timing {
    /// For one handshake, and for a socket on which no device is connected.
    pub handshake: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            handshake: HANDSHAKE_TIME,
        }
    }
}

/// What all links of this server count together.
pub(super) struct Peers {
    /// Random, one per start of the server.
    instance: [u8; 16],
    /// Unfinished handshakes of each address.
    unfinished: Tally<IpAddr>,
    /// The same of the proxies on this machine, whoever is behind them.
    proxied: Tally<IpAddr>,
    held: Tally<DeviceId>,
}

impl Default for Peers {
    fn default() -> Self {
        Self {
            instance: random_bytes(),
            unfinished: Tally::new(MAX_UNFINISHED),
            proxied: Tally::new(MAX_THROUGH_PROXY),
            held: Tally::new(MAX_HELD),
        }
    }
}

/// What an unfinished handshake takes until it is done.
pub(super) struct Place {
    of_visitor: Share<IpAddr>,
    of_proxy: Option<Share<IpAddr>>,
}

impl Place {
    /// Changes how many handshakes it stands for. False when that is too many.
    fn set(&mut self, unfinished: usize) -> bool {
        let fits = self.of_visitor.set(unfinished);
        self.of_proxy
            .as_mut()
            .is_none_or(|share| share.set(unfinished))
            && fits
    }
}

impl Peers {
    /// Counts a visitor by its address. Behind a proxy or a tunnel on this machine everybody has
    /// the same one, so the one that the proxy says is taken, and all of its visitors are counted
    /// together too: a proxy that passes headers on unread lets them invent addresses.
    fn place(&self, peer: IpAddr, headers: &HeaderMap) -> Option<Place> {
        let forwarded = peer
            .to_canonical()
            .is_loopback()
            .then(|| forwarded_for(headers))
            .flatten();
        let of_proxy = match forwarded {
            Some(_) => Some(self.proxied.join(network_of(peer), 1)?),
            None => None,
        };
        let visitor = network_of(forwarded.unwrap_or(peer));
        Some(Place {
            of_visitor: self.unfinished.join(visitor, 1)?,
            of_proxy,
        })
    }

    fn greeting(&self) -> Greeting {
        Greeting {
            versions: Versions::CURRENT,
            instance: self.instance,
            ping_every: PING_EVERY.as_secs() as u16,
        }
    }
}

/// Whom the nearest proxy was reached by: each adds an address at the right. Some add a port.
fn forwarded_for(headers: &HeaderMap) -> Option<IpAddr> {
    let all = headers.get_all("x-forwarded-for");
    let last = all.iter().next_back()?.to_str().ok()?;
    let last = last.rsplit(',').next()?.trim();
    let socket = || last.parse().map(|socket: SocketAddr| socket.ip());
    last.parse().or_else(|_| socket()).ok()
}

pub(super) async fn upgrade(
    State(web): State<Web>,
    ConnectInfo(address): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, Failure> {
    // Browsers do not apply the same-origin policy to WebSockets, and always say the origin.
    if let Some(origin) = origin(&headers) {
        tracing::debug!(origin, "encrypted link refused to a web page");
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            ErrorCode::Forbidden,
            "This address is for the RustyCrew app, not for web pages.",
        ));
    }
    // Before the upgrade: a socket that says nothing counts too.
    let place = web.peers.place(address.ip(), &headers);
    let place = place.ok_or_else(|| {
        Failure::new(
            StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::Conflict,
            "Too many connections from this address are still being set up. Try again in 10 seconds.",
        )
    })?;
    Ok(upgrade
        .max_message_size(MAX_FRAME)
        .max_frame_size(MAX_FRAME)
        .on_upgrade(async move |socket| {
            let (port, asked) = Port::accept(&web, place);
            serve(&web, port, asked, socket).await;
        }))
}

/// Carries the clients that reach this machine through a server it dialled.
pub(crate) struct Carrier(Web);

impl Carrier {
    pub fn new(web: &Web) -> Self {
        Self(web.clone())
    }

    /// Until the socket or the server ends. `greeted` is called once the other end answered.
    pub async fn carry<S, K>(&self, stream: S, sink: &mut K, greeted: impl FnOnce()) -> Ending
    where
        S: Stream<Item = Arrival> + Unpin,
        K: Sink<Vec<u8>> + Unpin,
    {
        let (port, asked) = Port::dial(&self.0);
        let running = run(&self.0, &port, asked, stream, sink);
        tokio::pin!(running);
        tokio::select! {
            end = &mut running => return end,
            () = port.greeted() => greeted(),
        }
        running.await
    }

    /// Resolves when this server stops.
    pub async fn stopped(&self) {
        super::until(self.0.stopping.clone()).await;
    }
}

async fn serve(
    web: &Web,
    port: Arc<Port>,
    asked: mpsc::UnboundedReceiver<Asked>,
    socket: WebSocket,
) {
    let (sink, stream) = socket.split();
    let stream = stream.map(|message| match message {
        Ok(Message::Binary(bytes)) => Arrival::Frame(bytes.into()),
        Ok(Message::Ping(_) | Message::Pong(_)) => Arrival::Life,
        Ok(Message::Text(_)) => Arrival::Noise,
        Ok(Message::Close(_)) | Err(_) => Arrival::End,
    });
    let mut frames = sink.with(|message| ready(Ok::<_, axum::Error>(message)));
    let end = {
        let mut binary = (&mut frames)
            .with(|frame: Vec<u8>| ready(Ok::<_, axum::Error>(Message::Binary(frame.into()))));
        run(web, &port, asked, stream, &mut binary).await
    };
    tracing::debug!(?end, "encrypted link ended");
    if let Some(frame) = end.close_frame() {
        let _ = timeout(FAREWELL, frames.send(Message::Close(Some(frame)))).await;
    }
}

/// What a socket gives.
pub(crate) enum Arrival {
    Frame(Vec<u8>),
    /// A sign of life without content.
    Life,
    /// Something that this protocol does not send.
    Noise,
    End,
}

/// Why a whole link ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    Gone,
    Stopping,
    Silent,
    /// No device was connected for too long.
    Idle,
    /// The other end broke the protocol.
    Broken,
    /// No version fits both ends.
    Versions {
        /// The other end is the one to update.
        they_are_old: bool,
    },
}

impl Ending {
    fn close_frame(self) -> Option<CloseFrame> {
        let (code, reason) = match self {
            Self::Gone => return None,
            Self::Stopping => (1001, "The server is stopping."),
            Self::Broken | Self::Versions { .. } => {
                (1002, "This is not the protocol of this server.")
            }
            Self::Silent => (4408, "No sign of life from the client."),
            Self::Idle => (4408, "No device connected in time."),
        };
        Some(CloseFrame {
            code,
            reason: reason.into(),
        })
    }
}

/// Drives a link over its socket until one of them ends, then says goodbye to its circuits.
async fn run<S, K>(
    web: &Web,
    port: &Arc<Port>,
    asked: mpsc::UnboundedReceiver<Asked>,
    stream: S,
    sink: &mut K,
) -> Ending
where
    S: Stream<Item = Arrival> + Unpin,
    K: Sink<Vec<u8>> + Unpin,
{
    let mut stopping = web.stopping.clone();
    let end = tokio::select! {
        _ = stopping.wait_for(|stopping| *stopping) => Ending::Stopping,
        end = read(port, stream) => end,
        end = write(port, sink) => end,
        end = keep_time(port, web.timing.peer) => end,
        end = host(web, port, asked) => end,
    };
    // The tasks of the circuits ended with `host`.
    port.close_all(CloseCode::Done);
    if end != Ending::Gone {
        let last = async {
            while let Some(frame) = port.next_frame() {
                if sink.send(frame).await.is_err() {
                    return;
                }
            }
        };
        let _ = timeout(FAREWELL, last).await;
    }
    end
}

/// One task for each circuit. They end with the link.
async fn host(web: &Web, port: &Arc<Port>, mut asked: mpsc::UnboundedReceiver<Asked>) -> Ending {
    let mut circuits = JoinSet::new();
    loop {
        tokio::select! {
            asked = asked.recv() => match asked {
                Some(asked) => {
                    circuits.spawn(circuit::serve(web.clone(), port.clone(), asked));
                }
                None => return Ending::Gone,
            },
            Some(ended) = circuits.join_next() => if let Err(error) = ended {
                tracing::error!("a circuit failed: {error}");
            },
        }
    }
}

async fn read(port: &Port, mut stream: impl Stream<Item = Arrival> + Unpin) -> Ending {
    loop {
        match timeout(silence(port.pace()), stream.next()).await {
            Err(_) => return Ending::Silent,
            Ok(None | Some(Arrival::End)) => return Ending::Gone,
            Ok(Some(Arrival::Life)) => port.heard(),
            Ok(Some(Arrival::Noise)) => return Ending::Broken,
            Ok(Some(Arrival::Frame(frame))) => {
                port.heard();
                if let Err(error) = port.act(|link| link.receive(&frame)) {
                    tracing::debug!("encrypted link refused: {error}");
                    return match error {
                        LinkError::Versions { ours, theirs } => Ending::Versions {
                            they_are_old: theirs.newest < ours.oldest,
                        },
                        _ => Ending::Broken,
                    };
                }
            }
        }
    }
}

/// A frame is chosen and encrypted only once the one before it was taken.
async fn write(port: &Port, sink: &mut (impl Sink<Vec<u8>> + Unpin)) -> Ending {
    loop {
        let Some(frame) = port.next_frame() else {
            port.has_work().await;
            continue;
        };
        match timeout(silence(port.pace()), sink.send(frame)).await {
            Ok(Ok(())) => port.frame_left(),
            Ok(Err(_)) => return Ending::Gone,
            Err(_) => return Ending::Silent,
        }
    }
}

/// How long the other end may say nothing, when it is pinged every `pace`. A phone in the
/// background asks for few pings, and is given that much more time.
fn silence(pace: Duration) -> Duration {
    SILENCE.max(pace * 2 + Duration::from_secs(5))
}

/// Pings, closes an accepted socket on which no device is connected, and a dialled one that did
/// not survive the sleep of this machine.
async fn keep_time(port: &Port, timing: Timing) -> Ending {
    let mut paces = port.paces();
    let mut ping = Instant::now() + port.pace();
    let mut looks = every(timing.handshake / 10);
    let mut busy = Instant::now();
    let mut clocks = Clocks::now();
    let mut clock_looks = every(CLOCK_LOOKS);
    loop {
        tokio::select! {
            () = sleep_until(ping) => {
                port.act(|link| link.ping(None));
                ping = Instant::now() + port.pace();
            }
            Ok(()) = paces.changed() => ping = Instant::now() + port.pace(),
            _ = clock_looks.tick(), if port.is_dialled() => {
                if clocks.slept() && !port.answers(AFTER_SLEEP).await {
                    return Ending::Silent;
                }
            }
            _ = looks.tick(), if !port.is_dialled() => {
                if port.has_open_circuit() {
                    busy = Instant::now();
                } else if busy.elapsed() >= timing.handshake {
                    return Ending::Idle;
                }
            }
        }
    }
}

/// The time of day goes on while the machine sleeps, and the other clock does not. Where it does
/// too, the silence is long enough by itself.
struct Clocks {
    wall: SystemTime,
    awake: Instant,
}

impl Clocks {
    fn now() -> Self {
        Self {
            wall: SystemTime::now(),
            awake: Instant::now(),
        }
    }

    /// Whether the machine slept since the last look.
    fn slept(&mut self) -> bool {
        let now = Self::now();
        let wall = now.wall.duration_since(self.wall).unwrap_or_default();
        let awake = now.awake.duration_since(self.awake);
        *self = now;
        wall > awake + CLOCK_DRIFT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_that_asks_for_few_pings_may_be_silent_for_longer() {
        let silence = |seconds| silence(Duration::from_secs(seconds)).as_secs();
        assert_eq!(silence(5), 45);
        assert_eq!(silence(20), 45);
        assert_eq!(silence(240), 485);
    }

    #[test]
    fn sleep_shows_as_a_jump_of_the_time_of_day() {
        let mut clocks = Clocks::now();
        assert!(!clocks.slept());
        clocks.wall -= CLOCK_DRIFT - Duration::from_secs(1);
        assert!(!clocks.slept());
        clocks.wall -= CLOCK_DRIFT + Duration::from_secs(1);
        assert!(clocks.slept());
        assert!(!clocks.slept(), "only once");
        // Somebody set the clock back.
        clocks.wall += Duration::from_secs(3600);
        assert!(!clocks.slept());
    }
}

//! One client's WebSocket. Reading and writing run side by side, so a slow network never
//! delays a keystroke.

use super::{
    Failure, Web,
    calls::{Calls, End, Outgoing, Outlet, Registration, Reply, Writer, every},
    origin, peer, same_origin,
};
use crate::{
    auth::{Auth, Identity},
    hub::{ClientId, Hub},
};
use axum::{
    extract::{
        ConnectInfo, State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::HeaderMap,
    response::Response,
};
use futures_util::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use rustycrew_proto::{Device, ServerFrame};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    sync::mpsc,
    time::{Interval, timeout},
};

/// Large enough for the longest message and for files edited in the browser.
const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub(super) struct Timing {
    ping: Duration,
    /// A client that sends nothing for this long, not even a pong, is gone.
    silence: Duration,
    /// How often an open socket checks that its session is still valid, and keeps it so.
    pub renew: Duration,
    pub peer: peer::Timing,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            ping: Duration::from_secs(20),
            silence: Duration::from_secs(60),
            renew: Duration::from_secs(10 * 60),
            peer: peer::Timing::default(),
        }
    }
}

#[cfg(test)]
impl Timing {
    pub(super) fn quick(ping: Duration, silence: Duration) -> Self {
        Self {
            ping,
            silence,
            ..Self::default()
        }
    }
}

fn close_frame(end: End) -> Option<CloseFrame> {
    let (code, reason) = match end {
        End::Gone => return None,
        End::Stopping => (1001, "The server is stopping."),
        End::Garbled => (1002, "Every message must be a JSON call."),
        End::TooLarge => (1009, "This message is too large."),
        End::Failed => (1011, "The server could not read its data."),
        End::Revoked => (4401, "This device is no longer paired."),
        End::Barred => (1008, "This machine takes no browsers through Connect."),
        End::Changed => (1012, "What this device may do has changed."),
        End::Silent => (4408, "No sign of life from the client."),
    };
    Some(CloseFrame {
        code,
        reason: reason.into(),
    })
}

pub(super) async fn upgrade(
    State(web): State<Web>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, Failure> {
    // Browsers do not apply the same-origin policy to WebSockets.
    if !same_origin(&headers) {
        tracing::debug!(origin = ?origin(&headers), "WebSocket refused");
        return Err(Failure::wrong_origin());
    }
    let device = Auth::device(&web.app, &headers)
        .await
        .ok_or_else(Failure::unpaired)?;
    Ok(upgrade
        .max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| {
            let local = super::locality::on_this_machine(peer.ip(), &headers);
            serve(web, device, headers, local, socket)
        }))
}

async fn serve(web: Web, device: Device, headers: HeaderMap, local: bool, socket: WebSocket) {
    let (registration, frames) = Registration::new(&web.app);
    let client = registration.client;
    if local {
        web.app.hub.mark_local(client);
    }
    let identity = Identity::Headers(headers);
    let session = Auth::socket_opened(&web.app, &device.id, client, identity);
    let (mut sink, stream) = socket.split();

    let end = match session.check().await {
        // Revoked between the check of the upgrade and its registration
        Err(end) => end,
        Ok(device) => {
            let calls = Calls::new(&web, client, device, session);
            talk(calls, frames, &mut sink, stream).await
        }
    };
    tracing::debug!(client = client.0, ?end, "client disconnected");
    if let Some(frame) = close_frame(end) {
        let closing = sink.send(Message::Close(Some(frame)));
        let _ = timeout(Duration::from_secs(1), closing).await;
    }
}

async fn talk(
    (calls, replies): (Arc<Calls>, mpsc::UnboundedReceiver<Reply>),
    frames: mpsc::Receiver<ServerFrame>,
    sink: &mut SplitSink<WebSocket, Message>,
    stream: SplitStream<WebSocket>,
) -> End {
    let timing = calls.web.timing;
    let mut writer = Writer {
        calls: &calls,
        outlet: Socket {
            sink,
            ping: every(timing.ping),
            silence: timing.silence,
            hub: &calls.web.app.hub,
            client: calls.client,
        },
    };
    let mut stopping = calls.web.stopping.clone();
    tokio::select! {
        // Revocation first: neither a blocked write nor waiting messages may delay it.
        biased;
        end = calls.session.cut() => end,
        _ = stopping.wait_for(|stopping| *stopping) => End::Stopping,
        end = writer.run(frames, replies) => end,
        end = read(&calls, stream, timing.silence) => end,
    }
}

async fn read(calls: &Arc<Calls>, mut stream: SplitStream<WebSocket>, silence: Duration) -> End {
    loop {
        let slot = match calls.slot().await {
            Ok(slot) => slot,
            Err(end) => return end,
        };
        let text = loop {
            match timeout(silence, stream.next()).await {
                Err(_) => return End::Silent,
                Ok(None | Some(Ok(Message::Close(_)))) => return End::Gone,
                Ok(Some(Ok(Message::Text(text)))) => break text,
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
                Ok(Some(Ok(Message::Binary(_)))) => return End::Garbled,
                Ok(Some(Err(error))) => return read_error(&error),
            }
        };
        if let Err(end) = calls.hear(text.as_bytes(), slot) {
            return end;
        }
    }
}

fn read_error(error: &axum::Error) -> End {
    // axum hides the kind of the error, but not its text.
    let source = std::error::Error::source(error).map(ToString::to_string);
    if source.is_some_and(|text| text.contains("too long") || text.contains("too large")) {
        End::TooLarge
    } else {
        End::Gone
    }
}

struct Socket<'a> {
    sink: &'a mut SplitSink<WebSocket, Message>,
    ping: Interval,
    silence: Duration,
    hub: &'a Hub,
    client: ClientId,
}

impl Socket<'_> {
    async fn send_message(&mut self, message: Message) -> Result<(), End> {
        match timeout(self.silence, self.sink.send(message)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(End::Gone),
            Err(_) => Err(End::Silent),
        }
    }
}

impl Outlet for Socket<'_> {
    const MAX_FRAME: usize = usize::MAX;

    /// The slot goes back once the frame is written, so that answers nobody reads do not
    /// pile up.
    async fn send(&mut self, frame: Outgoing) -> Result<(), End> {
        self.hub.set_writing(self.client, true);
        let sent = self.send_message(Message::text(frame.text)).await;
        self.hub.set_writing(self.client, false);
        sent?;
        drop(frame.slot);
        Ok(())
    }

    fn has_room(&self) -> bool {
        true
    }

    async fn due(&mut self) {
        self.ping.tick().await;
    }

    async fn attend(&mut self) -> Result<(), End> {
        self.send_message(Message::Ping(Default::default())).await
    }
}

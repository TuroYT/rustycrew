//! A socket and the link inside it, with the times that both ends must keep.

use crate::{error::CoreError, socket::Socket};
use futures_util::{
    SinkExt, StreamExt,
    future::poll_fn,
    stream::{SplitSink, SplitStream},
};
use rustycrew_peer::{
    Circuit, CloseCode, Goal, Greeting, Link, LinkError, LinkEvent, Misuse, PING_EVERY, SILENCE,
    Side, Versions,
};
use std::time::Duration;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::tungstenite::{Bytes, Message};

/// How long a machine may take to answer when the phone has just woken up.
const WAKE_PATIENCE: Duration = Duration::from_secs(3);
/// How long the last frames may take to leave.
const FAREWELL: Duration = Duration::from_secs(1);

/// Why a socket is of no use any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lost {
    /// Closed, cut, or silent for too long.
    Dropped,
    Versions {
        ours: Versions,
        theirs: Versions,
    },
}

impl Lost {
    pub fn at(self, place: &str) -> CoreError {
        match self {
            Self::Dropped => CoreError::Dropped(place.to_owned()),
            Self::Versions { ours, theirs } => CoreError::versions(ours, theirs, place),
        }
    }
}

#[derive(Debug)]
pub(crate) enum Step {
    Event(LinkEvent),
    /// Everything that could leave has left: there is room for more of an upload.
    Room,
}

pub(crate) struct Wire {
    link: Link,
    sink: SplitSink<Socket, Message>,
    stream: SplitStream<Socket>,
    /// The link may have frames to send.
    pending: bool,
    /// Frames were given to the socket and not flushed.
    unflushed: bool,
    /// Frames left since the last [`Step::Room`].
    sent: bool,
    ping_every: Duration,
    next_ping: Instant,
    dies_at: Instant,
}

impl Wire {
    pub fn new(socket: Socket, instance: [u8; 16]) -> Self {
        let greeting = Greeting {
            versions: Versions::CURRENT,
            instance,
            ping_every: PING_EVERY.as_secs() as u16,
        };
        let (sink, stream) = socket.split();
        let now = Instant::now();
        Self {
            link: Link::dial(Side::Client, greeting),
            sink,
            stream,
            pending: true,
            unflushed: false,
            sent: false,
            ping_every: PING_EVERY,
            next_ping: now + PING_EVERY,
            dies_at: now + SILENCE,
        }
    }

    pub fn open(&mut self, goal: Goal) -> Result<u32, Misuse> {
        self.link.open(goal, "")
    }

    pub fn circuit(&mut self, circuit: u32) -> Result<&mut Circuit, Misuse> {
        self.link.circuit(circuit)
    }

    pub fn close_circuit(&mut self, circuit: u32) {
        self.link.close(circuit, CloseCode::Done);
    }

    /// Asks for a sign of life now: the phone may have slept, or changed network.
    pub fn check(&mut self) {
        self.link.ping(None);
        self.dies_at = self.dies_at.min(Instant::now() + WAKE_PATIENCE);
    }

    /// The next thing to handle. Nothing is lost when this is dropped before it ends.
    pub async fn step(&mut self) -> Result<Step, Lost> {
        // The caller may have asked something of the link since the last step.
        self.pending = true;
        loop {
            if let Some(event) = self.link.poll_event() {
                self.heed(&event);
                return Ok(Step::Event(event));
            }
            let alarm = self.next_ping.min(self.dies_at);
            tokio::select! {
                message = self.stream.next() => self.take(message)?,
                free = poll_fn(|cx| if self.pending {
                    self.sink.poll_ready_unpin(cx)
                } else {
                    self.sink.poll_flush_unpin(cx)
                }), if self.pending || self.unflushed => {
                    free.map_err(|_| Lost::Dropped)?;
                    if !self.pending {
                        self.unflushed = false;
                    } else if self.send_one()? {
                        return Ok(Step::Room);
                    }
                }
                () = sleep_until(alarm) => self.on_alarm()?,
            }
        }
    }

    /// Returns whether the link just ran out of frames.
    fn send_one(&mut self) -> Result<bool, Lost> {
        let Some(frame) = self.link.poll_frame() else {
            self.pending = false;
            return Ok(std::mem::take(&mut self.sent));
        };
        self.sink
            .start_send_unpin(Message::Binary(frame.into()))
            .map_err(|_| Lost::Dropped)?;
        self.sent = true;
        self.unflushed = true;
        Ok(false)
    }

    fn take(
        &mut self,
        message: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
    ) -> Result<(), Lost> {
        let message = message.and_then(Result::ok).ok_or(Lost::Dropped)?;
        self.dies_at = Instant::now() + SILENCE.max(self.ping_every * 2);
        match message {
            Message::Binary(bytes) => self.receive(&bytes),
            Message::Ping(_) | Message::Pong(_) => Ok(()),
            _ => Err(Lost::Dropped),
        }
    }

    fn receive(&mut self, bytes: &Bytes) -> Result<(), Lost> {
        self.pending = true;
        self.link.receive(bytes).map_err(|error| match error {
            LinkError::Versions { ours, theirs } => Lost::Versions { ours, theirs },
            LinkError::Frame(_) | LinkError::Protocol(_) => Lost::Dropped,
        })
    }

    fn on_alarm(&mut self) -> Result<(), Lost> {
        let now = Instant::now();
        if now >= self.dies_at {
            return Err(Lost::Dropped);
        }
        if now >= self.next_ping {
            self.next_ping = now + self.ping_every;
            self.pending = true;
            self.link.ping(None);
        }
        Ok(())
    }

    /// Follows how often the machine wants to be pinged.
    fn heed(&mut self, event: &LinkEvent) {
        let every = match event {
            LinkEvent::Greeted(greeting) => greeting.ping_every,
            LinkEvent::PingEvery(every) => *every,
            _ => return,
        };
        self.ping_every = Duration::from_secs(every.into());
        self.next_ping = Instant::now() + self.ping_every;
    }

    /// Sends what is left, such as the end of a circuit, then closes the socket.
    pub async fn finish(mut self) {
        let _ = timeout(FAREWELL, async {
            while let Some(frame) = self.link.poll_frame() {
                self.sink.send(Message::Binary(frame.into())).await?;
            }
            self.sink.close().await
        })
        .await;
    }
}

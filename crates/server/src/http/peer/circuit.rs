//! One client of a link: its handshake, then its calls, changes and requests.

use super::{
    super::{
        Web,
        calls::{Calls, End, Outgoing, Outlet, Registration, Writer},
    },
    port::{Asked, LANE_ROOM, Port, Queued},
    requests::Requests,
    watch::Watch,
};
use crate::{
    auth::{Auth, Identity, Session, Stranger},
    util::first_chars,
};
use rustycrew_peer::{
    CloseCode, DeviceKey, Event, Lane, MAX_ABOUT, MAX_MESSAGE, OpenRequest, Refusal,
};
use rustycrew_proto::{Device, RpcError, ServerFrame, WATCH};
use std::{collections::VecDeque, future::pending, sync::Arc};
use tokio::{sync::mpsc, time::timeout};

/// Frames kept while the main lane is full, before the hub counts them. As many as it keeps.
const MAX_PENDING: usize = crate::hub::CLIENT_BUFFER;

/// Closes the circuit if its task ends in any way that does not say how.
struct Seated {
    port: Arc<Port>,
    number: u32,
}

impl Drop for Seated {
    fn drop(&mut self) {
        self.port.leave(self.number, |link| {
            link.close(self.number, CloseCode::Done);
        });
    }
}

pub(super) async fn serve(web: Web, port: Arc<Port>, asked: Asked) {
    let Asked {
        number,
        request,
        mut events,
        queued,
    } = asked;
    let seated = Seated {
        port: port.clone(),
        number,
    };
    let greeting = shake_hands(&web, &seated, &request, &mut events);
    let member = match timeout(web.timing.peer.handshake, greeting).await {
        Ok(Ok(member)) => member,
        Ok(Err(turned)) => return turned.tell(&seated),
        Err(_) => return Turned::Closed(CloseCode::Timeout).tell(&seated),
    };
    let client = member.registration.client;
    let end = talk(&web, &seated, member, events, queued).await;
    tracing::debug!(client = client.0, ?end, "encrypted client disconnected");
    match end {
        End::Gone => {}
        End::Revoked => Turned::Away(Refusal::NotApproved).tell(&seated),
        End::Barred => Turned::Away(Refusal::NotAllowed).tell(&seated),
        End::Garbled | End::TooLarge => Turned::Closed(CloseCode::Protocol).tell(&seated),
        End::Stopping | End::Silent | End::Failed | End::Changed => {
            Turned::Closed(CloseCode::Done).tell(&seated);
        }
    }
}

/// How a circuit ends by the will of this machine.
enum Turned {
    /// Said inside the session, where a relay cannot forge it.
    Away(Refusal),
    Closed(CloseCode),
}

impl Turned {
    fn tell(self, seated: &Seated) {
        let number = seated.number;
        seated.port.leave(number, |link| match self {
            Self::Closed(code) => link.close(number, code),
            Self::Away(refusal) => {
                // Fails only when the circuit is gone, and nobody is left to tell.
                let _ = link
                    .circuit(number)
                    .and_then(|circuit| circuit.refuse(refusal));
            }
        });
    }
}

/// The client may try again: nothing was decided about its device.
impl From<RpcError> for Turned {
    fn from(_: RpcError) -> Self {
        Self::Closed(CloseCode::Busy)
    }
}

impl From<Stranger> for Turned {
    fn from(stranger: Stranger) -> Self {
        match stranger {
            Stranger::Unknown => Self::Away(Refusal::NotApproved),
            Stranger::Barred => Self::Away(Refusal::NotAllowed),
            Stranger::Failed(error) => error.into(),
        }
    }
}

/// An approved device whose streams are open.
struct Member {
    /// It only wants to be told what needs the user.
    watches: bool,
    device: Device,
    session: Session,
    registration: Registration,
    frames: mpsc::Receiver<ServerFrame>,
}

async fn shake_hands(
    web: &Web,
    seated: &Seated,
    request: &OpenRequest,
    events: &mut mpsc::UnboundedReceiver<Event>,
) -> Result<Member, Turned> {
    let codes = if request.needs_codes() {
        Auth::candidates(&web.app).await?
    } else {
        Vec::new()
    };
    let gone = || Turned::Closed(CloseCode::Done);
    seated
        .port
        .act(|link| link.answer(seated.number, &web.app.machine, codes))
        .map_err(|_| gone())?;
    loop {
        match events.recv().await {
            Some(Event::Proven {
                device,
                about,
                code,
            }) => {
                let watches = code.is_none() && about == WATCH.as_bytes();
                let known = recognise(web, &device, &about, code).await?;
                return enter(web, seated, device, known, watches).await;
            }
            Some(Event::Failed(fault)) => {
                tracing::debug!("encrypted handshake refused: {fault}");
                return Err(gone());
            }
            Some(Event::Closed(_)) | None => return Err(gone()),
            Some(_) => {}
        }
    }
}

/// The device of a key that has just signed the handshake.
async fn recognise(
    web: &Web,
    key: &DeviceKey,
    about: &[u8],
    code: Option<String>,
) -> Result<Device, Turned> {
    let Some(code) = code else {
        return Ok(Auth::identify(&web.app, &Identity::Key(*key)).await?);
    };
    let about = String::from_utf8_lossy(about);
    match Auth::pair_key(&web.app, &code, key, &about).await {
        Err(Stranger::Unknown) => Err(Turned::Away(Refusal::CodeGone)),
        paired => Ok(paired?),
    }
}

async fn enter(
    web: &Web,
    seated: &Seated,
    key: DeviceKey,
    device: Device,
    watches: bool,
) -> Result<Member, Turned> {
    let (registration, frames) = Registration::new(&web.app);
    let client = registration.client;
    let session = Auth::socket_opened(&web.app, &device.id, client, Identity::Key(key));
    // It may have been revoked, or got another access, just before it was registered.
    let device = session.check().await.map_err(|end| match end {
        End::Revoked => Turned::Away(Refusal::NotApproved),
        End::Barred => Turned::Away(Refusal::NotAllowed),
        _ => Turned::Closed(CloseCode::Busy),
    })?;
    let held = web.peers.held.join(device.id.clone(), 0);
    let held = held.ok_or(Turned::Closed(CloseCode::Busy))?;
    // In bytes, for the longest characters.
    let name = first_chars(&web.app.config.server_name, MAX_ABOUT / 4);
    if !seated.port.admit(seated.number, name, client, held) {
        return Err(Turned::Closed(CloseCode::Done));
    }
    Ok(Member {
        watches,
        device,
        session,
        registration,
        frames,
    })
}

async fn talk(
    web: &Web,
    seated: &Seated,
    member: Member,
    events: mpsc::UnboundedReceiver<Event>,
    queued: Queued,
) -> End {
    let Member {
        watches,
        device,
        session,
        registration,
        frames,
    } = member;
    let mut stopping = web.stopping.clone();
    if watches {
        let watch = Watch {
            app: &web.app,
            session: &session,
            access: device.access,
            port: &seated.port,
            number: seated.number,
            renew: web.timing.renew,
        };
        return tokio::select! {
            biased;
            end = session.cut() => end,
            _ = stopping.wait_for(|stopping| *stopping) => End::Stopping,
            end = watch.run(frames, events) => end,
        };
    }
    let requests = Requests::new(web, &seated.port, seated.number, &device);
    let (calls, replies) = Calls::new(web, registration.client, device, session);
    let (messages, waiting) = mpsc::unbounded_channel();
    let mut writer = Writer {
        calls: &calls,
        outlet: Lanes {
            port: &seated.port,
            number: seated.number,
            pending: VecDeque::new(),
        },
    };
    tokio::select! {
        // Revocation first: nothing that waits may delay it.
        biased;
        end = calls.session.cut() => end,
        _ = stopping.wait_for(|stopping| *stopping) => End::Stopping,
        end = writer.run(frames, replies) => end,
        end = run_messages(&calls, waiting, &queued) => end,
        end = sort(events, messages, requests) => end,
    }
}

/// Messages wait for the calls before them; requests do not wait for messages.
async fn sort(
    mut events: mpsc::UnboundedReceiver<Event>,
    messages: mpsc::UnboundedSender<Vec<u8>>,
    mut requests: Requests,
) -> End {
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Some(Event::Message { bytes, .. }) => {
                    if messages.send(bytes).is_err() {
                        return End::Gone;
                    }
                }
                Some(Event::Failed(fault)) => {
                    tracing::debug!("encrypted client dropped: {fault}");
                    return End::Gone;
                }
                Some(Event::Closed(_)) | None => return End::Gone,
                Some(event) => requests.hear(event),
            },
            () = requests.clean() => {}
        }
    }
}

async fn run_messages(
    calls: &Arc<Calls>,
    mut messages: mpsc::UnboundedReceiver<Vec<u8>>,
    queued: &Queued,
) -> End {
    loop {
        let slot = match calls.slot().await {
            Ok(slot) => slot,
            Err(end) => return end,
        };
        let Some(message) = messages.recv().await else {
            return End::Gone;
        };
        queued.remove(&message);
        if let Err(end) = calls.hear(&message, slot) {
            return end;
        }
    }
}

/// Terminal output has a lane of its own and never waits here: the hub is told instead, and
/// skips old output. Everything else keeps its order on the main lane.
struct Lanes<'a> {
    port: &'a Port,
    number: u32,
    pending: VecDeque<Outgoing>,
}

impl Lanes<'_> {
    fn main_has_room(&self) -> bool {
        let look = |circuit: &rustycrew_peer::Circuit| circuit.waiting(Lane::Main) < LANE_ROOM;
        self.port.look(self.number, look).unwrap_or(true)
    }

    fn push(&self, lane: Lane, frame: Outgoing) -> Result<(), End> {
        self.port
            .act(|link| {
                link.circuit(self.number)?
                    .send(lane, frame.text.into_bytes())
            })
            .map_err(|_| End::Gone)
    }
}

impl Outlet for Lanes<'_> {
    const MAX_FRAME: usize = MAX_MESSAGE;

    async fn send(&mut self, frame: Outgoing) -> Result<(), End> {
        if frame.is_terminal {
            self.push(Lane::Terminals, frame)
        } else if self.pending.is_empty() && self.main_has_room() {
            self.push(Lane::Main, frame)
        } else {
            self.pending.push_back(frame);
            Ok(())
        }
    }

    fn has_room(&self) -> bool {
        self.pending.len() < MAX_PENDING
    }

    async fn due(&mut self) {
        if self.pending.is_empty() {
            return pending().await;
        }
        let has_room = |circuit: &rustycrew_peer::Circuit| circuit.waiting(Lane::Main) < LANE_ROOM;
        self.port.room(self.number, has_room).await;
    }

    async fn attend(&mut self) -> Result<(), End> {
        while self.main_has_room()
            && let Some(frame) = self.pending.pop_front()
        {
            self.push(Lane::Main, frame)?;
        }
        Ok(())
    }
}

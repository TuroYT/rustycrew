//! One link and what its circuits share. Whoever touches the link goes through [`Port::act`],
//! which hands out what came of it, so nothing waits unread inside.

use super::{Web, tally::Share};
use crate::{Shared, hub::ClientId};
use rustycrew_peer::{
    Circuit, CloseCode, Event, FRAME_COST, Lane, Link, LinkEvent, OpenRequest, PING_EVERY, Side,
};
use rustycrew_proto::DeviceId;
use std::{
    collections::HashMap,
    net::IpAddr,
    pin::pin,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Notify, mpsc, watch},
    time::timeout,
};

/// Bytes a lane takes before its writer waits. Twice what a frame of each lane needs would do:
/// this leaves room for the time a task takes to wake up.
pub(super) const LANE_ROOM: usize = 128 * 1024;

pub(super) struct Port {
    app: Shared,
    state: Mutex<State>,
    /// The link may have frames to send.
    work: Notify,
    /// A frame left, so a lane or a request may take more.
    room: Notify,
    /// How often the other end wants to be pinged.
    pace: watch::Sender<Duration>,
    asked: mpsc::UnboundedSender<Asked>,
    /// This machine opened the socket.
    dialled: bool,
    greeted: watch::Sender<bool>,
    /// Counts what arrived.
    arrivals: watch::Sender<u64>,
}

struct State {
    link: Link,
    seats: HashMap<u32, Seat>,
    /// Only for an accepted socket: one that this machine dialled has the limit of its link.
    place: Option<Share<IpAddr>>,
}

impl State {
    /// Counts the handshakes that go on, and returns whether the address may have as many.
    fn count(&mut self) -> bool {
        let unfinished = self.link.unfinished();
        self.place
            .as_mut()
            .is_none_or(|place| place.set(unfinished))
    }
}

/// A client opened a circuit, which now needs a task.
pub(super) struct Asked {
    pub number: u32,
    pub request: OpenRequest,
    pub events: mpsc::UnboundedReceiver<Event>,
    pub queued: Queued,
}

/// Bytes of messages that the task of a circuit has not run yet.
#[derive(Clone, Default)]
pub(super) struct Queued(Arc<AtomicUsize>);

impl Queued {
    fn add(&self, message: &[u8]) {
        self.0.fetch_add(cost(message), Ordering::Relaxed);
    }

    pub fn remove(&self, message: &[u8]) {
        self.0.fetch_sub(cost(message), Ordering::Relaxed);
    }

    fn get(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

/// Tiny messages take more memory than their bytes.
fn cost(message: &[u8]) -> usize {
    message.len() + FRAME_COST
}

/// Where the events of a circuit go.
struct Seat {
    events: mpsc::UnboundedSender<Event>,
    queued: Queued,
    member: Option<Member>,
}

/// The device of an open circuit.
struct Member {
    client: ClientId,
    held: Share<DeviceId>,
    congested: bool,
}

impl Port {
    /// The end that accepted a socket. `place` counts it among those of its address.
    pub fn accept(web: &Web, place: Share<IpAddr>) -> (Arc<Self>, mpsc::UnboundedReceiver<Asked>) {
        let link = Link::accept(Side::Machine, web.peers.greeting());
        Self::new(web, link, Some(place))
    }

    /// The end that opened a socket to a server which carries the clients of this machine.
    pub fn dial(web: &Web) -> (Arc<Self>, mpsc::UnboundedReceiver<Asked>) {
        let link = Link::dial(Side::Machine, web.peers.greeting());
        Self::new(web, link, None)
    }

    fn new(
        web: &Web,
        link: Link,
        place: Option<Share<IpAddr>>,
    ) -> (Arc<Self>, mpsc::UnboundedReceiver<Asked>) {
        let (asked, waiting) = mpsc::unbounded_channel();
        let port = Self {
            dialled: place.is_none(),
            greeted: watch::Sender::new(false),
            arrivals: watch::Sender::new(0),
            app: web.app.clone(),
            state: Mutex::new(State {
                seats: HashMap::new(),
                link,
                place,
            }),
            work: Notify::new(),
            room: Notify::new(),
            pace: watch::Sender::new(PING_EVERY),
            asked,
        };
        (Arc::new(port), waiting)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Does something with the link, then hands out its events and has its frames sent.
    pub fn act<T>(&self, action: impl FnOnce(&mut Link) -> T) -> T {
        let mut state = self.state();
        let outcome = action(&mut state.link);
        self.hand_out(&mut state);
        drop(state);
        self.work.notify_one();
        outcome
    }

    pub fn next_frame(&self) -> Option<Vec<u8>> {
        let mut state = self.state();
        let frame = state.link.poll_frame();
        self.hand_out(&mut state);
        frame
    }

    pub async fn has_work(&self) {
        self.work.notified().await;
    }

    pub fn frame_left(&self) {
        self.room.notify_waiters();
    }

    /// Waits until the circuit has room by `has_room`, or is gone.
    pub async fn room(&self, number: u32, has_room: impl Fn(&Circuit) -> bool) {
        loop {
            // Listens before it looks, so a frame that leaves in between is not missed.
            let mut left = pin!(self.room.notified());
            left.as_mut().enable();
            if self.look(number, &has_room).unwrap_or(true) {
                return;
            }
            left.await;
        }
    }

    /// `None` when the circuit is gone.
    pub fn look<T>(&self, number: u32, look: impl FnOnce(&Circuit) -> T) -> Option<T> {
        let mut state = self.state();
        state.link.circuit(number).ok().map(|circuit| look(circuit))
    }

    pub fn is_dialled(&self) -> bool {
        self.dialled
    }

    /// Resolves once the other end has answered the greeting.
    pub async fn greeted(&self) {
        // The sender lives as long as this does.
        let _ = self.greeted.subscribe().wait_for(|greeted| *greeted).await;
    }

    /// Notes a sign of life.
    pub fn heard(&self) {
        self.arrivals.send_modify(|count| *count += 1);
    }

    /// Pings, and returns whether anything arrives within this time.
    pub async fn answers(&self, within: Duration) -> bool {
        let mut arrivals = self.arrivals.subscribe();
        self.act(|link| link.ping(None));
        timeout(within, arrivals.changed()).await.is_ok()
    }

    pub fn has_open_circuit(&self) -> bool {
        self.state().link.has_open_circuit()
    }

    pub fn pace(&self) -> Duration {
        *self.pace.borrow()
    }

    pub fn paces(&self) -> watch::Receiver<Duration> {
        self.pace.subscribe()
    }

    /// Opens the streams of a circuit for its device. False when the circuit ended meanwhile.
    pub fn admit(&self, number: u32, name: &str, client: ClientId, held: Share<DeviceId>) -> bool {
        let mut state = self.state();
        let State { link, seats, .. } = &mut *state;
        let Some(seat) = seats.get_mut(&number) else {
            return false;
        };
        let admitted = link
            .circuit(number)
            .and_then(|circuit| circuit.admit(name.as_bytes()));
        if admitted.is_ok() {
            seat.member = Some(Member {
                client,
                held,
                congested: false,
            });
        }
        self.hand_out(&mut state);
        drop(state);
        self.work.notify_one();
        admitted.is_ok()
    }

    /// The task of a circuit ends: `goodbye` says how the circuit does. Only the first call for
    /// a circuit counts, and none when the circuit ended by itself.
    pub fn leave(&self, number: u32, goodbye: impl FnOnce(&mut Link)) {
        let known = self.state().seats.remove(&number).is_some();
        if known {
            self.act(goodbye);
            // Requests that wait for room now see that there is no circuit.
            self.room.notify_waiters();
        }
    }

    pub fn close_all(&self, code: CloseCode) {
        let numbers: Vec<u32> = self.state().seats.keys().copied().collect();
        for number in numbers {
            self.leave(number, |link| link.close(number, code));
        }
    }

    fn hand_out(&self, state: &mut State) {
        while let Some(event) = state.link.poll_event() {
            match event {
                LinkEvent::Greeted(greeting) => {
                    self.set_pace(greeting.ping_every);
                    self.greeted.send_replace(true);
                }
                LinkEvent::PingEvery(seconds) => self.set_pace(seconds),
                LinkEvent::Asked { circuit, request } => {
                    if state.count() {
                        state.seats.insert(circuit, self.seat(circuit, request));
                    } else {
                        state.link.close(circuit, CloseCode::Busy);
                    }
                }
                LinkEvent::Circuit { circuit, event } => deliver(&mut state.seats, circuit, event),
            }
        }
        self.weigh(&mut state.link, &mut state.seats);
        state.count();
    }

    fn set_pace(&self, seconds: u16) {
        let pace = Duration::from_secs(seconds.into());
        self.pace
            .send_if_modified(|current| std::mem::replace(current, pace) != pace);
    }

    fn seat(&self, number: u32, request: OpenRequest) -> Seat {
        let (events, receiver) = mpsc::unbounded_channel();
        let queued = Queued::default();
        // Fails only when the link is ending.
        let _ = self.asked.send(Asked {
            number,
            request,
            events: receiver,
            queued: queued.clone(),
        });
        Seat {
            events,
            queued,
            member: None,
        }
    }

    /// Closes a circuit whose device has too much on its way in, and tells the hub which
    /// clients have enough terminal output waiting.
    fn weigh(&self, link: &mut Link, seats: &mut HashMap<u32, Seat>) {
        seats.retain(|number, seat| {
            let (Some(member), Ok(circuit)) = (&mut seat.member, link.circuit(*number)) else {
                return true;
            };
            let congested = circuit.waiting(Lane::Terminals) >= LANE_ROOM;
            if congested != member.congested {
                member.congested = congested;
                self.app.hub.set_congested(member.client, congested);
            }
            if member.held.set(circuit.assembling() + seat.queued.get()) {
                return true;
            }
            tracing::warn!(
                "a device sends more than it lets run: one of its connections is closed"
            );
            link.close(*number, CloseCode::Busy);
            false
        });
    }
}

fn deliver(seats: &mut HashMap<u32, Seat>, number: u32, event: Event) {
    let Some(seat) = seats.get(&number) else {
        return;
    };
    if let Event::Message { bytes, .. } = &event {
        seat.queued.add(bytes);
    }
    let ended = matches!(event, Event::Closed(_) | Event::Failed(_));
    // Fails only when its task is ending.
    let _ = seat.events.send(event);
    if ended {
        seats.remove(&number);
    }
}

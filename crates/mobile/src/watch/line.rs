//! One socket that stays open while nobody looks: straight to a machine, or to Connect with a
//! circuit for each machine behind it.

use super::Desk;
use crate::{
    error::CoreError,
    machines::Record,
    remote::{Opened, check},
    routes::Place,
    session::machine_name,
    shell,
    wire::{Lost, Step, Wire},
};
use rustycrew_peer::{Event, Goal, Lane, LinkEvent, Misuse, Proof, Signature};
use rustycrew_proto::{WATCH, WatchFrame};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::{mpsc, watch};

/// How long an answer may take when it is asked for: the radio of the phone may have to wake up.
const PATIENCE: Duration = Duration::from_secs(10);

/// What one machine says over a line.
#[derive(Debug)]
pub(super) enum Heard {
    /// It accepted the phone, and calls itself this.
    Open(Option<String>),
    Frame(WatchFrame),
    /// The line lives, as [`Line::ask`] wanted to know.
    Alive,
    /// Nothing follows.
    Ended(CoreError),
}

pub(super) type Ear = mpsc::UnboundedReceiver<Heard>;

enum Order {
    Open {
        machine: Box<Record>,
        target: String,
        told: mpsc::UnboundedSender<Heard>,
    },
    Ask,
}

/// The line ends when nobody holds it any more.
#[derive(Clone)]
pub(super) struct Line {
    orders: mpsc::UnboundedSender<Order>,
    /// Who answers at the other end of the socket.
    pub place: String,
}

impl Line {
    /// Keeps a socket on which one circuit is open already.
    pub fn start(desk: Arc<Desk>, opened: Opened, machine: Record) -> (Self, Ear) {
        let (orders, received) = mpsc::unbounded_channel();
        let (told, ear) = mpsc::unbounded_channel();
        let place = opened.place.to_string();
        let _ = told.send(Heard::Open(machine_name(&opened.about)));
        let (signed, signatures) = mpsc::unbounded_channel();
        let seat = Seat {
            machine: Box::new(machine),
            told,
        };
        let keeper = Keeper {
            front: desk.front.subscribe(),
            desk,
            place: opened.place,
            wire: opened.wire,
            seats: HashMap::from([(opened.circuit, seat)]),
            signed,
        };
        tokio::spawn(keeper.run(received, signatures));
        (Self { orders, place }, ear)
    }

    /// Reaches another machine behind the same server.
    pub fn open(&self, machine: Record, target: String) -> Ear {
        let (told, ear) = mpsc::unbounded_channel();
        // Without a line, the ear hears at once that nobody speaks.
        let _ = self.orders.send(Order::Open {
            machine: Box::new(machine),
            target,
            told,
        });
        ear
    }

    /// Finds out whether the line lives. All that listen to it hear the answer.
    pub fn ask(&self) {
        let _ = self.orders.send(Order::Ask);
    }

    pub fn weak(&self) -> WeakLine {
        WeakLine {
            orders: self.orders.downgrade(),
            place: self.place.clone(),
        }
    }
}

/// A line that others may join, for as long as somebody uses it.
pub(super) struct WeakLine {
    orders: mpsc::WeakUnboundedSender<Order>,
    place: String,
}

impl WeakLine {
    pub fn open(&self) -> Option<Line> {
        let orders = self.orders.upgrade().filter(|orders| !orders.is_closed())?;
        Some(Line {
            orders,
            place: self.place.clone(),
        })
    }

    #[cfg(test)]
    pub fn users(&self) -> usize {
        self.orders.strong_count()
    }
}

struct Seat {
    machine: Box<Record>,
    told: mpsc::UnboundedSender<Heard>,
}

type Signed = (u32, Result<Signature, CoreError>);

struct Keeper {
    desk: Arc<Desk>,
    front: watch::Receiver<bool>,
    place: Place,
    wire: Wire,
    seats: HashMap<u32, Seat>,
    signed: mpsc::UnboundedSender<Signed>,
}

impl Keeper {
    async fn run(
        mut self,
        mut orders: mpsc::UnboundedReceiver<Order>,
        mut signatures: mpsc::UnboundedReceiver<Signed>,
    ) {
        self.set_pace();
        let lost = loop {
            let step = tokio::select! {
                step = self.wire.step() => step,
                order = orders.recv() => {
                    match order {
                        Some(Order::Open { machine, target, told }) => {
                            self.open(Seat { machine, told }, &target);
                        }
                        Some(Order::Ask) => self.wire.ask(PATIENCE),
                        None => return self.wire.finish().await,
                    }
                    continue;
                }
                Some((circuit, signature)) = signatures.recv() => {
                    self.prove(circuit, signature);
                    continue;
                }
                Ok(()) = self.front.changed() => {
                    self.set_pace();
                    continue;
                }
            };
            match step {
                Ok(Step::Event(LinkEvent::Circuit { circuit, event })) => self.hear(circuit, event),
                Ok(Step::Alive) => self.tell_all(|| Heard::Alive),
                Ok(Step::Event(_) | Step::Room) => {}
                Err(lost) => break lost,
            }
        };
        self.end(lost).await;
    }

    fn set_pace(&mut self) {
        let is_front = *self.front.borrow_and_update();
        let every = (!is_front).then(|| self.desk.every(&self.place.to_string()));
        self.wire.rest(every);
    }

    fn open(&mut self, seat: Seat, target: &str) {
        // Whoever stopped listening needs no circuit any more.
        let left = self.seats.extract_if(|_, seat| seat.told.is_closed());
        for (circuit, _) in left.collect::<Vec<_>>() {
            self.wire.close_circuit(circuit);
        }
        match self.wire.open(Goal::Connect(seat.machine.key), target) {
            Ok(circuit) => {
                self.seats.insert(circuit, seat);
            }
            Err(error) => {
                let ended = CoreError::ended(error, &self.place.to_string());
                let _ = seat.told.send(Heard::Ended(ended));
            }
        }
    }

    fn prove(&mut self, circuit: u32, signature: Result<Signature, CoreError>) {
        let Some(seat) = self.seats.get(&circuit) else {
            return;
        };
        let proof = signature.map(|signature| Proof {
            device: seat.machine.device,
            signature,
            about: WATCH.into(),
        });
        let proved = proof.and_then(|proof| {
            let sent = self.wire.circuit(circuit).and_then(|at| at.prove(&proof));
            sent.map_err(|error: Misuse| CoreError::ended(error, &self.place.to_string()))
        });
        if let Err(error) = proved {
            self.dismiss(circuit, error);
        }
    }

    fn hear(&mut self, circuit: u32, event: Event) {
        let Some(seat) = self.seats.get(&circuit) else {
            return;
        };
        let heard = match event {
            Event::Sign { challenge, .. } => {
                let (keys, alias) = (self.desk.net.keys.clone(), seat.machine.alias.clone());
                let signed = self.signed.clone();
                tokio::spawn(async move {
                    let _ = signed.send((circuit, shell::sign(keys, alias, challenge).await));
                });
                return;
            }
            Event::Open { about, .. } => Heard::Open(machine_name(&about)),
            Event::Message {
                lane: Lane::Watch,
                bytes,
            } => Heard::Frame(serde_json::from_slice(&bytes).unwrap_or(WatchFrame::Unknown)),
            // A machine that does not know the stream sends its whole state instead.
            Event::Message { .. } => {
                let error = CoreError::UpdateMachine(seat.machine.name.clone());
                return self.dismiss(circuit, error);
            }
            event => {
                let (at, name) = (self.place.to_string(), &seat.machine.name);
                match check(&event, &at, name, false) {
                    Ok(()) => return,
                    Err(error) => return self.dismiss(circuit, error),
                }
            }
        };
        if seat.told.send(heard).is_err() {
            self.seats.remove(&circuit);
            self.wire.close_circuit(circuit);
        }
    }

    fn dismiss(&mut self, circuit: u32, error: CoreError) {
        self.wire.close_circuit(circuit);
        if let Some(seat) = self.seats.remove(&circuit) {
            let _ = seat.told.send(Heard::Ended(error));
        }
    }

    fn tell_all(&self, heard: impl Fn() -> Heard) {
        for seat in self.seats.values() {
            let _ = seat.told.send(heard());
        }
    }

    async fn end(self, lost: Lost) {
        let place = self.place.to_string();
        let is_front = *self.front.borrow();
        if lost == Lost::Dropped && !is_front {
            self.desk.note_cut(&place, self.wire.idle());
        }
        let error = lost.at(&place);
        self.desk.net.heed(&self.place, &error).await;
        self.tell_all(|| Heard::Ended(error.clone()));
    }
}

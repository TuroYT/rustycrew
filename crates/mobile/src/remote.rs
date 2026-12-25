//! Reaching a machine: the race between its addresses, the proof of the phone, one call.

use crate::{
    address::Address,
    error::CoreError,
    machines::Record,
    shell::{self, Keystore},
    socket,
    wire::{Step, Wire},
};
use rustls::ClientConfig;
use rustycrew_peer::{
    Challenge, CloseCode, DeviceKey, Event, Fault, Goal, HANDSHAKE_TIME, Lane, LinkEvent,
    MachineKey, Proof, Refusal,
};
use rustycrew_proto::{ClientFrame, ErrorCode, Outcome, RpcError, ServerFrame, rpc::Rpc};
use serde::Deserialize;
use std::sync::Arc;
use tokio::{
    task::JoinSet,
    time::{Instant, timeout, timeout_at},
};

/// Head of the request that ends this phone's approval. See the `http` stream in
/// `docs/CONNECT.md`.
const LOG_OUT: &[u8] = br#"{"method":"POST","path":"/api/logout"}"#;

/// The part of the head of an answer that matters here.
#[derive(Deserialize)]
struct AnswerHead {
    status: u16,
}

/// What every connection needs.
#[derive(Clone)]
pub(crate) struct Net {
    pub tls: Arc<ClientConfig>,
    pub keys: Arc<dyn Keystore>,
    /// Random, one per start of the app.
    pub instance: [u8; 16],
}

/// The machine at the other end holds its private key. The phone has not proved anything yet.
pub(crate) struct Reached {
    pub wire: Wire,
    pub circuit: u32,
    pub challenge: Challenge,
    pub machine: MachineKey,
    pub address: Address,
}

/// A circuit whose streams are open.
pub(crate) struct Opened {
    pub wire: Wire,
    pub circuit: u32,
    pub address: Address,
    /// What the machine says of itself: its name.
    pub about: Vec<u8>,
}

impl Net {
    pub async fn reach(&self, address: &Address, goal: Goal) -> Result<Reached, CoreError> {
        let reaching = async {
            let socket = socket::open(address, &self.tls).await?;
            self.greet(Wire::new(socket, self.instance), address, goal)
                .await
        };
        timeout(HANDSHAKE_TIME, reaching)
            .await
            .unwrap_or_else(|_| Err(too_long(address)))
    }

    /// Opens a circuit on a socket that may already have carried others.
    pub async fn greet(
        &self,
        mut wire: Wire,
        address: &Address,
        goal: Goal,
    ) -> Result<Reached, CoreError> {
        let place = address.to_string();
        let pairing = matches!(goal, Goal::Pair(_));
        let circuit = wire
            .open(goal)
            .map_err(|error| CoreError::ended(error, &place))?;
        loop {
            match next(&mut wire, circuit, &place).await? {
                Event::Sign { challenge, machine } => {
                    return Ok(Reached {
                        wire,
                        circuit,
                        challenge,
                        machine,
                        address: address.clone(),
                    });
                }
                event => check(&event, &place, &place, pairing)?,
            }
        }
    }

    /// Tries every address at once and keeps the first at which the machine proves its key.
    pub async fn race(&self, machine: &Record) -> Result<Reached, CoreError> {
        let mut attempts = JoinSet::new();
        for address in machine.routes() {
            let (net, key) = (self.clone(), machine.key);
            attempts.spawn(async move { net.reach(&address, Goal::Connect(key)).await });
        }
        let mut worst = CoreError::Unreachable {
            address: machine.name.clone(),
            reason: "no address is known".into(),
        };
        while let Some(attempt) = attempts.join_next().await {
            match attempt {
                Ok(Ok(reached)) => return Ok(reached),
                Ok(Err(error)) if error.weight() >= worst.weight() => worst = error,
                Ok(Err(_)) | Err(_) => {}
            }
        }
        Err(worst)
    }

    /// Has the phone's key sign, and waits for the machine to accept it. `name` is the
    /// machine's, for what the user reads.
    pub async fn prove(
        &self,
        reached: Reached,
        device: DeviceKey,
        alias: String,
        about: &str,
        name: &str,
        pairing: bool,
    ) -> Result<Opened, CoreError> {
        let Reached {
            mut wire,
            circuit,
            challenge,
            address,
            ..
        } = reached;
        let place = address.to_string();
        // The machine counts its own 10 s, and the key store may be slow the first time.
        let deadline = Instant::now() + HANDSHAKE_TIME;
        let signing = shell::sign(self.keys.clone(), alias, challenge);
        let signature = timeout_at(deadline, signing)
            .await
            .map_err(|_| CoreError::Keystore("it does not answer".into()))??;
        let proof = Proof {
            device,
            signature,
            about: about.as_bytes().to_vec(),
        };
        wire.circuit(circuit)
            .and_then(|circuit| circuit.prove(&proof))
            .map_err(|error| CoreError::ended(error, &place))?;
        let accepting = async {
            loop {
                match next(&mut wire, circuit, &place).await? {
                    Event::Open { about, .. } => return Ok(about),
                    event => check(&event, &place, name, pairing)?,
                }
            }
        };
        let about = timeout_at(deadline, accepting)
            .await
            .unwrap_or_else(|_| Err(too_long(&address)))?;
        Ok(Opened {
            wire,
            circuit,
            address,
            about,
        })
    }

    pub async fn connect(&self, machine: &Record) -> Result<Opened, CoreError> {
        let reached = self.race(machine).await?;
        self.enter(reached, machine).await
    }

    /// [`Self::prove`] for a machine that knows this phone.
    pub async fn enter(&self, reached: Reached, machine: &Record) -> Result<Opened, CoreError> {
        let alias = machine.alias.clone();
        self.prove(reached, machine.device, alias, "", &machine.name, false)
            .await
    }
}

/// The next event of one circuit.
pub(crate) async fn next(wire: &mut Wire, circuit: u32, place: &str) -> Result<Event, CoreError> {
    loop {
        match wire.step().await.map_err(|lost| lost.at(place))? {
            Step::Event(LinkEvent::Circuit {
                circuit: number,
                event,
            }) if number == circuit => return Ok(event),
            Step::Event(_) | Step::Room => {}
        }
    }
}

/// Turns the end of a circuit into an error. Other events are none.
pub(crate) fn check(
    event: &Event,
    place: &str,
    name: &str,
    pairing: bool,
) -> Result<(), CoreError> {
    let does_not_fit = || {
        if pairing {
            CoreError::CodeRefused
        } else {
            CoreError::WrongMachine(place.to_owned())
        }
    };
    Err(match event {
        Event::Refused(Refusal::CodeGone) => CoreError::CodeRefused,
        Event::Refused(_) => CoreError::NotApproved(name.to_owned()),
        Event::Closed(CloseCode::Handshake) | Event::Failed(Fault::Handshake) => does_not_fit(),
        Event::Closed(CloseCode::Busy) => CoreError::Busy(place.to_owned()),
        Event::Failed(Fault::Versions { ours, theirs }) => {
            CoreError::versions(*ours, *theirs, place)
        }
        Event::Closed(_) | Event::Failed(_) => dropped(place),
        _ => return Ok(()),
    })
}

fn dropped(place: &str) -> CoreError {
    CoreError::Dropped(place.to_owned())
}

fn too_long(address: &Address) -> CoreError {
    CoreError::Unreachable {
        address: address.to_string(),
        reason: "no answer within 10 seconds".into(),
    }
}

impl Opened {
    /// One call on a circuit that carries nothing else. The outer error is the connection's,
    /// the inner one the machine's answer.
    pub async fn call<R: Rpc>(
        &mut self,
        call: R,
    ) -> Result<Result<R::Output, RpcError>, CoreError> {
        timeout(HANDSHAKE_TIME, self.ask(call))
            .await
            .unwrap_or_else(|_| Err(too_long(&self.address)))
    }

    async fn ask<R: Rpc>(&mut self, call: R) -> Result<Result<R::Output, RpcError>, CoreError> {
        const ID: u64 = 1;
        let place = self.address.to_string();
        let frame = ClientFrame {
            id: ID,
            call: call.into_call(),
        };
        let bytes = serde_json::to_vec(&frame).map_err(|_| dropped(&place))?;
        self.wire
            .circuit(self.circuit)
            .and_then(|circuit| circuit.send(Lane::Main, bytes))
            .map_err(|error| CoreError::ended(error, &place))?;
        loop {
            let event = next(&mut self.wire, self.circuit, &place).await?;
            check(&event, &place, &place, false)?;
            let Event::Message { bytes, .. } = event else {
                continue;
            };
            // The first message is the whole state of the machine, which is of no use here.
            if let Ok(ServerFrame::Reply { id: ID, outcome }) = serde_json::from_slice(&bytes) {
                return Ok(match outcome {
                    Outcome::Ok(result) => serde_json::from_value(result).map_err(|error| {
                        RpcError::new(ErrorCode::Internal, format!("unreadable answer: {error}"))
                    }),
                    Outcome::Err(error) => Err(error),
                });
            }
        }
    }

    /// Has the machine remove this phone from its devices.
    pub async fn log_out(&mut self) -> Result<(), CoreError> {
        timeout(HANDSHAKE_TIME, self.ask_to_log_out())
            .await
            .unwrap_or_else(|_| Err(too_long(&self.address)))
    }

    async fn ask_to_log_out(&mut self) -> Result<(), CoreError> {
        let place = self.address.to_string();
        let ended = |error| CoreError::ended(error, &place);
        let circuit = self.wire.circuit(self.circuit).map_err(ended)?;
        let stream = circuit.request(LOG_OUT).map_err(ended)?;
        circuit.end(stream).map_err(ended)?;
        loop {
            match next(&mut self.wire, self.circuit, &place).await? {
                Event::Head { bytes, .. } => {
                    let answer: AnswerHead =
                        serde_json::from_slice(&bytes).map_err(|_| dropped(&place))?;
                    return match answer.status {
                        200..300 => Ok(()),
                        _ => Err(dropped(&place)),
                    };
                }
                // A machine that forgets the phone also closes its circuits.
                Event::Refused(Refusal::NotApproved) => return Ok(()),
                Event::Reset { .. } => return Err(dropped(&place)),
                event => check(&event, &place, &place, false)?,
            }
        }
    }

    /// Ends the circuit and the socket politely.
    pub async fn finish(mut self) {
        self.wire.close_circuit(self.circuit);
        self.wire.finish().await;
    }
}

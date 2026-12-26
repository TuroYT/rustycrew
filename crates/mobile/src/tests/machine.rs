//! A small machine that can also misbehave. What a real one does is tested with the real
//! server.

use futures_util::{SinkExt, StreamExt};
use rustycrew_peer::*;
use rustycrew_proto::{
    ClientFrame, Outcome, ServerFrame,
    rpc::{Call, RequestRespond},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, task::JoinHandle, time::sleep};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

use crate::socket::Bytes;

pub(crate) const CODE: &str = "7K2M-9QXD-0HTR";

#[derive(Default)]
pub(crate) struct Behaviour {
    pub name: String,
    pub codes: Vec<&'static str>,
    pub devices: Vec<DeviceKey>,
    pub device_names: Vec<String>,
    /// What `ServerAddresses` answers.
    pub addresses: Vec<String>,
    /// Reads nothing and answers nothing any more.
    pub frozen: bool,
    /// Takes calls and answers none.
    pub mute: bool,
    /// What it was told to allow or to decline.
    pub answers: Vec<RequestRespond>,
    pub connections: usize,
}

/// Waits for a port to be free: the connections of other tests take them at random.
pub(crate) async fn listen(bind: &str) -> TcpListener {
    for _ in 0..100 {
        match TcpListener::bind(bind).await {
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            bound => return bound.unwrap(),
        }
    }
    panic!("{bind} stays in use");
}

pub(crate) struct Machine {
    pub address: String,
    secret: MachineSecret,
    pub now: Arc<Mutex<Behaviour>>,
    serving: JoinHandle<()>,
}

impl Machine {
    pub async fn start() -> Self {
        Self::on("127.0.0.1:0", MachineSecret::generate().unwrap(), None).await
    }

    pub async fn tls(acceptor: TlsAcceptor) -> Self {
        let secret = MachineSecret::generate().unwrap();
        Self::on("127.0.0.1:0", secret, Some(acceptor)).await
    }

    async fn on(bind: &str, secret: MachineSecret, tls: Option<TlsAcceptor>) -> Self {
        let listener = listen(bind).await;
        let scheme = if tls.is_some() { "https" } else { "http" };
        let address = format!("{scheme}://{}", listener.local_addr().unwrap());
        let now = Arc::new(Mutex::new(Behaviour {
            name: "desk".into(),
            codes: vec![CODE],
            ..Behaviour::default()
        }));
        let (key, behaviour) = (secret.clone(), now.clone());
        let serving = tokio::spawn(async move {
            // Dropped with the listener, which cuts every connection.
            let mut clients = tokio::task::JoinSet::new();
            while let Ok((tcp, _)) = listener.accept().await {
                let (key, behaviour, tls) = (key.clone(), behaviour.clone(), tls.clone());
                clients.spawn(async move {
                    let stream: Box<dyn Bytes> = match tls {
                        Some(tls) => match tls.accept(tcp).await {
                            Ok(stream) => Box::new(stream),
                            Err(_) => return,
                        },
                        None => Box::new(tcp),
                    };
                    if let Ok(socket) = accept_async(stream).await {
                        behaviour.lock().unwrap().connections += 1;
                        serve(socket, &key, &behaviour).await;
                    }
                });
            }
        });
        Self {
            address,
            secret,
            now,
            serving,
        }
    }

    /// Cuts every connection and frees the port.
    pub async fn stop(self) -> Stopped {
        self.serving.abort();
        let _ = self.serving.await;
        Stopped {
            bind: self.address.split_once("://").unwrap().1.to_owned(),
            secret: self.secret,
            devices: std::mem::take(&mut self.now.lock().unwrap().devices),
        }
    }

    pub fn set(&self, change: impl FnOnce(&mut Behaviour)) {
        change(&mut self.now.lock().unwrap());
    }
}

pub(crate) struct Stopped {
    bind: String,
    secret: MachineSecret,
    devices: Vec<DeviceKey>,
}

impl Stopped {
    pub async fn start(self) -> Machine {
        let machine = Machine::on(&self.bind, self.secret, None).await;
        machine.set(|now| now.devices = self.devices);
        machine
    }

    /// Someone else got the address.
    pub async fn replaced(self) -> Machine {
        Machine::on(&self.bind, MachineSecret::generate().unwrap(), None).await
    }
}

async fn serve(
    socket: WebSocketStream<Box<dyn Bytes>>,
    secret: &MachineSecret,
    now: &Arc<Mutex<Behaviour>>,
) {
    let (mut sink, mut stream) = socket.split();
    let mut link = Link::accept(
        Side::Machine,
        Greeting {
            versions: Versions::CURRENT,
            instance: [1; 16],
            ping_every: 20,
        },
    );
    let mut uploads: HashMap<(u32, u32), Vec<u8>> = HashMap::new();
    loop {
        // A device that was removed loses its circuits, as on the real server.
        tokio::select! {
            message = stream.next() => match message {
                Some(Ok(Message::Binary(bytes))) => {
                    while now.lock().unwrap().frozen {
                        sleep(Duration::from_millis(20)).await;
                    }
                    if link.receive(&bytes).is_err() {
                        return;
                    }
                }
                Some(Ok(_)) => {}
                _ => return,
            },
            () = sleep(Duration::from_millis(20)) => {}
        }
        while let Some(event) = link.poll_event() {
            handle(&mut link, event, secret, now, &mut uploads);
        }
        while let Some(frame) = link.poll_frame() {
            if sink.send(Message::Binary(frame.into())).await.is_err() {
                return;
            }
        }
    }
}

fn handle(
    link: &mut Link,
    event: LinkEvent,
    secret: &MachineSecret,
    now: &Arc<Mutex<Behaviour>>,
    uploads: &mut HashMap<(u32, u32), Vec<u8>>,
) {
    let mut now = now.lock().unwrap();
    let (number, event) = match event {
        LinkEvent::Asked { circuit, .. } => {
            let codes = now
                .codes
                .iter()
                .map(|&code| Candidate {
                    id: code.into(),
                    key: PairingKey::from_code(code).unwrap(),
                })
                .collect();
            return link.answer(circuit, secret, codes).unwrap();
        }
        LinkEvent::Circuit { circuit, event } => (circuit, event),
        _ => return,
    };
    let circuit = link.circuit(number).unwrap();
    match event {
        Event::Proven {
            device,
            about,
            code,
        } => {
            if let Some(code) = code {
                now.codes.retain(|&known| known != code);
                now.devices.push(device);
                now.device_names.push(String::from_utf8(about).unwrap());
            }
            if now.devices.contains(&device) {
                circuit.admit(now.name.as_bytes()).unwrap();
                circuit.send(Lane::Main, b"hello".to_vec()).unwrap();
            } else {
                circuit.refuse(Refusal::NotApproved).unwrap();
            }
        }
        Event::Message { bytes, .. } => {
            let Ok(ClientFrame { id, call }) = serde_json::from_slice(&bytes) else {
                return circuit.send(Lane::Terminals, bytes).unwrap();
            };
            let result = match call {
                Call::RequestRespond(call) => {
                    now.answers.push(call);
                    serde_json::Value::Null
                }
                Call::ServerAddresses(_) => serde_json::to_value(&now.addresses).unwrap(),
                _ => serde_json::Value::Null,
            };
            if now.mute {
                return;
            }
            let outcome = Outcome::Ok(result);
            let reply = serde_json::to_vec(&ServerFrame::Reply { id, outcome }).unwrap();
            circuit.send(Lane::Main, reply).unwrap();
        }
        Event::Head { stream, bytes } => {
            if bytes.windows(7).any(|part| part == b"/logout") {
                // The test knows one device.
                now.devices.clear();
            }
            uploads.insert((number, stream), Vec::new());
        }
        Event::Body { stream, bytes } => {
            circuit.take(stream, bytes.len());
            uploads.get_mut(&(number, stream)).unwrap().extend(bytes);
        }
        Event::End { stream } => {
            let received = uploads.remove(&(number, stream)).unwrap();
            circuit.respond(stream, br#"{"status":200}"#).unwrap();
            let size = received.len().to_string();
            circuit.body(stream, size.as_bytes()).unwrap();
            circuit.end(stream).unwrap();
        }
        _ => {}
    }
}

/// Waits for something that another task does.
pub(crate) async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let start = Instant::now();
    while !done().await {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        sleep(Duration::from_millis(10)).await;
    }
}

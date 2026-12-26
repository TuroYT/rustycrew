//! A shell without Android: keys in memory, a file in memory, and a page that remembers.

use crate::*;
use p256::{
    ecdsa::{DerSignature, SigningKey, signature::Signer},
    pkcs8::EncodePublicKey,
};
use rustls::ClientConfig;
use rustycrew_peer::DeviceKey;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};

const SOON: Duration = Duration::from_secs(15);

pub(crate) fn device_key(seed: u8) -> DeviceKey {
    let key = SigningKey::from_slice(&[seed; 32]).unwrap();
    let point = key.verifying_key().to_sec1_point(false);
    DeviceKey::from_bytes(point.as_bytes()).unwrap()
}

#[derive(Default)]
pub(crate) struct Keys {
    pub held: Mutex<HashMap<String, SigningKey>>,
    pub broken: Mutex<bool>,
}

impl Keystore for Keys {
    fn create(&self, alias: String) -> Result<Vec<u8>, ShellError> {
        let mut secret = [0; 32];
        getrandom::fill(&mut secret).unwrap();
        let key = SigningKey::from_slice(&secret).unwrap();
        let public = key.verifying_key().to_public_key_der().unwrap();
        self.held.lock().unwrap().insert(alias, key);
        Ok(public.as_bytes().to_vec())
    }

    fn sign(&self, alias: String, message: Vec<u8>) -> Result<Vec<u8>, ShellError> {
        let held = self.held.lock().unwrap();
        match held.get(&alias) {
            Some(key) if !*self.broken.lock().unwrap() => {
                let signature: DerSignature = key.sign(&message);
                Ok(signature.as_bytes().to_vec())
            }
            _ => Err(ShellError::Failed {
                reason: "no such key".into(),
            }),
        }
    }

    fn delete(&self, alias: String) -> Result<(), ShellError> {
        self.held.lock().unwrap().remove(&alias);
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Memory {
    pub bytes: Mutex<Option<Vec<u8>>>,
    pub full: Mutex<bool>,
}

impl Vault for Memory {
    fn load(&self) -> Result<Option<Vec<u8>>, ShellError> {
        Ok(self.bytes.lock().unwrap().clone())
    }

    fn save(&self, bytes: Vec<u8>) -> Result<(), ShellError> {
        if *self.full.lock().unwrap() {
            return Err(ShellError::Failed {
                reason: "no space left".into(),
            });
        }
        *self.bytes.lock().unwrap() = Some(bytes);
        Ok(())
    }
}

pub(crate) struct Phone {
    pub core: Core,
    pub keys: Arc<Keys>,
    pub memory: Arc<Memory>,
}

impl Phone {
    pub fn new() -> Self {
        Self::with(crate::socket::system_tls().unwrap())
    }

    pub fn with(tls: Arc<ClientConfig>) -> Self {
        Self::restarted(tls, Arc::default(), Arc::default())
    }

    pub fn restarted(tls: Arc<ClientConfig>, keys: Arc<Keys>, memory: Arc<Memory>) -> Self {
        let core = Core::with_tls("Test phone".into(), keys.clone(), memory.clone(), tls).unwrap();
        Self { core, keys, memory }
    }

    pub async fn pair(&self, address: &str, code: &str) -> Result<Machine, CoreError> {
        self.pair_again(address, code, false).await
    }

    pub async fn pair_again(
        &self,
        address: &str,
        code: &str,
        replace: bool,
    ) -> Result<Machine, CoreError> {
        let link = PairingLink {
            address: address.into(),
            code: code.into(),
            machine: None,
        };
        self.core.pair(link, replace).await
    }

    pub async fn open(&self, machine: &Machine) -> Screen {
        let (sender, arrived) = mpsc::unbounded_channel();
        let page = Arc::new(Recorder(sender));
        let session = self.core.open(machine.id.clone(), page).await.unwrap();
        Screen { session, arrived }
    }
}

#[derive(Debug)]
pub(crate) enum Seen {
    Frame(Vec<u8>),
    State(SessionState),
}

struct Recorder(mpsc::UnboundedSender<Seen>);

impl Page for Recorder {
    fn receive(&self, frame: Vec<u8>) {
        let _ = self.0.send(Seen::Frame(frame));
    }
    fn state(&self, state: SessionState) {
        let _ = self.0.send(Seen::State(state));
    }
}

/// A session and what it said, in order.
pub(crate) struct Screen {
    pub session: Session,
    arrived: mpsc::UnboundedReceiver<Seen>,
}

impl Screen {
    /// The next thing seen, `None` once the session has ended.
    pub async fn next(&mut self) -> Option<Seen> {
        timeout(SOON, self.arrived.recv())
            .await
            .expect("nothing arrived")
    }

    /// The next state other than `Connecting`.
    pub async fn settled(&mut self) -> SessionState {
        loop {
            match self.next().await.expect("the session ended") {
                Seen::State(SessionState::Connecting) | Seen::Frame(_) => {}
                Seen::State(state) => return state,
            }
        }
    }

    pub async fn opened(&mut self) -> String {
        loop {
            if let SessionState::Open { address, .. } = self.settled().await {
                return address;
            }
        }
    }

    /// The next frame of this kind.
    pub async fn frame(&mut self, kind: u8) -> Vec<u8> {
        loop {
            match self.next().await.expect("the session ended") {
                Seen::Frame(frame) if frame[0] == kind => return frame[1..].to_vec(),
                _ => {}
            }
        }
    }
}

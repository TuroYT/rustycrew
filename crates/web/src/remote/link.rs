//! The way to a machine through the Connect server that sent this page.

use super::Remote;
use super::line::{Line, Lost, Socket, Wire, enter};
use super::vault::{self, Approval};
use crate::net::http::{self, Purpose};
use crate::net::link::{Channel, Content, Link, Refusal, Task};
use crate::net::request::{self, nothing, part_of};
use futures_util::future::{Either, poll_fn, select};
use futures_util::{FutureExt, SinkExt, StreamExt};
use gloo_net::websocket::{Message, futures::WebSocket};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::{location, window};
use rustycrew_i18n::{Text, t, text};
use rustycrew_peer::{
    CloseCode, Goal, HANDSHAKE_TIME, MachineKey, PairingKey, Refusal as MachineSays,
};
use rustycrew_proto::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use web_sys::Blob;

/// How long to wait for a machine that is off. The list of machines tells when it is back.
const OFFLINE_MS: u32 = 30_000;
/// How long to wait when too many connect at once.
const BUSY_MS: u32 = 2_000;
/// How long to wait when only a person can change something.
const STUCK_MS: u32 = 30_000;

struct Inner {
    remote: Remote,
    /// The connection that is open, for files.
    line: RefCell<Option<Line>>,
    /// Names this page to the server for as long as it is open.
    instance: Cell<Option<[u8; 16]>>,
}

#[derive(Clone)]
pub struct Peer(Rc<Inner>);

struct Raw(web_sys::WebSocket);

impl Wire for Raw {
    fn send(&self, bytes: &[u8]) -> bool {
        // A socket that is closing takes bytes and drops them.
        self.0.ready_state() == web_sys::WebSocket::OPEN && self.0.send_with_u8_array(bytes).is_ok()
    }

    fn backlog(&self) -> u32 {
        self.0.buffered_amount()
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = self.0.close();
    }
}

/// A socket to the relay, once it is open.
async fn open_socket() -> Option<Socket> {
    let location = location();
    let scheme = match location.protocol().ok()?.as_str() {
        "https:" => "wss",
        _ => "ws",
    };
    let url = format!("{scheme}://{}/link/client", location.host().ok()?);
    let socket = web_sys::WebSocket::new(&url).ok()?;
    let wire = Box::new(Raw(socket.clone()));
    let mut messages = WebSocket::try_from(socket).ok()?;
    poll_fn(|context| messages.poll_ready_unpin(context))
        .await
        .ok()?;
    let bytes = messages.map(|message| match message {
        Ok(Message::Bytes(bytes)) => Some(bytes),
        _ => None,
    });
    let bytes = bytes
        .take_while(|bytes| std::future::ready(bytes.is_some()))
        .filter_map(std::future::ready);
    Some(Socket {
        wire,
        incoming: bytes.boxed_local(),
    })
}

/// `task` within the time that a handshake may take.
async fn in_time<T>(task: impl Future<Output = Result<T, Lost>>) -> Result<T, Lost> {
    let limit = TimeoutFuture::new(HANDSHAKE_TIME.as_millis() as u32);
    match select(std::pin::pin!(task), limit).await {
        Either::Left((done, _)) => done,
        Either::Right(_) => Err(Lost::Dropped),
    }
}

fn random() -> [u8; 16] {
    let mut bytes = [0; 16];
    // Zeros name this page just as well: the server only tells two pages apart by it.
    if let Ok(crypto) = window().crypto() {
        let _ = crypto.get_random_values_with_u8_array(&mut bytes);
    }
    bytes
}

fn later(wait_ms: u32, problem: impl Into<String>) -> Refusal {
    Refusal::Later {
        wait_ms,
        problem: problem.into(),
    }
}

fn not_listed(name: &str) -> String {
    t!(
        format!("{name} is not in your list of machines any more."),
        format!("{name} n’est plus dans la liste de vos machines.")
    )
}

const NO_KEY: Text = text!(
    "The Connect server does not say which key this machine has. Update the Connect server.",
    "Le serveur Connect n’indique pas la clé de cette machine. Mettez à jour le serveur Connect."
);

/// What follows when a connection could not be made.
fn refusal(lost: Lost, name: &str) -> Refusal {
    match lost {
        Lost::Refused(MachineSays::NotAllowed) => Refusal::Barred,
        Lost::Refused(_) => Refusal::Unpaired,
        Lost::Relay => Refusal::Incompatible(Side::Client),
        Lost::Machine(old) => Refusal::Incompatible(old),
        Lost::Closed(CloseCode::Offline) => later(
            OFFLINE_MS,
            t!(
                format!("{name} is offline."),
                format!("{name} est hors ligne.")
            ),
        ),
        Lost::Closed(CloseCode::NotFound) => later(STUCK_MS, not_listed(name)),
        Lost::Closed(CloseCode::Busy) => later(
            BUSY_MS,
            t!(
                format!("Too many are connecting to {name}."),
                format!("Trop de connexions vers {name}.")
            ),
        ),
        // The machine closes this way when it knows no version of this page.
        Lost::Closed(CloseCode::Versions) => Refusal::Incompatible(Side::Client),
        Lost::WrongKey => later(
            STUCK_MS,
            t!(
                format!(
                    "What answers as {name} does not hold the key that this browser was approved with. Nothing was sent to it. If RustyCrew was installed again on {name}, remove the machine from the list and add it again."
                ),
                format!(
                    "Ce qui répond sous le nom {name} n’a pas la clé avec laquelle ce navigateur a été autorisé. Rien ne lui a été envoyé. Si RustyCrew a été réinstallé sur {name}, retirez la machine de la liste et ajoutez-la à nouveau."
                )
            ),
        ),
        Lost::Here(problem) => later(STUCK_MS, problem),
        Lost::Dropped | Lost::Closed(_) => Refusal::Unreachable,
    }
}

/// Why a code did not work.
fn code_error(lost: Lost, name: &str) -> RpcError {
    let (code, message) = match lost {
        // The same words for a wrong code, a used one and an old one.
        Lost::WrongKey | Lost::Refused(MachineSays::CodeGone) => {
            return http::failure(401, "", Purpose::Pair);
        }
        Lost::Refused(_) => (
            ErrorCode::Forbidden,
            t!(
                format!("{name} takes no browsers through Connect."),
                format!("{name} n’accepte aucun navigateur via Connect.")
            ),
        ),
        Lost::Closed(CloseCode::Offline) => (
            ErrorCode::External,
            t!(
                format!("{name} is offline. Start it, then try again."),
                format!("{name} est hors ligne. Démarrez-la, puis réessayez.")
            ),
        ),
        Lost::Closed(CloseCode::NotFound) => (ErrorCode::NotFound, not_listed(name)),
        Lost::Closed(CloseCode::Busy) => return http::failure(429, "", Purpose::Pair),
        Lost::Here(problem) => (ErrorCode::Invalid, problem),
        Lost::Relay | Lost::Machine(Side::Client) | Lost::Closed(CloseCode::Versions) => (
            ErrorCode::Invalid,
            t!(
                "This page is too old for that machine. Reload it, or update the Connect server.",
                "Cette page est trop ancienne pour cette machine. Rechargez-la ou mettez à jour le serveur Connect."
            )
            .into(),
        ),
        Lost::Machine(Side::Server) => (
            ErrorCode::Invalid,
            t!(
                format!("RustyCrew is too old on {name}. Update it there."),
                format!("RustyCrew est trop ancien sur {name}. Mettez-le à jour sur cette machine.")
            ),
        ),
        Lost::Dropped | Lost::Closed(_) => (
            ErrorCode::External,
            t!(
                format!("{name} did not answer. Try again in a moment."),
                format!("{name} n’a pas répondu. Réessayez dans un instant.")
            ),
        ),
    };
    RpcError::new(code, message)
}

/// Has the machine `id`, whose key must be `key`, approve this browser. Its key is kept before the
/// machine hears of it: a page that is closed in between loses nothing.
pub async fn approve(code: &str, id: &str, name: &str, key: MachineKey) -> Result<(), RpcError> {
    let code = PairingKey::from_code(code).map_err(|_| {
        RpcError::new(
            ErrorCode::Invalid,
            t!(
                "That is not a whole pairing code. It has 12 letters and digits.",
                "Ce code d’association est incomplet. Il compte 12 lettres et chiffres."
            ),
        )
    })?;
    let here = |problem| RpcError::new(ErrorCode::Invalid, problem);
    let approval = Approval::new(key, id).await.map_err(here)?;
    let prove = async |challenge, machine: MachineKey| {
        if machine != key {
            return Err(t!(
                format!(
                    "The machine that made this code is not the one that the Connect server calls {name}. Nothing was approved. Do not use this Connect server until you know why."
                ),
                format!(
                    "La machine qui a créé ce code n’est pas celle que le serveur Connect appelle {name}. Rien n’a été autorisé. N’utilisez pas ce serveur Connect tant que vous n’en connaissez pas la raison."
                )
            ));
        }
        vault::save(&approval).await?;
        approval.prove(&challenge).await
    };
    let approved = in_time(async {
        let socket = open_socket().await.ok_or(Lost::Dropped)?;
        enter(socket, Goal::Pair(code), id, random(), prove).await
    });
    match approved.await {
        Ok(_) => Ok(()),
        Err(lost) => {
            if matches!(lost, Lost::Refused(_)) {
                let _ = vault::forget(&key).await;
            }
            Err(code_error(lost, name))
        }
    }
}

impl Peer {
    pub fn new(remote: Remote) -> Self {
        Self(Rc::new(Inner {
            remote,
            line: RefCell::default(),
            instance: Cell::new(None),
        }))
    }

    fn instance(&self) -> [u8; 16] {
        let instance = self.0.instance.get().unwrap_or_else(random);
        self.0.instance.set(Some(instance));
        instance
    }

    fn line(&self) -> Result<Line, RpcError> {
        self.0.line.borrow().clone().ok_or_else(http::unreachable)
    }

    async fn enter(&self) -> Result<Channel, Refusal> {
        let remote = self.0.remote;
        self.0.line.take();
        let name = remote.name_untracked();
        let Some(machine) = remote.machine_untracked() else {
            return Err(later(STUCK_MS, not_listed(&name)));
        };
        let key = vault::from_hex(&machine.key).ok_or_else(|| later(STUCK_MS, NO_KEY.get()))?;
        let approval = vault::load(&key).await;
        let Some(approval) = approval.map_err(|problem| later(STUCK_MS, problem))? else {
            let changed = vault::knew_another(&machine.id, &key).await;
            remote.set_changed(changed);
            return Err(Refusal::Unpaired);
        };
        let prove = async |challenge, _| approval.prove(&challenge).await;
        let entered = in_time(async {
            let socket = open_socket().await.ok_or(Lost::Dropped)?;
            enter(
                socket,
                Goal::Connect(key),
                &machine.id,
                self.instance(),
                prove,
            )
            .await
        });
        match entered.await {
            Ok((line, frames)) => {
                self.0.line.replace(Some(line.clone()));
                Ok(Channel {
                    outbox: Rc::new(line),
                    frames: frames.boxed_local(),
                })
            }
            Err(lost) => {
                match lost {
                    Lost::Refused(MachineSays::NotApproved) => {
                        remote.set_revoked();
                        // A key that nobody knows is of no use. Keeping it does no harm either.
                        let _ = vault::forget(&key).await;
                    }
                    // The session here may have ended, which only the list can say.
                    Lost::Dropped | Lost::Closed(CloseCode::NotFound) => remote.ask_again(),
                    _ => {}
                }
                Err(refusal(lost, &name))
            }
        }
    }
}

impl Link for Peer {
    fn connect(&self) -> Task<Result<Channel, Refusal>> {
        let peer = self.clone();
        async move { peer.enter().await }.boxed_local()
    }

    fn pair(&self, code: &str) -> Task<Result<(), RpcError>> {
        let (remote, code) = (self.0.remote, code.to_owned());
        async move {
            let name = remote.name_untracked();
            let missing = || RpcError::new(ErrorCode::NotFound, not_listed(&name));
            let machine = remote.machine_untracked().ok_or_else(missing)?;
            let key = vault::from_hex(&machine.key);
            let key = key.ok_or_else(|| RpcError::new(ErrorCode::Invalid, NO_KEY.get()))?;
            approve(&code, &machine.id, &name, key).await
        }
        .boxed_local()
    }

    fn log_out(&self) -> Task<Result<(), RpcError>> {
        let (peer, line) = (self.clone(), self.line());
        async move {
            let line = line?;
            let head = request::head("POST", "/api/logout")?;
            let answer = line.request(&head, 0, nothing, |_| {});
            answer.await?.accepted()?;
            let machine = peer.0.remote.machine_untracked();
            if let Some(key) = machine.and_then(|machine| vault::from_hex(&machine.key)) {
                let _ = vault::forget(&key).await;
            }
            Ok(())
        }
        .boxed_local()
    }

    fn upload(
        &self,
        name: &str,
        file: &Blob,
        sent: Box<dyn Fn(u64)>,
    ) -> Task<Result<Attachment, RpcError>> {
        let (line, path, file) = (self.line(), http::upload_path(name), file.clone());
        async move {
            let size = file.size() as u64;
            let read = async |from, to| part_of(&file, from, to).await;
            let answer = line?
                .request(&request::upload_head(&path, &file)?, size, read, sent)
                .await?;
            answer.attachment()
        }
        .boxed_local()
    }

    fn fetch(&self, content: &Content) -> Task<Result<Blob, RpcError>> {
        let (line, path) = (self.line(), content.path());
        async move {
            let line = line?;
            let head = request::head("GET", &path)?;
            let answer = line.request(&head, 0, nothing, |_| {});
            answer.await?.blob()
        }
        .boxed_local()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_end_leads_to_its_own_screen() {
        let of = |lost| refusal(lost, "desk");
        assert_eq!(
            of(Lost::Refused(MachineSays::NotApproved)),
            Refusal::Unpaired
        );
        assert_eq!(of(Lost::Refused(MachineSays::NotAllowed)), Refusal::Barred);
        assert_eq!(of(Lost::Dropped), Refusal::Unreachable);
        assert_eq!(
            of(Lost::Machine(Side::Server)),
            Refusal::Incompatible(Side::Server)
        );
        let Refusal::Later { wait_ms, problem } = of(Lost::Closed(CloseCode::Offline)) else {
            panic!("an offline machine comes back");
        };
        assert_eq!(
            (wait_ms, problem.as_str()),
            (OFFLINE_MS, "desk is offline.")
        );
    }

    #[test]
    fn a_wrong_code_and_a_used_one_read_the_same() {
        let of = |lost| code_error(lost, "desk").message;
        assert_eq!(of(Lost::WrongKey), of(Lost::Refused(MachineSays::CodeGone)));
        assert_ne!(
            of(Lost::WrongKey),
            of(Lost::Refused(MachineSays::NotAllowed))
        );
    }
}

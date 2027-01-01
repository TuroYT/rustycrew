//! The connection to the server: typed calls and reconnection, over a [`Link`].
//!
//! ```ignore
//! let project = app.net.call(ProjectAdd { path }).await?;
//! ```

mod backoff;
pub mod content;
mod direct;
pub mod http;
pub mod link;
#[cfg(feature = "demo")]
mod nowhere;
mod pictures;
pub mod request;
mod shelf;

pub use direct::Direct;
#[cfg(feature = "demo")]
pub use nowhere::Nowhere;

use crate::app::App;
use crate::clock::{document_visible, now};
use crate::router::Route;
use crate::state::put;
use futures_channel::{mpsc, oneshot};
use futures_util::future::{Either, select};
use futures_util::stream::LocalBoxStream;
use futures_util::{FutureExt, StreamExt};
use gloo_timers::future::TimeoutFuture;
use http::unreadable;
use leptos::prelude::*;
use leptos::task::spawn_local;
use link::{Channel, Link, Outbox, Refusal};
use pictures::Pictures;
use rustycrew_i18n::{t, tf};
use rustycrew_peer::MAX_CLIENT_MESSAGE;
use rustycrew_proto::rpc::{Ping, Rpc};
use rustycrew_proto::version::Offer;
use rustycrew_proto::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Silence after which the server is asked for a sign of life.
const QUIET_MS: i64 = 20_000;
/// Time it has to answer.
const PROBE_MS: i64 = 8_000;
const HELLO_MS: u32 = 10_000;
/// A connection that lasted this long was healthy: the next wait is short again.
const HEALTHY_MS: i64 = 10_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Connection {
    /// Reaching the server for the first time.
    Connecting,
    Live,
    /// Lost, or never reached. The next attempt starts at `retry_at`.
    Waiting {
        retry_at: Millis,
    },
    /// Lost, and trying again right now.
    Retrying,
    /// The browser has no network.
    Offline,
    /// This device has no session: show the pairing screen.
    Unpaired,
    /// The page and the server cannot talk until this one is updated.
    Incompatible(Side),
    /// The machine takes no browsers through Connect now.
    Barred,
}

type Reply = Result<serde_json::Value, RpcError>;
type Waiter = Box<dyn FnOnce(Reply)>;

#[derive(Default)]
enum Transport {
    #[default]
    None,
    Open(Rc<dyn Outbox>),
    #[cfg(any(debug_assertions, feature = "demo"))]
    Demo(Rc<dyn Fn(rpc::Call, Waiter)>),
}

struct Inner {
    link: Rc<dyn Link>,
    pictures: RefCell<Pictures>,
    transport: RefCell<Transport>,
    pending: RefCell<HashMap<u64, Waiter>>,
    last_id: Cell<u64>,
    /// Who waits for the connection.
    arrivals: RefCell<Vec<oneshot::Sender<()>>>,
    wake: RefCell<mpsc::UnboundedSender<()>>,
}

/// What a connection tells, and who listens to it.
pub trait Listener: Copy + 'static {
    fn net(self) -> Net;
    /// The machine told everything: for the first time, after a reconnect or after a lag.
    fn greet(self, hello: Hello);
    fn receive(self, frame: ServerFrame);
}

impl Listener for App {
    fn net(self) -> Net {
        self.net
    }

    fn greet(self, hello: Hello) {
        greet(self, hello);
    }

    fn receive(self, frame: ServerFrame) {
        receive(self, frame);
    }
}

/// `Copy`, like everything reachable from [`App`].
#[derive(Clone, Copy)]
pub struct Net {
    pub status: RwSignal<Connection>,
    /// Why the machine was not reached, when the link knows it.
    pub problem: RwSignal<Option<String>>,
    access: StoredValue<Access>,
    inner: StoredValue<Rc<Inner>, LocalStorage>,
}

fn not_connected() -> RpcError {
    RpcError::new(
        ErrorCode::External,
        t!(
            "Not connected to the server. Try again once the connection is back.",
            "Pas de connexion au serveur. Réessayez quand elle sera revenue."
        ),
    )
}

fn dropped() -> RpcError {
    RpcError::new(
        ErrorCode::External,
        t!(
            "The connection dropped before the server answered. Check whether it was done before trying again.",
            "La connexion a été coupée avant la réponse du serveur. Vérifiez si c’est fait avant de réessayer."
        ),
    )
}

/// Whether a message of so many bytes can leave.
fn check_size(bytes: usize) -> Result<(), RpcError> {
    if bytes <= MAX_CLIENT_MESSAGE {
        return Ok(());
    }
    let size = |bytes: usize| bytes.div_ceil(1024 * 1024);
    Err(RpcError::new(ErrorCode::Invalid, {
        let (bytes, most) = (size(bytes), size(MAX_CLIENT_MESSAGE));
        tf!(
            "This is too large to be sent at once ({bytes} MiB, and at most {most} MiB pass). Nothing was changed.",
            "C’est trop gros pour être envoyé en une fois ({bytes} Mio, pour {most} Mio au plus). Rien n’a été modifié."
        )
    }))
}

/// The call repeats something this page read but did not understand.
fn too_old() -> RpcError {
    RpcError::new(
        ErrorCode::Invalid,
        t!(
            "This page is older than the server and does not know a value this needs. Reload the page to update it, then try again.",
            "Cette page est plus ancienne que le serveur et ignore une valeur nécessaire ici. Rechargez la page pour la mettre à jour, puis réessayez."
        ),
    )
}

/// Reads a reply as the call's output.
fn decode<R: Rpc>(reply: Reply) -> Result<R::Output, RpcError> {
    serde_json::from_value(reply?).map_err(|_| unreadable())
}

impl Net {
    pub fn new(link: impl Link + 'static) -> (Self, mpsc::UnboundedReceiver<()>) {
        let (wake, woken) = mpsc::unbounded();
        let net = Self {
            status: RwSignal::new(Connection::Connecting),
            problem: RwSignal::new(None),
            access: StoredValue::new(Access::Full),
            inner: StoredValue::new_local(Rc::new(Inner {
                link: Rc::new(link),
                pictures: RefCell::new(pictures::none()),
                transport: RefCell::default(),
                pending: RefCell::default(),
                last_id: Cell::new(0),
                arrivals: RefCell::default(),
                wake: RefCell::new(wake),
            })),
        };
        (net, woken)
    }

    fn inner(&self) -> Rc<Inner> {
        self.inner.get_value()
    }

    /// The way to the machine, for files.
    pub fn link(&self) -> Rc<dyn Link> {
        self.inner().link.clone()
    }

    /// Whether calls can be sent now. Not tracked; read [`Net::status`] in views.
    pub fn is_live(&self) -> bool {
        self.status
            .try_with_untracked(|status| *status == Connection::Live)
            .unwrap_or(false)
    }

    /// Waits until calls can be sent.
    pub async fn once_live(&self) {
        if self.is_live() {
            return;
        }
        let (arrival, arrived) = oneshot::channel();
        self.inner().arrivals.borrow_mut().push(arrival);
        let _ = arrived.await;
    }

    fn is_unpaired(&self) -> bool {
        self.status
            .with_untracked(|status| *status == Connection::Unpaired)
    }

    /// Asks the server for something. The call is sent at once, awaited or not.
    ///
    /// Fails with a readable error when the connection is down or drops meanwhile, and
    /// when a read-only device calls something that needs full access.
    pub fn call<R: Rpc>(
        &self,
        call: R,
    ) -> impl Future<Output = Result<R::Output, RpcError>> + use<R> {
        let (tx, rx) = oneshot::channel();
        self.call_then(call, move |reply| {
            // The caller may have been unmounted.
            let _ = tx.send(reply);
        });
        async move { rx.await.unwrap_or_else(|_| Err(dropped())) }
    }

    /// Same as [`Net::call`], but `then` runs before the next frame is read. Needed
    /// where a reply must be applied before the changes that follow it.
    pub fn call_then<R: Rpc>(
        &self,
        call: R,
        then: impl FnOnce(Result<R::Output, RpcError>) + 'static,
    ) {
        if R::FULL_ACCESS && self.access.get_value() == Access::ReadOnly {
            let more = crate::remote::more_access();
            let message = tf!(
                "This device is read-only. {more}",
                "Cet appareil est en lecture seule. {more}"
            );
            return then(Err(RpcError::new(ErrorCode::Forbidden, message)));
        }
        self.send(
            call.into_call(),
            Box::new(move |reply| then(decode::<R>(reply))),
        );
    }

    fn send(&self, call: rpc::Call, waiter: Waiter) {
        let inner = self.inner();
        let outbox = match &*inner.transport.borrow() {
            Transport::Open(outbox) => outbox.clone(),
            Transport::None => return waiter(Err(not_connected())),
            #[cfg(any(debug_assertions, feature = "demo"))]
            Transport::Demo(answer) => return answer(call, waiter),
        };
        let id = inner.last_id.get() + 1;
        let Ok(text) = serde_json::to_string(&ClientFrame { id, call }) else {
            return waiter(Err(too_old()));
        };
        // The server would end the connection, and every call that waits with it.
        if let Err(error) = check_size(text.len()) {
            return waiter(Err(error));
        }
        inner.last_id.set(id);
        if outbox.send(&text) {
            inner.pending.borrow_mut().insert(id, waiter);
        } else {
            waiter(Err(not_connected()));
        }
    }

    pub fn settle(&self, id: u64, outcome: Outcome) {
        // Taken out before it runs, since it may send another call.
        let waiter = self.inner().pending.borrow_mut().remove(&id);
        if let Some(waiter) = waiter {
            waiter(match outcome {
                Outcome::Ok(value) => Ok(value),
                Outcome::Err(error) => Err(error),
            });
        }
    }

    /// Calls can be sent from now on, as far as this access goes.
    pub fn greeted(&self, access: Access) {
        self.access.set_value(access);
        self.status.set(Connection::Live);
        put(&self.problem, None);
        for arrival in self.inner().arrivals.take() {
            let _ = arrival.send(());
        }
    }

    /// Closes the connection and fails every call still waiting.
    pub fn hang_up(&self, next: Connection) {
        let inner = self.inner();
        if let Transport::Open(outbox) = inner.transport.take() {
            outbox.close();
        }
        put(&self.status, next);
        let pending = std::mem::take(&mut *inner.pending.borrow_mut());
        for waiter in pending.into_values() {
            waiter(Err(dropped()));
        }
    }

    /// Tries again now: a button, the network coming back, the page becoming visible.
    pub fn wake(&self) {
        let _ = self.inner().wake.borrow().unbounded_send(());
    }

    /// For a connection that starts again after it was stopped: what [`Net::wake`] wakes now.
    pub fn listen(&self) -> mpsc::UnboundedReceiver<()> {
        let (wake, woken) = mpsc::unbounded();
        self.inner().wake.replace(wake);
        woken
    }

    /// Pairs this browser, then connects.
    pub async fn pair(&self, code: &str) -> Result<(), RpcError> {
        self.link().pair(code).await?;
        self.wake();
        Ok(())
    }

    /// Forgets this browser's session. The pairing screen follows.
    pub async fn log_out(&self) -> Result<(), RpcError> {
        self.link().log_out().await?;
        self.hang_up(Connection::Unpaired);
        Ok(())
    }

    #[cfg(any(debug_assertions, feature = "demo"))]
    pub fn start_demo(&self, answer: impl Fn(rpc::Call, Waiter) + 'static) {
        self.inner()
            .transport
            .replace(Transport::Demo(Rc::new(answer)));
        self.status.set(Connection::Live);
    }
}

/// Connects, and stays connected until the page closes.
pub fn start(app: App, woken: mpsc::UnboundedReceiver<()>) {
    let net = app.net;
    window_event_listener(leptos::ev::online, move |_| net.wake());
    window_event_listener(leptos::ev::offline, move |_| net.wake());
    document_visible(move || net.wake());
    spawn_local(stay_connected(app, woken));
}

/// Why a connection ended.
enum End {
    Unpaired,
    Incompatible(Side),
    Barred,
    /// Could not connect, or lost it after `lived` milliseconds.
    Lost {
        lived: i64,
    },
    /// The link says why and when it tries again.
    Later {
        wait_ms: u32,
        problem: String,
    },
}

/// Connects again each time the connection ends, for as long as this is awaited.
pub async fn stay_connected(listener: impl Listener, mut woken: mpsc::UnboundedReceiver<()>) {
    let net = listener.net();
    let mut attempt = 0;
    loop {
        match connect(listener, &mut woken).await {
            End::Incompatible(old) => {
                net.hang_up(Connection::Incompatible(old));
                woken.next().await;
            }
            End::Barred => {
                net.hang_up(Connection::Barred);
                woken.next().await;
            }
            End::Unpaired => {
                net.hang_up(Connection::Unpaired);
                // `online` and `visible` wake us too. Asking the server again is harmless.
                woken.next().await;
                attempt = 0;
            }
            // A connection that opened and broke, which the link is already repairing.
            End::Lost { .. } if net.link().returns_by_itself() => {
                put(&net.problem, None);
                net.hang_up(Connection::Retrying);
            }
            End::Later { wait_ms, problem } => {
                put(&net.problem, Some(problem));
                pause(net, &mut woken, wait_ms).await;
            }
            End::Lost { lived } => {
                // An earlier reason is not the one of now.
                put(&net.problem, None);
                attempt = if lived >= HEALTHY_MS { 0 } else { attempt + 1 };
                let wait = backoff::delay_ms(attempt, js_sys::Math::random());
                pause(net, &mut woken, wait as u32).await;
            }
        }
        // One wake-up is enough for however many arrived.
        while woken.next().now_or_never().flatten().is_some() {}
    }
}

/// Waits for the next attempt, or for someone who wants it now.
async fn pause(net: Net, woken: &mut mpsc::UnboundedReceiver<()>, wait_ms: u32) {
    net.hang_up(if window().navigator().on_line() {
        Connection::Waiting {
            retry_at: now() + Millis::from(wait_ms),
        }
    } else {
        Connection::Offline
    });
    select(TimeoutFuture::new(wait_ms), woken.next()).await;
    net.status.set(Connection::Retrying);
}

async fn connect(listener: impl Listener, woken: &mut mpsc::UnboundedReceiver<()>) -> End {
    let net = listener.net();
    let Channel { outbox, mut frames } = match net.link().connect().await {
        Ok(channel) => channel,
        Err(Refusal::Unpaired) => return End::Unpaired,
        Err(Refusal::Incompatible(old)) => return End::Incompatible(old),
        Err(Refusal::Barred) => return End::Barred,
        Err(Refusal::Unreachable) => return End::Lost { lived: 0 },
        Err(Refusal::Later { wait_ms, problem }) => return End::Later { wait_ms, problem },
    };
    let hello = select(frames.next(), TimeoutFuture::new(HELLO_MS)).await;
    let Either::Left((Some(ServerFrame::Hello(hello)), _)) = hello else {
        outbox.close();
        return End::Lost { lived: 0 };
    };
    if let Err(old) = Offer::CLIENT.accepts(hello.offer()) {
        outbox.close();
        return End::Incompatible(old);
    }
    net.inner().transport.replace(Transport::Open(outbox));
    listener.greet(*hello);
    pump(listener, &mut frames, woken).await
}

/// Applies a `Hello`, the first one or one after a lag, and subscribes again to what is
/// on screen.
pub fn greet(app: App, hello: Hello) {
    let previous = app
        .shell
        .server
        .with_untracked(|server| server.as_ref().map(|s| s.version.clone()));
    // The page of the app comes with the app, and the one of Connect with Connect: loading it
    // again changes nothing.
    let from_machine = crate::phone::get().is_none() && crate::remote::get().is_none();
    let is_outdated = previous.is_some_and(|version| version != hello.server_version);
    if is_outdated && from_machine {
        app.ui.toasts.updated(&hello.server_version);
    }
    let access = hello.access;
    app.shell.hello(hello);
    app.git.clear();
    app.net.greeted(access);
    app.open.resume();
    app.terminals.resume();
    app.pages.resume();
}

/// Reads frames until the connection ends, probing it when it is silent.
async fn pump(
    listener: impl Listener,
    frames: &mut LocalBoxStream<'static, ServerFrame>,
    woken: &mut mpsc::UnboundedReceiver<()>,
) -> End {
    let net = listener.net();
    let started = now();
    let lost = || End::Lost {
        lived: now() - started,
    };
    let mut probing = false;
    let mut due = started + QUIET_MS;
    loop {
        let wait = (due - now()).clamp(0, QUIET_MS) as u32;
        let interruption = select(TimeoutFuture::new(wait), woken.next());
        match select(frames.next(), interruption).await {
            // `log_out` hangs up from outside this loop.
            Either::Left((None, _)) if net.is_unpaired() => return End::Unpaired,
            Either::Left((None, _)) => return lost(),
            Either::Left((Some(frame), _)) => {
                probing = false;
                due = now() + QUIET_MS;
                listener.receive(frame);
            }
            Either::Right((Either::Left(_), _)) if probing => return lost(),
            // Silence, or the page came back after a sleep: is anyone there?
            Either::Right(_) => {
                probing = true;
                due = now() + PROBE_MS;
                net.call_then(Ping {}, |_| {});
            }
        }
    }
}

/// Applies one frame.
pub fn receive(app: App, frame: ServerFrame) {
    match frame {
        ServerFrame::Reply { id, outcome } => app.net.settle(id, outcome),
        ServerFrame::Shell { change } => {
            let gone = match &change {
                ShellChange::ThreadRemoved { id } => Some(id.clone()),
                _ => None,
            };
            app.shell.apply(change);
            if gone.is_some() && app.router.thread_untracked() == gone {
                app.router.replace(Route::New { project: None });
            }
        }
        ServerFrame::Thread {
            thread_id,
            seq,
            change,
        } => app.open.change(&thread_id, seq, change),
        ServerFrame::Terminal { terminal_id, event } => app.terminals.event(&terminal_id, event),
        ServerFrame::Browser { tab_id, frame } => app.pages.frame(&tab_id, frame),
        ServerFrame::Dictation { id, event } => app.dictation.event(&id, event),
        // We missed frames, but no reply. Another `Hello` follows, which starts afresh.
        ServerFrame::GitProgress { progress } => app.git.follow(progress),
        ServerFrame::Lagged | ServerFrame::Unknown => {}
        ServerFrame::Hello(hello) => greet(app, *hello),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::rpc::{GitDraftMessage, TurnInterrupt};
    use std::rc::Rc;

    type Slot<T> = Rc<RefCell<Option<Result<T, RpcError>>>>;

    fn capture<R: Rpc>(net: Net, call: R) -> Slot<R::Output> {
        let slot = Rc::new(RefCell::new(None));
        let filled = slot.clone();
        net.call_then(call, move |reply| {
            filled.replace(Some(reply));
        });
        slot
    }

    fn with_net(test: impl FnOnce(Net)) {
        Owner::new().with(|| test(Net::new(Direct).0));
    }

    #[test]
    fn only_a_message_over_the_limit_stays_here() {
        assert_eq!(check_size(0), Ok(()));
        assert_eq!(check_size(MAX_CLIENT_MESSAGE), Ok(()));
        let error = check_size(MAX_CLIENT_MESSAGE + 1).unwrap_err();
        assert!(error.message.contains("(9 MiB, and at most 8 MiB pass)"));
    }

    #[test]
    fn calls_without_a_connection_fail_at_once() {
        with_net(|net| {
            let reply = capture(net, Ping {});
            assert_eq!(reply.take(), Some(Err(not_connected())));
        });
    }

    #[test]
    fn read_only_devices_are_refused_before_asking_the_server() {
        with_net(|net| {
            net.access.set_value(Access::ReadOnly);
            let call = TurnInterrupt {
                thread_id: "t".into(),
            };
            let reply = capture(net, call).take().unwrap().unwrap_err();
            assert_eq!(reply.code, ErrorCode::Forbidden);
        });
    }

    #[test]
    fn hanging_up_fails_every_waiting_call_after_the_status_changed() {
        with_net(|net| {
            net.status.set(Connection::Live);
            let seen = Rc::new(RefCell::new(Vec::new()));
            for id in 1..=2 {
                let seen = seen.clone();
                net.inner().pending.borrow_mut().insert(
                    id,
                    Box::new(move |reply| {
                        seen.borrow_mut().push((net.is_live(), reply.unwrap_err()));
                    }),
                );
            }
            net.hang_up(Connection::Retrying);
            assert_eq!(*seen.borrow(), [(false, dropped()), (false, dropped())]);
            assert!(net.inner().pending.borrow().is_empty());
            net.settle(1, Outcome::Ok(serde_json::Value::Null));
        });
    }

    #[test]
    fn a_reply_may_send_another_call() {
        with_net(|net| {
            let again = Rc::new(Cell::new(false));
            let called = again.clone();
            net.inner().pending.borrow_mut().insert(
                1,
                Box::new(move |_| net.call_then(Ping {}, move |_| called.set(true))),
            );
            net.settle(1, Outcome::Ok(serde_json::Value::Null));
            assert!(again.get());
        });
    }

    #[test]
    fn replies_of_another_shape_are_an_error_not_a_panic() {
        let ok = decode::<GitDraftMessage>(Ok(serde_json::json!("fix: x")));
        assert_eq!(ok, Ok("fix: x".to_owned()));
        let bad = decode::<GitDraftMessage>(Ok(serde_json::json!({ "a": 1 })));
        assert_eq!(bad, Err(unreadable()));
        assert_eq!(decode::<Ping>(Ok(serde_json::Value::Null)), Ok(()));
    }
}

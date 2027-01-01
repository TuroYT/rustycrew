//! The server behind the window: the one already running on the data folder, or our own.

use crate::{
    folder::Folder,
    site::{self, Site},
};
use anyhow::Context;
use rustycrew_i18n::t;
use rustycrew_proto::StatusReason;
use rustycrew_server::{
    Config, Shared,
    config::{DEFAULT_PORT, LockError},
    http::Server,
};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::oneshot, task::JoinHandle, time::sleep};

const PORT: &str = "port.json";
/// Another server on this folder may be starting, or stopping.
const PATIENCE: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_millis(250);
const PORT_TRIES: usize = 4;

#[derive(Clone)]
pub enum News {
    Ready(Site),
    /// There is no server, and why.
    Failed(String),
}

#[derive(Clone)]
pub struct Backend(Arc<Inner>);

struct Inner {
    folder: Folder,
    runtime: Handle,
    tell: Box<dyn Fn(News) + Send + Sync>,
    opening: AtomicBool,
    own: Mutex<Option<Own>>,
}

/// The server this program runs itself.
struct Own {
    app: Shared,
    stop: oneshot::Sender<()>,
    ended: JoinHandle<()>,
}

impl Backend {
    pub fn new(
        folder: Folder,
        runtime: Handle,
        tell: impl Fn(News) + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Inner {
            folder,
            runtime,
            tell: Box::new(tell),
            opening: AtomicBool::new(false),
            own: Mutex::default(),
        }))
    }

    /// Finds or starts a server and tells the outcome. Once at a time.
    pub fn open(&self) {
        if self.0.opening.swap(true, Ordering::AcqRel) {
            return;
        }
        let backend = self.clone();
        self.0.runtime.spawn(async move {
            let news = match backend.reach().await {
                Ok(site) => News::Ready(site),
                Err(error) => {
                    tracing::error!("could not start: {error:#}");
                    News::Failed(format!("{error:#}"))
                }
            };
            backend.0.opening.store(false, Ordering::Release);
            (backend.0.tell)(news);
        });
    }

    async fn reach(&self) -> anyhow::Result<Site> {
        let started = Instant::now();
        loop {
            if let Some(site) = self.attach().await? {
                return Ok(site);
            }
            match bind(&self.0.folder).await {
                Ok(server) => {
                    self.run(server);
                    return self.attach().await?.context(t!(
                        "the server started but does not answer",
                        "le serveur a démarré mais ne répond pas"
                    ));
                }
                Err(error) if is_running(&error) && started.elapsed() < PATIENCE => {
                    sleep(PAUSE).await;
                }
                Err(error) if is_running(&error) => {
                    return Err(error.context(t!(
                        "the server does not answer, stop it and try again",
                        "le serveur ne répond pas, arrêtez-le puis réessayez"
                    )));
                }
                Err(error) => return Err(error),
            }
        }
    }

    async fn attach(&self) -> anyhow::Result<Option<Site>> {
        let folder = self.0.folder.clone();
        tokio::task::spawn_blocking(move || site::attach(&folder)).await?
    }

    fn run(&self, server: Server) {
        let app = server.app.clone();
        let (stop, stopped) = oneshot::channel();
        let backend = self.clone();
        tracing::info!(address = %server.local_addr(), "server started");
        let ended = self.0.runtime.spawn(async move {
            let result = server
                .run(async {
                    let _ = stopped.await;
                })
                .await;
            // Still there means that nobody asked for the end.
            if backend.own().take().is_some() {
                let reason = result.err().map_or_else(
                    || t!("the server stopped", "le serveur s’est arrêté").into(),
                    |error| format!("{error:#}"),
                );
                tracing::error!("the server stopped by itself: {reason}");
                (backend.0.tell)(News::Failed(reason));
            }
        });
        *self.own() = Some(Own { app, stop, ended });
    }

    /// How many threads end with our own server. None do when it is somebody else's.
    pub async fn working(&self) -> usize {
        let Some(app) = self.own().as_ref().map(|own| own.app.clone()) else {
            return 0;
        };
        match app.store.threads(false).await {
            Ok(threads) => threads
                .iter()
                // Quitting also ends what only runs on: a server.
                .filter(|thread| {
                    thread.status.is_busy()
                        || matches!(thread.reason, Some(StatusReason::Background { .. }))
                })
                .count(),
            Err(error) => {
                tracing::error!("could not count the working agents: {error}");
                0
            }
        }
    }

    /// Ends our own server with its agents. Somebody else's stays.
    pub async fn close(&self) {
        let Some(own) = self.own().take() else {
            return;
        };
        let _ = own.stop.send(());
        let _ = own.ended.await;
        tracing::info!("server stopped");
    }

    fn own(&self) -> MutexGuard<'_, Option<Own>> {
        self.0.own.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The web client keeps its preferences per address, so the port of last time comes first.
async fn bind(folder: &Folder) -> anyhow::Result<Server> {
    let last = folder.read::<u16>(PORT);
    let mut server = bind_to(folder, last.unwrap_or(DEFAULT_PORT)).await;
    // A program that was being started when the last server ended may hold its port a moment.
    for _ in 0..PORT_TRIES {
        if last.is_none() || !is_port_taken(&server) {
            break;
        }
        sleep(PAUSE).await;
        server = bind_to(folder, last.unwrap_or(DEFAULT_PORT)).await;
    }
    if is_port_taken(&server) && last.is_some_and(|port| port != DEFAULT_PORT) {
        server = bind_to(folder, DEFAULT_PORT).await;
    }
    if is_port_taken(&server) {
        server = bind_to(folder, 0).await;
    }
    let server = server?;
    let port = server.local_addr().port();
    if last != Some(port)
        && let Err(error) = folder.write(PORT, &port)
    {
        tracing::warn!("could not keep the port: {error}");
    }
    Ok(server)
}

async fn bind_to(folder: &Folder, port: u16) -> anyhow::Result<Server> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut config = Config::new(folder.home().to_owned(), address);
    // Tests start servers too, and must not read the conversations of who runs them.
    config.count_history = !cfg!(test);
    config.keep_awake = !cfg!(test);
    if !cfg!(test) {
        config.releases = rustycrew_server::updates::GITHUB.into();
    }
    Server::bind(config).await
}

fn is_port_taken(bound: &anyhow::Result<Server>) -> bool {
    let in_use = |cause: &(dyn std::error::Error + 'static)| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|cause| cause.kind() == io::ErrorKind::AddrInUse)
    };
    bound.as_ref().is_err_and(|error| error.chain().any(in_use))
}

fn is_running(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<LockError>(),
        Some(LockError::AlreadyRunning { .. })
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use tokio::sync::mpsc;

    fn folder() -> (tempfile::TempDir, Folder) {
        let home = tempfile::tempdir().unwrap();
        let folder = Folder::create(home.path()).unwrap();
        // Never the port of a server that really runs on this machine.
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        folder.write(PORT, &port).unwrap();
        (home, folder)
    }

    fn backend(folder: &Folder) -> (Backend, mpsc::UnboundedReceiver<News>) {
        let (tell, news) = mpsc::unbounded_channel();
        let tell = move |news| {
            let _ = tell.send(news);
        };
        (Backend::new(folder.clone(), Handle::current(), tell), news)
    }

    async fn ready(news: &mut mpsc::UnboundedReceiver<News>) -> Site {
        match news.recv().await.unwrap() {
            News::Ready(site) => site,
            News::Failed(reason) => panic!("{reason}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_window_starts_a_server_signs_in_once_and_takes_it_along() {
        let (_home, folder) = folder();
        let (first, mut news) = backend(&folder);
        first.open();
        let site = ready(&mut news).await;
        assert_eq!(first.working().await, 0);

        // Another program on the same folder uses that server and leaves it alone.
        let (second, mut other) = backend(&folder);
        second.open();
        assert!(ready(&mut other).await == site);
        second.close().await;
        first.open();
        assert!(ready(&mut news).await == site);

        first.close().await;
        assert!(site::attach(&folder).unwrap().is_none());
        assert!(news.try_recv().is_err(), "an asked end is no failure");

        // The session and the port outlive the server.
        first.open();
        assert!(ready(&mut news).await == site);
        first.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_taken_port_is_replaced_and_remembered() {
        let (_home, folder) = folder();
        let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = taken.local_addr().unwrap().port();
        folder.write(PORT, &port).unwrap();
        let (backend, mut news) = backend(&folder);
        backend.open();
        let site = ready(&mut news).await;
        let used = folder.read::<u16>(PORT).unwrap();
        assert_ne!(used, port);
        assert_eq!(site.url, format!("http://127.0.0.1:{used}"));
        backend.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_that_cannot_start_says_why_and_can_be_tried_again() {
        let (home, folder) = folder();
        let database = home.path().join("rustycrew.sqlite");
        std::fs::create_dir(&database).unwrap();
        let (backend, mut news) = backend(&folder);
        backend.open();
        let Some(News::Failed(reason)) = news.recv().await else {
            panic!("it started")
        };
        assert!(reason.contains("cannot open the database"), "{reason}");
        std::fs::remove_dir(&database).unwrap();
        backend.open();
        ready(&mut news).await;
        backend.close().await;
    }
}

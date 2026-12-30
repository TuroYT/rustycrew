//! Accepts connections. In place of `axum::serve`, which waits for a request without end.

use axum::{
    Router,
    extract::{ConnectInfo, Request},
    serve::Listener,
};
use hyper::{
    server::conn::http1,
    service::{Service, service_fn},
};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use std::{
    net::SocketAddr,
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinSet,
    time::sleep,
};

/// How long a connection may take to say what it wants.
#[derive(Clone, Copy, Debug)]
pub(super) struct Patience {
    /// Until the headers of its first request are complete.
    pub first: Duration,
    /// The same for each later one. This counts the quiet time before it too, so it is longer
    /// than proxies keep a connection that they do not use: 90 s for Traefik, 2 min for Caddy.
    pub next: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(30),
            next: Duration::from_secs(150),
        }
    }
}

/// Serves until `stopping` turns true, then until the open requests are done. Dropping it ends
/// them. WebSockets are no longer part of it once they are open.
pub(super) async fn serve(
    mut listener: TcpListener,
    router: Router,
    patience: Patience,
    mut stopping: watch::Receiver<bool>,
) {
    let mut open = JoinSet::new();
    loop {
        tokio::select! {
            // Waits and tries again when the system has no more room.
            (stream, address) = Listener::accept(&mut listener) => {
                let _ = stream.set_nodelay(true);
                let router = router.clone();
                open.spawn(connection(stream, address, router, patience, stopping.clone()));
            }
            Some(_) = open.join_next() => {}
            () = async { drop(stopping.wait_for(|stopping| *stopping).await) } => break,
        }
    }
    drop(listener);
    while open.join_next().await.is_some() {}
}

async fn connection(
    stream: TcpStream,
    address: SocketAddr,
    router: Router,
    patience: Patience,
    mut stopping: watch::Receiver<bool>,
) {
    let asked = Arc::new(AtomicBool::new(false));
    let has_asked = asked.clone();
    let router = TowerToHyperService::new(router);
    let service = service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
        asked.store(true, Ordering::Relaxed);
        let mut request: Request = request.map(axum::body::Body::new);
        request.extensions_mut().insert(ConnectInfo(address));
        router.call(request)
    });
    let serving = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(patience.next)
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    let mut serving = pin!(serving);
    let mut first = pin!(sleep(patience.first));
    let (mut waits, mut leaves) = (true, false);
    loop {
        tokio::select! {
            ended = serving.as_mut() => {
                if let Err(error) = ended {
                    tracing::debug!("connection ended: {error}");
                }
                return;
            }
            () = first.as_mut(), if waits => {
                if !has_asked.load(Ordering::Relaxed) {
                    return;
                }
                waits = false;
            }
            _ = stopping.wait_for(|stopping| *stopping), if !leaves => {
                leaves = true;
                serving.as_mut().graceful_shutdown();
            }
        }
    }
}

//! Routes, sessions and the rules that every request obeys.

mod account;
mod adding;
mod entry;
mod link;
mod members;
mod serving;
#[cfg(test)]
mod tests;

use crate::{
    Config, backup, codes,
    limits::{Key, Limits, Wait},
    links::Links,
    passwords::{Busy, Passwords},
    relay::{Budget, Relay},
    store::{Store, Visit},
    throttle::Throttle,
    util::{digest, now, random_bytes},
};
use anyhow::Context;
use axum::{
    Json, Router,
    body::Body,
    extract::{
        ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, Query, Request, State,
        rejection::JsonRejection,
    },
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, delete, get, post, put},
};
use futures_util::{StreamExt, stream};
use rustycrew_assets::Assets;
use rustycrew_connect_api::{
    PAGE_MARK, Public, Role, Session, Settings,
    link::{LIST_PATIENCE, MachineList},
};
use rustycrew_proto::{ErrorCode, RpcError};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fmt::Display,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::watch,
    time::{Instant, timeout_at},
};

/// The largest request is a name, two passwords and some words around them.
const MAX_BODY: usize = 16 * 1024;
/// How long it may take to arrive.
const BODY_TIME: Duration = Duration::from_secs(30);
/// How long open requests may take to finish when the server stops.
const DRAIN: Duration = Duration::from_secs(5);
/// How often what has had its time is deleted.
const PURGE_EVERY: Duration = Duration::from_secs(60 * 60);
/// Pages of one account that may wait for a change of its list of machines.
const MOST_WAITING: u32 = 32;

/// The cookie of the session.
const SESSION: &str = "__Host-rustycrew_connect";
/// The cookie of a browser that signed in before. It opens nothing.
const BROWSER: &str = "__Host-rustycrew_browser";

/// Everything a request handler may need.
pub(crate) struct App {
    config: Config,
    store: Store,
    limits: Limits,
    passwords: Passwords,
    assets: Assets,
    relay: Arc<Relay>,
    links: Arc<Links>,
    throttle: Throttle,
    /// For each account, the requests that wait for a change of its list.
    waiting: Mutex<HashMap<String, u32>>,
    /// Turns true when the server stops.
    stopping: watch::Receiver<bool>,
}

type Shared = Arc<App>;

/// A bound server, ready to run.
pub struct Server {
    app: Shared,
    listener: TcpListener,
    stop: watch::Sender<bool>,
}

impl Server {
    /// Opens the database and binds the port. Prints a setup code while there is no owner.
    pub async fn bind(config: Config) -> anyhow::Result<Self> {
        if backup::apply_restored(&config.data)? {
            tracing::info!("the restored backup is in place");
        }
        let (stop, stopping) = watch::channel(false);
        let app = Arc::new(App::open(config, stopping)?);
        let listen = app.config.listen;
        let listener = TcpListener::bind(listen)
            .await
            .with_context(|| format!("cannot listen on {listen}"))?;
        let code = codes::new();
        if app.store.offer_setup(codes::hash(&code)).await? {
            // Not a line of the log: it must be found, and read without its colours.
            println!(
                "\nThis server has no owner yet. Open {} and type this setup code:\n\n    {code}\n",
                app.config.origin
            );
        }
        if !app.assets.is_built().await {
            tracing::warn!("this program was built without the web client");
        }
        tracing::info!("listening on {listen} for {}", app.config.origin);
        Ok(Self {
            app,
            listener,
            stop,
        })
    }

    /// Serves until `stop` resolves.
    pub async fn run(self, stop: impl Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
        let stopped = self.app.stopping.clone();
        let app = self.app.clone();
        let serving = serving::serve(
            self.listener,
            router(self.app),
            serving::Patience::default(),
            stopped,
        );
        let mut serving = tokio::spawn(serving);
        let purging = tokio::spawn(purge(app));
        let served = tokio::select! {
            () = stop => {
                self.stop.send_replace(true);
                if tokio::time::timeout(DRAIN, &mut serving).await.is_err() {
                    serving.abort();
                }
                Ok(())
            }
            ended = &mut serving => ended.context("the web server stopped"),
        };
        purging.abort();
        served
    }
}

/// At the start, then every hour.
async fn purge(app: Shared) {
    let mut every = tokio::time::interval(PURGE_EVERY);
    loop {
        every.tick().await;
        if let Err(error) = app.store.purge(now()).await {
            tracing::error!("cannot delete what expired: {error:#}");
        }
    }
}

impl App {
    fn open(config: Config, stopping: watch::Receiver<bool>) -> anyhow::Result<Self> {
        Ok(Self {
            store: Store::open(&config.database())?,
            limits: Limits::default(),
            passwords: Passwords::new()?,
            assets: Assets::default(),
            relay: Arc::new(Relay::new(random_bytes(), Budget::default())),
            links: Arc::default(),
            throttle: Throttle::default(),
            waiting: Mutex::default(),
            stopping,
            config,
        })
    }
}

fn router(app: Shared) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/state", get(entry::state))
        .route("/api/public", get(public))
        .route("/api/sign-up", post(account::sign_up))
        .route("/api/account/delete", post(account::delete))
        .route("/api/overview", get(account::overview))
        .route(
            "/api/registration",
            get(account::registration).put(account::save_registration),
        )
        .route("/api/legal", get(account::legal).put(account::save_legal))
        .route("/api/setup", post(entry::set_up))
        .route("/api/reset", post(entry::reset))
        .route("/api/sign-in", post(entry::sign_in))
        .route("/api/sign-out", post(entry::sign_out))
        .route("/api/password", post(entry::change_password))
        .route("/api/sessions", get(sessions))
        .route("/api/sessions/{id}", delete(end_session))
        .route("/api/members", get(members::list))
        .route(
            "/api/members/{id}",
            put(members::disable).delete(members::delete),
        )
        .route("/api/invitations", post(members::invite))
        .route("/api/invitations/{id}", delete(members::cancel))
        .route("/api/join/look", post(members::look))
        .route("/api/join", post(members::join))
        .route("/api/machines", get(machines))
        .route("/api/machines/{id}", delete(remove_machine))
        .route("/api/settings", get(settings).put(save_settings))
        .route("/api/restored", delete(forget_restore))
        .route("/api/{*rest}", any(async || Failure::not_found()))
        .route("/api/links/{code}", get(adding::look).post(adding::ask))
        .route("/link/new", get(adding::upgrade))
        .route("/link/machine", get(link::machine))
        .route("/link/client", get(link::client))
        .route("/link/{*rest}", any(async || Failure::not_found()))
        .fallback(page)
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

fn from_our_page(app: &App, headers: &HeaderMap) -> bool {
    let origin = headers.get(header::ORIGIN);
    origin.is_some_and(|origin| origin.as_bytes() == app.config.origin.as_bytes())
}

/// A body that fails when it has not arrived in time.
fn in_time(body: Body, time: Duration) -> Body {
    let until = Instant::now() + time;
    let parts = stream::unfold(body.into_data_stream(), move |mut parts| async move {
        let part = match timeout_at(until, parts.next()).await {
            Ok(part) => part?,
            Err(late) => Err(axum::Error::new(late)),
        };
        Some((part, parts))
    });
    Body::from_stream(parts)
}

/// Refuses writes that do not come from our own page, and hardens every response.
async fn guard(State(app): State<Shared>, request: Request, next: Next) -> Response {
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    let ours = from_our_page(&app, request.headers());
    let mut response = if reads || ours {
        next.run(request.map(|body| in_time(body, BODY_TIME))).await
    } else {
        let message = format!(
            "This server is set up for {}. Open it at that address.",
            app.config.origin
        );
        Failure::new(StatusCode::FORBIDDEN, ErrorCode::Forbidden, message).into_response()
    };
    let fixed = [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (
            HeaderName::from_static("cross-origin-opener-policy"),
            "same-origin",
        ),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
    ];
    let headers = response.headers_mut();
    for (name, value) in fixed {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(
            "default-src 'none'; frame-ancestors 'none'",
        ));
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    response
}

/// An error with its HTTP status. The body is an [`RpcError`].
#[derive(Debug)]
struct Failure(StatusCode, RpcError);

type Reply<T> = Result<T, Failure>;

impl Failure {
    fn new(status: StatusCode, code: ErrorCode, message: impl Into<String>) -> Self {
        Self(status, RpcError::new(code, message))
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, ErrorCode::Invalid, message)
    }

    fn forbidden(message: &str) -> Self {
        Self::new(StatusCode::FORBIDDEN, ErrorCode::Forbidden, message)
    }

    /// Also for what belongs to another account.
    fn not_found() -> Self {
        const GONE: &str = "It is not there any more.";
        Self::new(StatusCode::NOT_FOUND, ErrorCode::NotFound, GONE)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(self.1)).into_response()
    }
}

/// Anything unexpected: the log has the cause, the visitor a message without internals.
impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(error: E) -> Self {
        tracing::error!("{:#}", error.into());
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ErrorCode::Internal,
            "Something went wrong on the server. Its log has the details.",
        )
    }
}

fn too_many(Wait(wait): Wait) -> Failure {
    let seconds = wait.max(0) / 1000 + 1;
    let time = if seconds < 60 {
        format!("{seconds} s")
    } else {
        format!("{} min", (seconds + 59) / 60)
    };
    let message = format!("Too many attempts. Try again in {time}.");
    Failure::new(StatusCode::TOO_MANY_REQUESTS, ErrorCode::Conflict, message)
}

fn busy(_: Busy) -> Failure {
    Failure::new(
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Conflict,
        "Many people are signing in. Try again in a moment.",
    )
}

/// The body of a request, or why it cannot be read.
fn body<T>(body: Result<Json<T>, JsonRejection>) -> Reply<T> {
    match body {
        Ok(Json(value)) => Ok(value),
        Err(error) => Err(Failure::new(
            error.status(),
            ErrorCode::Invalid,
            "The server did not understand this page. Reload it.",
        )),
    }
}

/// The value of a cookie of this name.
fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

/// The digest of the token in a cookie.
fn cookie_digest(headers: &HeaderMap, name: &str) -> Option<String> {
    cookie(headers, name).map(digest)
}

/// Where a request comes from.
struct Visitor(IpAddr);

impl FromRequestParts<Shared> for Visitor {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, app: &Shared) -> Reply<Self> {
        let ConnectInfo(peer) = ConnectInfo::<SocketAddr>::from_request_parts(parts, app).await?;
        Ok(Self(app.config.proxies.visitor(peer.ip(), &parts.headers)))
    }
}

impl Visitor {
    fn key(&self) -> Key {
        Key::Address(crate::address::household(self.0))
    }
}

impl Display for Visitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

fn signed_out() -> Failure {
    Failure::new(
        StatusCode::UNAUTHORIZED,
        ErrorCode::Forbidden,
        "You are signed out. Sign in again.",
    )
}

/// Handlers that take it are for people who are signed in.
struct SignedIn(Visit);

impl FromRequestParts<Shared> for SignedIn {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, app: &Shared) -> Reply<Self> {
        match entry::visit(app, &parts.headers).await? {
            Some(visit) => Ok(Self(visit)),
            None => Err(signed_out()),
        }
    }
}

/// Handlers that take it are for the owner of the server.
struct Owner(Visit);

impl FromRequestParts<Shared> for Owner {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, app: &Shared) -> Reply<Self> {
        let SignedIn(visit) = SignedIn::from_request_parts(parts, app).await?;
        match visit.account.role {
            Role::Owner => Ok(Self(visit)),
            Role::Member => Err(Failure::forbidden(
                "Only the owner of this server can do that.",
            )),
        }
    }
}

async fn healthz(State(app): State<Shared>) -> Reply<&'static str> {
    app.store.check().await?;
    Ok("ok")
}

async fn page(State(app): State<Shared>, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    if !matches!(method, Method::GET | Method::HEAD) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let head = format!("<meta name=\"{PAGE_MARK}\" />");
    app.assets.serve(uri.path(), &headers, &head).await
}

/// What someone who is not signed in may know.
async fn public(State(app): State<Shared>) -> Reply<Json<Public>> {
    let legal = app.store.legal().await?;
    let legal = legal.is_filled().then_some(legal);
    Ok(Json(Public {
        sign_up: legal.is_some() && app.store.registration().await?.open,
        legal,
    }))
}

async fn sessions(
    State(app): State<Shared>,
    SignedIn(visit): SignedIn,
) -> Reply<Json<Vec<Session>>> {
    let sessions = app.store.sessions(visit.account.id, visit.session, now());
    Ok(Json(sessions.await?))
}

async fn end_session(
    State(app): State<Shared>,
    SignedIn(visit): SignedIn,
    Path(id): Path<i64>,
) -> Reply<StatusCode> {
    let ended = app.store.end_session(visit.account.id, id).await?;
    if ended {
        app.relay.end_session(id);
    }
    found(ended)
}

#[derive(Deserialize)]
struct Known {
    /// The tag of the list that the page has.
    #[serde(default)]
    known: String,
}

/// The list, once it differs from the one that the page has.
async fn machines(
    State(app): State<Shared>,
    SignedIn(visit): SignedIn,
    Query(Known { known }): Query<Known>,
    headers: HeaderMap,
) -> Reply<Json<MachineList>> {
    let _place = Waiting::take(&app, &visit.account.id).ok_or_else(|| {
        Failure::new(
            StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::Conflict,
            "This account has too many pages open. Close some, then try again.",
        )
    })?;
    let until = Instant::now() + Duration::from_secs(LIST_PATIENCE);
    let mut changes = app.relay.changes();
    let mut stopping = app.stopping.clone();
    loop {
        changes.mark_unchanged();
        let list = machine_list(&app, &visit).await?;
        if list.tag != known {
            return Ok(Json(list));
        }
        let changed = tokio::select! {
            changed = timeout_at(until, changes.changed()) => changed.is_ok(),
            _ = stopping.wait_for(|stopping| *stopping) => false,
        };
        // The change may be that this session ended.
        if entry::visit(&app, &headers).await?.is_none() {
            return Err(signed_out());
        }
        if !changed {
            return Ok(Json(list));
        }
    }
}

/// One request that waits for the list of an account, until it is dropped.
struct Waiting(Shared, String);

impl Waiting {
    fn take(app: &Shared, account: &str) -> Option<Self> {
        let mut waiting = app.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let count = waiting.entry(account.to_owned()).or_default();
        (*count < MOST_WAITING).then(|| {
            *count += 1;
            Self(app.clone(), account.to_owned())
        })
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut waiting = self
            .0
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = waiting.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                waiting.remove(&self.1);
            }
        }
    }
}

async fn machine_list(app: &App, visit: &Visit) -> anyhow::Result<MachineList> {
    let mut machines = app.store.machines(visit.account.id.clone()).await?;
    for machine in &mut machines {
        machine.online = app.relay.is_online(&machine.id);
    }
    Ok(MachineList {
        tag: digest(&serde_json::to_string(&machines)?),
        machines,
    })
}

async fn remove_machine(
    State(app): State<Shared>,
    SignedIn(visit): SignedIn,
    Path(id): Path<String>,
) -> Reply<StatusCode> {
    let removed = app
        .store
        .remove_machine(visit.account.id, id.clone())
        .await?;
    if removed {
        app.relay.end_machine(&id);
        tracing::info!(
            machine = id,
            account = visit.account.name,
            "machine removed"
        );
    }
    found(removed)
}

fn found(found: bool) -> Reply<StatusCode> {
    if found {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Failure::not_found())
    }
}

async fn settings(State(app): State<Shared>, _: Owner) -> Reply<Json<Settings>> {
    Ok(Json(app.store.settings().await?))
}

async fn save_settings(
    State(app): State<Shared>,
    _: Owner,
    settings: Result<Json<Settings>, JsonRejection>,
) -> Reply<StatusCode> {
    let settings = body(settings)?;
    settings.check().map_err(Failure::invalid)?;
    app.store.save_settings(settings).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The owner has read that a backup was put back.
async fn forget_restore(State(app): State<Shared>, _: Owner) -> Reply<StatusCode> {
    app.store.forget_restore().await?;
    Ok(StatusCode::NO_CONTENT)
}

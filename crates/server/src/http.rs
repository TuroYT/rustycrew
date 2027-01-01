//! Routes, middleware and the connections of clients.

mod attachments;
mod calls;
mod icon;
mod locality;
mod media;
mod pdf;
pub(crate) mod peer;
mod socket;

use crate::{
    App, Config, Shared, api,
    assets::Assets,
    auth::{self, Auth, PairError},
    browser::Browser,
    catalog::Catalog,
    config::{self, HomeLock, Running, local_url, machine_secret},
    connect::{self, Connect},
    dictation::Dictation,
    engine::Engine,
    hub::{ClientId, Hub},
    mcp, scheduler,
    terminals::Terminals,
    util::random_token,
};
use anyhow::Context;
use axum::{
    Json, Router,
    extract::{
        ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, Query, Request, State,
        rejection::JsonRejection,
    },
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, get, post},
    serve::{Listener, ListenerExt},
};
use futures_util::future::BoxFuture;
use rustycrew_proto::{rpc::Call, *};
use rustycrew_store::Store;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
};
use tower_http::compression::{
    CompressionLayer, DefaultPredicate, Predicate, predicate::NotForContentType,
};

pub(crate) use calls::End;

/// How long open requests may take to finish when the server stops.
const DRAIN: Duration = Duration::from_secs(5);
/// How long agents may take to end when the server stops.
const ENGINE_SHUTDOWN: Duration = Duration::from_secs(15);
const MAX_JSON_BYTES: usize = 1024 * 1024;
/// Agents may pass whole prompts to the tools.
const MAX_MCP_BYTES: usize = 4 * 1024 * 1024;
/// The policy of an answer made of a file of the machine: opened as a page, it can do nothing.
const SANDBOX: &str = "default-src 'none'; sandbox; frame-ancestors 'none'";

/// A bound server, ready to run.
pub struct Server {
    pub app: Shared,
    listener: Listeners,
    assets: Assets,
    timing: socket::Timing,
    _lock: HomeLock,
}

/// Runs one call. A value rather than a direct use of [`api::dispatch`], so that tests
/// can check order and failures with calls that sleep or panic.
type Dispatch = fn(Shared, ClientId, Device, Call) -> BoxFuture<'static, Result<Value, RpcError>>;

fn dispatch(
    app: Shared,
    client: ClientId,
    device: Device,
    call: Call,
) -> BoxFuture<'static, Result<Value, RpcError>> {
    Box::pin(async move { api::dispatch(&app, client, &device, call).await })
}

/// What every route shares.
#[derive(Clone)]
pub(crate) struct Web {
    app: Shared,
    assets: Arc<Assets>,
    timing: socket::Timing,
    dispatch: Dispatch,
    /// Turns true when the server stops.
    stopping: watch::Receiver<bool>,
    /// What the encrypted connections share.
    peers: Arc<peer::Peers>,
}

impl Server {
    /// Opens the store, binds the port and starts background work.
    ///
    /// Fails with [`LockError::AlreadyRunning`](crate::config::LockError) when another server uses the data folder.
    pub async fn bind(mut config: Config) -> anyhow::Result<Self> {
        let lock = HomeLock::acquire(&config.home)?;
        let listener = Listeners::bind(config.bind).await?;
        config.bind = listener.local_addr()?;
        config.local_url = local_url(config.bind);
        for folder in [config.attachments(), config.worktrees()] {
            tokio::fs::create_dir_all(&folder)
                .await
                .with_context(|| format!("cannot create {}", folder.display()))?;
        }
        let database = config.database();
        let unreadable = || format!("cannot open the database {}", database.display());
        let store = Store::open(&database).with_context(unreadable)?;

        let machine = machine_secret(&config.home)?;
        let connect = Connect::load(&config, &store).await?;

        let dictation = Dictation::load(&config);

        let app = Arc::new(App {
            boot_id: random_token()[..16].to_owned(),
            store,
            hub: Hub::new(),
            catalog: Catalog::new(),
            engine: Engine::new(),
            terminals: Terminals::new(),
            browser: Browser::default(),
            auth: Auth::new(),
            connect,
            dictation,
            counting: Default::default(),
            resets: Default::default(),
            awake: Default::default(),
            updates: Default::default(),
            machine,
            config,
        });
        if let Err(error) = app.catalog.recall(&app.store).await {
            tracing::warn!("the models of the agents are unknown until they answer: {error}");
        }
        // The first to read the conversations.
        Engine::start(&app).await.with_context(unreadable)?;
        scheduler::start(&app);
        if app.config.keep_awake {
            app.awake.start(&app);
        }
        crate::updates::start(&app);
        if app.config.count_history {
            crate::counting::start(&app);
        }
        tokio::spawn({
            let app = app.clone();
            async move { app.catalog.refresh(&app).await }
        });
        let running = Running {
            url: app.config.local_url.clone(),
            pid: std::process::id(),
            token: app.auth.local_token().to_owned(),
        };
        running
            .write(&app.config.home)
            .context("cannot write server.json in the data folder")?;
        Ok(Self {
            app,
            listener,
            assets: Assets::default(),
            timing: socket::Timing::default(),
            _lock: lock,
        })
    }

    /// The address really bound, also when port 0 was asked.
    pub fn local_addr(&self) -> SocketAddr {
        self.app.config.bind
    }

    /// Serves until `stop` resolves, then ends agents and terminals.
    pub async fn run(self, stop: impl Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
        let app = self.app;
        let (stopping, stopped) = watch::channel(false);
        let web = Web {
            app: app.clone(),
            assets: Arc::new(self.assets),
            timing: self.timing,
            dispatch,
            stopping: stopped.clone(),
            peers: Arc::default(),
        };
        tokio::spawn(connect::keep(app.clone(), peer::Carrier::new(&web)));
        let listener = self.listener.tap_io(|stream| {
            // Keystrokes and tokens are small and must not wait for more.
            let _ = stream.set_nodelay(true);
        });
        let service = router(web).into_make_service_with_connect_info::<SocketAddr>();
        let serving = axum::serve(listener, service).with_graceful_shutdown(until(stopped));
        let mut serving = tokio::spawn(serving.into_future());

        let result = tokio::select! {
            () = stop => {
                let _ = stopping.send(true);
                if tokio::time::timeout(DRAIN, &mut serving).await.is_err() {
                    serving.abort();
                }
                Ok(())
            }
            ended = &mut serving => ended
                .map_err(anyhow::Error::from)
                .and_then(|served| served.map_err(anyhow::Error::from))
                .context("the web server stopped"),
        };
        let _ = stopping.send(true);
        app.dictation.shutdown();
        app.awake.stop().await;
        let agents_ended = tokio::time::timeout(ENGINE_SHUTDOWN, app.engine.shutdown(&app))
            .await
            .is_ok();
        tokio::join!(app.terminals.shutdown(), app.browser.shutdown(&app));
        if agents_ended {
            Running::remove(&app.config.home);
        } else {
            // The file stays, so that the next server looks for them.
            tracing::warn!("some agents did not end in time");
        }
        result
    }
}

/// What the server listens on.
struct Listeners {
    main: TcpListener,
    /// The same port of this machine alone. Without it Windows and macOS let another program
    /// take that one from a server that listens on every address, and get what is meant for us.
    /// Linux refuses that to everybody, this server included.
    local: Option<TcpListener>,
}

impl Listeners {
    async fn bind(address: SocketAddr) -> anyhow::Result<Self> {
        let main = listen(address).await?;
        let port = main.local_addr()?.port();
        let local = match address.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() => Some(Ipv4Addr::LOCALHOST.into()),
            IpAddr::V6(ip) if ip.is_unspecified() => Some(Ipv6Addr::LOCALHOST.into()),
            _ => None,
        };
        let local = match local.filter(|_| cfg!(any(windows, target_os = "macos"))) {
            Some(ip) => Some(listen(SocketAddr::new(ip, port)).await?),
            None => None,
        };
        Ok(Self { main, local })
    }
}

impl Listener for Listeners {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (TcpStream, SocketAddr) {
        // The calls of axum also wait out errors, such as too many open files.
        match &mut self.local {
            None => Listener::accept(&mut self.main).await,
            Some(local) => tokio::select! {
                accepted = Listener::accept(&mut self.main) => accepted,
                accepted = Listener::accept(local) => accepted,
            },
        }
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.main.local_addr()
    }
}

async fn listen(address: SocketAddr) -> anyhow::Result<TcpListener> {
    TcpListener::bind(address).await.map_err(|error| {
        let advice = match error.kind() {
            std::io::ErrorKind::AddrInUse => {
                "another program uses this port, choose one with --port"
            }
            std::io::ErrorKind::AddrNotAvailable => "this machine does not have this address",
            std::io::ErrorKind::PermissionDenied if cfg!(windows) => {
                "Windows keeps this port for something else, choose one with --port"
            }
            std::io::ErrorKind::PermissionDenied => "ports below 1024 need special rights",
            _ => "the port cannot be opened",
        };
        anyhow::Error::new(error).context(format!("cannot listen on {address}: {advice}"))
    })
}

/// Resolves once `flag` is true, or its sender is gone.
async fn until(mut flag: watch::Receiver<bool>) {
    let _ = flag.wait_for(|set| *set).await;
}

/// What a paired device may ask besides its calls. Encrypted connections reach these and
/// nothing else: see [`peer`].
fn device_routes() -> Router<Web> {
    Router::new()
        .route("/api/session", get(session))
        .route("/api/logout", post(logout))
        .route("/api/attachments", post(attachments::upload))
        .route("/api/attachments/{id}", get(attachments::download))
        .route("/api/projects/{id}/icon", get(icon::project_icon))
        .route("/api/threads/{id}/media", get(media::media))
        .route("/api/threads/{id}/pdf", get(pdf::pdf))
}

fn router(web: Web) -> Router {
    Router::new()
        .route("/healthz", get(async || "ok"))
        .route("/api/pair", post(pair))
        .route("/api/proof/{challenge}", get(proof))
        .route("/api/call", post(call))
        .merge(device_routes())
        .route("/api/{*rest}", any(async || StatusCode::NOT_FOUND))
        .route("/ws", get(socket::upgrade))
        .route("/peer", get(peer::upgrade))
        .route(
            "/mcp",
            post(agent_tools).layer(DefaultBodyLimit::max(MAX_MCP_BYTES)),
        )
        .fallback(page)
        .layer(DefaultBodyLimit::max(MAX_JSON_BYTES))
        // Videos and sounds are compressed already, and are asked for in parts.
        .layer(
            CompressionLayer::new().compress_when(
                DefaultPredicate::new()
                    .and(NotForContentType::const_new("video/"))
                    .and(NotForContentType::const_new("audio/")),
            ),
        )
        .layer(middleware::from_fn_with_state(web.clone(), guard))
        .with_state(web)
}

/// Refuses requests addressed to a foreign host name, and hardens every response.
async fn guard(State(web): State<Web>, request: Request, next: Next) -> Response {
    let known = host(request.headers())
        .is_some_and(|host| auth::host_allowed(host, &web.app.config.allowed_hosts));
    let mut response = if known {
        next.run(request).await
    } else {
        Failure::new(
            StatusCode::FORBIDDEN,
            ErrorCode::Forbidden,
            "This host name is not accepted. Start RustyCrew with --allow-host to add it.",
        )
        .into_response()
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
struct Failure {
    status: StatusCode,
    error: RpcError,
}

impl Failure {
    fn new(status: StatusCode, code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            status,
            error: RpcError::new(code, message),
        }
    }
    fn unpaired() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            ErrorCode::Forbidden,
            "This device is not paired.",
        )
    }
    fn wrong_origin() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            ErrorCode::Forbidden,
            "This request comes from another site.",
        )
    }
    fn read_only() -> Self {
        Self::new(StatusCode::FORBIDDEN, ErrorCode::Forbidden, READ_ONLY)
    }
    fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, ErrorCode::Invalid, message)
    }
}

const READ_ONLY: &str = "This device can only watch.";

impl From<RpcError> for Failure {
    fn from(error: RpcError) -> Self {
        let status = match error.code {
            ErrorCode::Invalid => StatusCode::BAD_REQUEST,
            ErrorCode::NotFound => StatusCode::NOT_FOUND,
            ErrorCode::Forbidden => StatusCode::FORBIDDEN,
            ErrorCode::Conflict | ErrorCode::TooLate => StatusCode::CONFLICT,
            ErrorCode::External | ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self { status, error }
    }
}

impl From<JsonRejection> for Failure {
    fn from(rejection: JsonRejection) -> Self {
        Self::new(
            rejection.status(),
            ErrorCode::Invalid,
            rejection.body_text(),
        )
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.status, Json(self.error)).into_response()
    }
}

fn host(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::HOST)?.to_str().ok()
}

fn origin(headers: &HeaderMap) -> Option<&str> {
    // An unreadable value is still a foreign one, never a missing one.
    let value = headers.get(header::ORIGIN)?;
    Some(value.to_str().unwrap_or_default())
}

fn same_origin(headers: &HeaderMap) -> bool {
    matches!((origin(headers), host(headers)), (Some(origin), Some(host)) if auth::origin_matches(origin, host))
}

/// Whether the page that sent this request was loaded over TLS, e.g. from a reverse proxy.
fn from_https(headers: &HeaderMap) -> bool {
    origin(headers).is_some_and(auth::is_https)
}

/// The paired device behind a request. A browser adds its cookie to requests of other
/// sites too, so cookies alone may not change anything.
async fn authenticate(
    app: &Shared,
    method: &Method,
    headers: &HeaderMap,
) -> Result<Device, Failure> {
    let by_cookie = auth::bearer(headers).is_none();
    if by_cookie && !method.is_safe() && !same_origin(headers) {
        return Err(Failure::wrong_origin());
    }
    Auth::device(app, headers)
        .await
        .ok_or_else(Failure::unpaired)
}

/// The device behind a request, which must be paired.
struct Paired(Device);

impl FromRequestParts<Web> for Paired {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, web: &Web) -> Result<Self, Failure> {
        // Only this process can attach one: the request came through an encrypted connection.
        if let Some(peer::Carried(device)) = parts.extensions.get() {
            return Ok(Self(device.clone()));
        }
        let device = authenticate(&web.app, &parts.method, &parts.headers).await?;
        Ok(Self(device))
    }
}

#[derive(Deserialize)]
struct PairOptions {
    token: Option<String>,
}

async fn pair(
    State(web): State<Web>,
    ConnectInfo(address): ConnectInfo<SocketAddr>,
    Query(options): Query<PairOptions>,
    headers: HeaderMap,
    request: Result<Json<PairRequest>, JsonRejection>,
) -> Result<Response, Failure> {
    if origin(&headers).is_some() && !same_origin(&headers) {
        return Err(Failure::wrong_origin());
    }
    let Json(request) = request?;
    let paired = match Auth::pair(&web.app, &request.code, &request.device_name, address.ip()).await
    {
        Ok(paired) => paired,
        Err(PairError::Failed(error)) => return Err(error.into()),
        Err(PairError::WrongCode) => {
            return Err(Failure::new(
                StatusCode::FORBIDDEN,
                ErrorCode::Invalid,
                "This code is wrong, was already used, or expired. Create a new one.",
            ));
        }
        Err(PairError::TooManyAttempts { retry_after }) => {
            return Ok(too_many_attempts(retry_after));
        }
    };
    if options.token.as_deref() == Some("1") {
        let body = PairResponse {
            device: paired.device,
            token: Some(paired.token),
        };
        return Ok(Json(body).into_response());
    }
    let port = web.app.config.bind.port();
    let cookie = auth::session_cookie(port, &paired.token, from_https(&headers));
    let body = PairResponse {
        device: paired.device,
        token: None,
    };
    Ok(([(header::SET_COOKIE, cookie)], Json(body)).into_response())
}

fn too_many_attempts(retry_after: Duration) -> Response {
    let seconds = retry_after.as_secs().max(1);
    let failure = Failure::new(
        StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::Conflict,
        format!(
            "Too many wrong codes. Try again in {} min.",
            seconds.div_ceil(60)
        ),
    );
    ([(header::RETRY_AFTER, seconds.to_string())], failure).into_response()
}

async fn session(State(web): State<Web>, Paired(device): Paired) -> Json<SessionInfo> {
    Json(SessionInfo {
        device,
        server_name: web.app.config.server_name.clone(),
        server_version: env!("CARGO_PKG_VERSION").into(),
        protocol: PROTOCOL_VERSION,
        oldest_client: OLDEST_CLIENT,
    })
}

/// Open to everybody: the token cannot be found from the answer.
async fn proof(State(web): State<Web>, Path(challenge): Path<String>) -> String {
    config::proof(web.app.auth.local_token(), &challenge)
}

async fn logout(
    State(web): State<Web>,
    Paired(device): Paired,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    Auth::revoke(&web.app, &device.id).await?;
    let cookie = auth::expired_cookie(web.app.config.bind.port(), from_https(&headers));
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response())
}

/// One call without a WebSocket, for the command line. Needs a bearer token. There is
/// no connection to send changes to, so subscribing does nothing.
async fn call(
    State(web): State<Web>,
    headers: HeaderMap,
    call: Result<Json<Call>, JsonRejection>,
) -> Result<Json<Outcome>, Failure> {
    if auth::bearer(&headers).is_none() {
        return Err(Failure::unpaired());
    }
    let device = authenticate(&web.app, &Method::POST, &headers).await?;
    let Json(call) = call?;
    // No client ever gets this id: the hub counts from one.
    Ok(Json(calls::execute(&web, ClientId(0), &device, call).await))
}

/// MCP over streamable HTTP, always answered with plain JSON.
async fn agent_tools(
    State(web): State<Web>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Response, Failure> {
    if origin(&headers).is_some() && !same_origin(&headers) {
        return Err(Failure::wrong_origin());
    }
    let thread = auth::bearer(&headers)
        .and_then(|token| web.app.auth.mcp_thread(token))
        .ok_or_else(Failure::unpaired)?;
    let message = match body {
        Ok(Json(message)) => message,
        Err(rejection) => {
            let error = json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": rejection.body_text() },
            });
            return Ok((rejection.status(), Json(error)).into_response());
        }
    };
    Ok(match mcp::handle(web.app, thread, message).await {
        Some(answer) => Json(answer).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    })
}

async fn page(State(web): State<Web>, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    if !matches!(method, Method::GET | Method::HEAD) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    web.assets.serve(uri.path(), &headers, "").await
}

#[cfg(test)]
mod tests;

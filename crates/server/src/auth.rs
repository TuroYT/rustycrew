//! Device sessions, pairing codes, and checks on `Host` and `Origin`.
//!
//! Tokens reach the store only as SHA-256 hashes, and codes as a hash and the key that an
//! encrypted pairing needs. Looking a hash up leaks nothing useful through timing, because the
//! caller does not choose the hash.

use crate::{
    Shared,
    http::End,
    hub::ClientId,
    util::{first_chars, internal, new_id, now, random_bytes, random_token, sha256_hex},
};
use axum::http::{HeaderMap, header};
use qrcodegen::{QrCode, QrCodeEcc};
use rustycrew_peer::{Candidate, DeviceKey, PairingKey};
use rustycrew_proto::*;
use rustycrew_store::{Credential, Paired, PairingCode};
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, Ipv6Addr},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::watch;

const PAIRING_TTL: Millis = 15 * 60 * 1000;
/// 60 bits: short enough to type, and rate limits make guessing hopeless.
const CODE_CHARS: usize = 12;
/// Crockford's base 32, without the letters that look like digits.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const MAX_DEVICE_NAME: usize = 64;

const FAILURE_WINDOW: Duration = Duration::from_secs(5 * 60);
const FAILURES_PER_ADDRESS: usize = 10;
const FAILURES_IN_TOTAL: usize = 100;

/// The command line on this machine, which is not a device of the store.
const LOCAL: &str = "local";

/// The open sockets of a device, with what tells them to end.
type Sockets = HashMap<ClientId, watch::Sender<Option<Cut>>>;

pub struct Auth {
    /// Full access for the command line on this machine, through a private file.
    local_token: String,
    sockets: Mutex<HashMap<DeviceId, Sockets>>,
    mcp: Mutex<McpTokens>,
    failures: Mutex<Failures>,
}

#[derive(Default)]
struct McpTokens {
    tokens: HashMap<ThreadId, String>,
    threads_by_hash: HashMap<String, ThreadId>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PairError {
    TooManyAttempts {
        retry_after: Duration,
    },
    /// Unknown, used or expired. Which one is not told.
    WrongCode,
    Failed(RpcError),
}

/// How a connection proves which device it is.
pub(crate) enum Identity {
    /// The bearer token or the cookie of its upgrade.
    Headers(HeaderMap),
    /// The key that signed its handshake.
    Key(DeviceKey),
}

/// Why nobody is let in.
#[derive(Debug)]
pub(crate) enum Stranger {
    /// Not approved, or no longer.
    Unknown,
    /// Approved, but this machine takes no browsers through Connect now.
    Barred,
    /// Nothing is decided: it may try again.
    Failed(RpcError),
}

/// Why this machine closes the connections of a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cut {
    Revoked,
    /// It gets another access when it connects again, or none.
    Changed,
}

/// What one socket does in the name of its device. Its calls may outlive it, so keep
/// this until the last one ends: a session that was let go cannot be told it is over.
pub(crate) struct Session {
    app: Shared,
    device: DeviceId,
    client: ClientId,
    cut: watch::Receiver<Option<Cut>>,
    identity: Identity,
}

impl Session {
    pub(crate) fn is_cut(&self) -> bool {
        self.cut.borrow().is_some()
    }

    /// Looks the device up again, with the access it has now. This also keeps an open connection
    /// from counting as idle.
    pub(crate) async fn check(&self) -> Result<Device, End> {
        match Auth::identify(&self.app, &self.identity).await {
            Ok(device) => Ok(device),
            Err(Stranger::Unknown) => Err(End::Revoked),
            Err(Stranger::Barred) => Err(End::Barred),
            Err(Stranger::Failed(_)) => Err(End::Failed),
        }
    }

    /// Waits until this machine closes the connection.
    pub(crate) async fn cut(&self) -> End {
        let mut told = self.cut.clone();
        // The sender lives in `Auth` until it sends or this session is dropped.
        match told.wait_for(Option::is_some).await.as_deref() {
            Ok(Some(Cut::Changed)) => End::Changed,
            _ => End::Revoked,
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.app.auth.forget_socket(&self.device, self.client);
    }
}

pub struct NewDevice {
    pub device: Device,
    /// The only copy there will ever be.
    pub token: String,
}

impl Default for Auth {
    fn default() -> Self {
        Self::new()
    }
}

impl Auth {
    pub fn new() -> Self {
        Self {
            local_token: random_token(),
            sockets: Mutex::default(),
            mcp: Mutex::default(),
            failures: Mutex::default(),
        }
    }

    pub fn local_token(&self) -> &str {
        &self.local_token
    }

    /// `origin` must be an address this server answers to, else the new device would be refused.
    /// The code is lost when `creator` is revoked. `None` is this machine itself.
    ///
    /// The address of the Connect server that this machine is linked to stands for the page of
    /// this machine there.
    pub async fn create_pairing(
        app: &Shared,
        origin: &str,
        access: Access,
        creator: Option<&DeviceId>,
    ) -> Result<Pairing, RpcError> {
        let origin = origin.trim_end_matches('/');
        let page = match app.connect.page_at(origin) {
            Some(page) => {
                check_rule(app.connect.browsers(), access)?;
                page
            }
            None => check_address(app, origin)?.to_owned(),
        };
        let code = new_code();
        let expires_at = Self::keep_code(app, &code, access, creator).await?;
        let url = format!("{page}/#pair={code}");
        let qr = scannable_qr(&url)?;
        Ok(Pairing {
            code,
            url,
            expires_at,
            qr,
        })
    }

    /// Lets one new device in with this code. Returns when it ends.
    pub(crate) async fn keep_code(
        app: &Shared,
        code: &str,
        access: Access,
        creator: Option<&DeviceId>,
    ) -> Result<Millis, RpcError> {
        let expires_at = now() + PAIRING_TTL;
        let psk = PairingKey::from_code(code).map_err(internal)?;
        let pairing = PairingCode {
            hash: sha256_hex(canonical_code(code)),
            psk: *psk.expose(),
            access,
            expires_at,
            created_by: creator.filter(|id| id.as_str() != LOCAL).cloned(),
        };
        app.store.pairing_add(pairing).await.map_err(internal)?;
        Ok(expires_at)
    }

    /// Exchanges a pairing code for a device session.
    ///
    /// Only wrong codes are limited: behind a proxy everybody has the same address, and
    /// somebody else's mistakes must not keep a valid code out. Guessing one of 60 bits
    /// within its 15 minutes is hopeless at any rate this server can answer.
    pub async fn pair(
        app: &Shared,
        code: &str,
        device_name: &str,
        address: IpAddr,
    ) -> Result<NewDevice, PairError> {
        let failed = |error| PairError::Failed(internal(error));
        let token = random_token();
        let hash = sha256_hex(canonical_code(code));
        let device = new_device(device_name, ClientKind::Browser);
        let credential = Credential::Token(sha256_hex(&token));
        let paired = app.store.pair(&hash, &device, credential, now()).await;
        let Some(Paired { device, .. }) = paired.map_err(failed)? else {
            lock(&app.auth.failures)
                .record(address, Instant::now())
                .map_err(|retry_after| PairError::TooManyAttempts { retry_after })?;
            return Err(PairError::WrongCode);
        };

        tracing::info!(device = %device.id, "device paired");
        Ok(NewDevice { device, token })
    }

    /// The codes valid now, for a device that proves in its handshake that it knows one. Each
    /// is named by its hash.
    pub(crate) async fn candidates(app: &Shared) -> Result<Vec<Candidate>, RpcError> {
        let keys = app.store.pairing_keys(now()).await.map_err(internal)?;
        let candidate = |(id, psk)| Candidate {
            id,
            key: PairingKey::from_bytes(psk),
        };
        Ok(keys.into_iter().map(candidate).collect())
    }

    /// Approves a key whose owner proved that it knows the code of this hash. `None` when the
    /// code was used or ended during the handshake.
    pub(crate) async fn pair_key(
        app: &Shared,
        code_hash: &str,
        key: &DeviceKey,
        about: &str,
    ) -> Result<Device, Stranger> {
        let (name, client) = read_about(about);
        if client == ClientKind::ConnectBrowser && app.connect.browsers() == BrowserRule::Off {
            return Err(Stranger::Barred);
        }
        let device = new_device(name, client);
        let credential = Credential::Key(key.as_bytes().to_vec());
        let paired = app.store.pair(code_hash, &device, credential, now()).await;
        let paired = paired.map_err(|error| Stranger::Failed(internal(error)))?;
        let Paired { device, replaced } = paired.ok_or(Stranger::Unknown)?;
        if let Some(replaced) = replaced {
            app.auth.cut(app, &replaced, Cut::Revoked);
        }
        tracing::info!(device = %device.id, "device paired with a key");
        under_rule(app, device)
    }

    /// The device behind a connection, seen now, with the access it has now.
    pub(crate) async fn identify(app: &Shared, identity: &Identity) -> Result<Device, Stranger> {
        let credential = match identity {
            Identity::Key(key) => Credential::Key(key.as_bytes().to_vec()),
            Identity::Headers(headers) => {
                let token = bearer(headers)
                    .or_else(|| cookie(headers, &cookie_name(app.config.bind.port())));
                let hash = sha256_hex(token.ok_or(Stranger::Unknown)?);
                if constant_time_eq(&hash, &sha256_hex(&app.auth.local_token)) {
                    return Ok(local_device());
                }
                Credential::Token(hash)
            }
        };
        let device = app.store.device_by(credential, now()).await;
        let device = device.map_err(|error| Stranger::Failed(internal(error)))?;
        let device = device.ok_or(Stranger::Unknown)?;
        under_rule(
            app,
            Device {
                current: true,
                ..device
            },
        )
    }

    /// From the `Authorization: Bearer` header or the session cookie. Another scheme is not
    /// for us: a proxy in front may ask for a password of its own.
    pub async fn device(app: &Shared, headers: &HeaderMap) -> Option<Device> {
        let identity = Identity::Headers(headers.clone());
        Self::identify(app, &identity).await.ok()
    }

    /// Drops the device with the pairing codes it made, and closes its sockets.
    pub async fn revoke(app: &Shared, id: &DeviceId) -> Result<(), RpcError> {
        let known = app.store.devices().await.map_err(internal)?;
        if !known.iter().any(|device| device.id == *id) {
            return Err(RpcError::new(
                ErrorCode::NotFound,
                "This device is no longer paired.",
            ));
        }
        app.store.device_delete(id).await.map_err(internal)?;
        app.auth.cut(app, id, Cut::Revoked);
        tracing::info!(device = %id, "device revoked");
        Ok(())
    }

    /// Closes the connections of the browsers that come through Connect. They come back with
    /// what the rule leaves them.
    pub(crate) async fn end_connect_browsers(app: &Shared) -> Result<(), RpcError> {
        let devices = app.store.devices().await.map_err(internal)?;
        for device in devices {
            if device.client == ClientKind::ConnectBrowser {
                app.auth.cut(app, &device.id, Cut::Changed);
            }
        }
        Ok(())
    }

    /// Closes the open connections of a device.
    fn cut(&self, app: &Shared, id: &DeviceId, why: Cut) {
        let sockets = lock(&self.sockets).remove(id).unwrap_or_default();
        // Told directly: a socket whose client stopped reading does not notice that the
        // hub let it go, and would keep running its calls.
        for cut in sockets.values() {
            cut.send_replace(Some(why));
        }
        app.hub
            .disconnect_all_of(&sockets.into_keys().collect::<Vec<_>>());
    }

    /// Remembers which device a socket belongs to, so revoking can close it. Check the
    /// session again afterwards: it may have been revoked just before.
    pub(crate) fn socket_opened(
        app: &Shared,
        device: &DeviceId,
        client: ClientId,
        identity: Identity,
    ) -> Session {
        let (cut, told) = watch::channel(None);
        lock(&app.auth.sockets)
            .entry(device.clone())
            .or_default()
            .insert(client, cut);
        Session {
            app: app.clone(),
            device: device.clone(),
            client,
            cut: told,
            identity,
        }
    }

    /// The device has an open socket right now.
    pub fn is_connected(&self, device: &DeviceId) -> bool {
        lock(&self.sockets).contains_key(device)
    }

    #[cfg(test)]
    pub(crate) fn no_open_sockets(&self) -> bool {
        lock(&self.sockets).is_empty()
    }

    fn forget_socket(&self, device: &DeviceId, client: ClientId) {
        let mut sockets = lock(&self.sockets);
        if let Some(clients) = sockets.get_mut(device) {
            clients.remove(&client);
            if clients.is_empty() {
                sockets.remove(device);
            }
        }
    }

    /// A token that lets one thread's agent call `/mcp`. Valid until revoked or restart.
    pub fn mcp_token(&self, thread: &ThreadId) -> String {
        let mut mcp = lock(&self.mcp);
        if let Some(token) = mcp.tokens.get(thread) {
            return token.clone();
        }
        let token = random_token();
        mcp.threads_by_hash
            .insert(sha256_hex(&token), thread.clone());
        mcp.tokens.insert(thread.clone(), token.clone());
        token
    }

    pub fn mcp_thread(&self, token: &str) -> Option<ThreadId> {
        lock(&self.mcp)
            .threads_by_hash
            .get(&sha256_hex(token))
            .cloned()
    }

    pub fn mcp_revoke(&self, thread: &ThreadId) {
        let mut mcp = lock(&self.mcp);
        if let Some(token) = mcp.tokens.remove(thread) {
            mcp.threads_by_hash.remove(&sha256_hex(token));
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn check_address<'a>(app: &Shared, origin: &'a str) -> Result<&'a str, RpcError> {
    let Some((_, host)) = split_origin(origin) else {
        return Err(RpcError::new(
            ErrorCode::Invalid,
            "The address must look like http://192.168.1.4:4577.",
        ));
    };
    if !host_allowed(host, &app.config.allowed_hosts) {
        return Err(RpcError::new(
            ErrorCode::Invalid,
            format!("{host} is not an accepted host name. Start RustyCrew with --allow-host."),
        ));
    }
    Ok(origin)
}

/// Refuses a code for a browser through Connect that would get less than it says.
fn check_rule(rule: BrowserRule, access: Access) -> Result<(), RpcError> {
    let message = match rule {
        _ if rule.allows(access) == Some(access) => return Ok(()),
        BrowserRule::Off => {
            "This machine takes no browsers through Connect. Change that in Settings > Sharing & access."
        }
        _ => {
            "Browsers through Connect can only watch this machine. Make a read-only code, or change that in Settings > Sharing & access."
        }
    };
    Err(RpcError::new(ErrorCode::Conflict, message))
}

/// The access that is left to a device now. What it was approved for stays in the store.
fn under_rule(app: &Shared, device: Device) -> Result<Device, Stranger> {
    if device.client != ClientKind::ConnectBrowser {
        return Ok(device);
    }
    let access = app.connect.browsers().allows(device.access);
    let access = access.ok_or(Stranger::Barred)?;
    Ok(Device { access, ..device })
}

/// What a device says of itself when it pairs: its name, then `browser` on a line of its own
/// if it is a page of Connect.
fn read_about(about: &str) -> (&str, ClientKind) {
    match about.split_once('\n') {
        Some((name, "browser")) => (name, ClientKind::ConnectBrowser),
        _ => (about, ClientKind::App),
    }
}

/// The store gives it the access of its code.
fn new_device(name: &str, client: ClientKind) -> Device {
    let at = now();
    Device {
        id: DeviceId::new(new_id("dev")),
        name: clean_device_name(name),
        access: Access::ReadOnly,
        created_at: at,
        last_seen_at: at,
        current: true,
        client,
        approved_by: None,
    }
}

/// The person at this machine, through the command line.
pub fn local_device() -> Device {
    let at = now();
    Device {
        id: LOCAL.into(),
        name: "Command line on this machine".into(),
        access: Access::Full,
        created_at: at,
        last_seen_at: at,
        current: true,
        client: ClientKind::Browser,
        approved_by: None,
    }
}

/// Whether it is the command line of this machine.
pub(crate) fn is_command_line(device: &Device) -> bool {
    device.id.as_str() == LOCAL
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let differences = a
        .bytes()
        .zip(b.bytes())
        .fold(0, |all, (a, b)| all | (a ^ b));
    a.len() == b.len() && std::hint::black_box(differences) == 0
}

/// Three groups of four, e.g. `7K2M-9QXD-0HTR`.
pub(crate) fn new_code() -> String {
    let mut code = String::with_capacity(CODE_CHARS + 2);
    for (index, byte) in random_bytes::<CODE_CHARS>().into_iter().enumerate() {
        if index > 0 && index % 4 == 0 {
            code.push('-');
        }
        // 256 is a multiple of 32, so every character is as likely.
        code.push(char::from(CODE_ALPHABET[usize::from(byte % 32)]));
    }
    code
}

/// Forgives case, separators, and letters typed for the digits they look like.
fn canonical_code(typed: &str) -> String {
    typed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(CODE_CHARS + 1)
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

fn clean_device_name(name: &str) -> String {
    let printable: String = name.chars().filter(|c| !c.is_control()).collect();
    match first_chars(printable.trim(), MAX_DEVICE_NAME).trim_end() {
        "" => "Unnamed device".into(),
        name => name.into(),
    }
}

pub(crate) fn scannable_qr(url: &str) -> Result<Vec<Vec<bool>>, RpcError> {
    if is_local_only(url) {
        return Ok(Vec::new());
    }
    qr_matrix(url)
}

pub(crate) fn qr_matrix(text: &str) -> Result<Vec<Vec<bool>>, RpcError> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium)
        .map_err(|_| RpcError::new(ErrorCode::Invalid, "This address is too long."))?;
    let side = 0..code.size();
    Ok(side
        .clone()
        .map(|y| side.clone().map(|x| code.get_module(x, y)).collect())
        .collect())
}

/// Wrong pairing codes of the last minutes, oldest first.
#[derive(Default)]
struct Failures {
    recent: VecDeque<(Instant, IpAddr)>,
}

impl Failures {
    /// Records a wrong code, or tells how long to wait after too many of them.
    fn record(&mut self, address: IpAddr, at: Instant) -> Result<(), Duration> {
        while let Some((oldest, _)) = self.recent.front()
            && at.duration_since(*oldest) >= FAILURE_WINDOW
        {
            self.recent.pop_front();
        }
        let network = network_of(address);
        let mut same = self.recent.iter().filter(|(_, other)| *other == network);
        let blocked_since = if self.recent.len() >= FAILURES_IN_TOTAL {
            self.recent.front()
        } else if same.clone().count() >= FAILURES_PER_ADDRESS {
            same.next()
        } else {
            None
        };
        if let Some((since, _)) = blocked_since {
            return Err(FAILURE_WINDOW - at.duration_since(*since));
        }
        self.recent.push_back((at, network));
        Ok(())
    }
}

/// One IPv6 customer owns at least a /64, so its addresses count as one.
pub(crate) fn network_of(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(ip) => Ipv6Addr::from_bits(ip.to_bits() & (u128::MAX << 64)).into(),
        ip => ip,
    }
}

/// Browsers share cookies between ports of a host, so each server uses its own name.
fn cookie_name(port: u16) -> String {
    format!("rustycrew_{port}")
}

/// Browsers cap cookies at 400 days; the store forgets idle devices much earlier.
const COOKIE_SECONDS: u32 = 400 * 24 * 60 * 60;

pub(crate) fn session_cookie(port: u16, token: &str, secure: bool) -> String {
    cookie_header(port, token, COOKIE_SECONDS, secure)
}

pub(crate) fn expired_cookie(port: u16, secure: bool) -> String {
    cookie_header(port, "", 0, secure)
}

fn cookie_header(port: u16, value: &str, seconds: u32, secure: bool) -> String {
    let name = cookie_name(port);
    let secure = if secure { "; Secure" } else { "" };
    format!("{name}={value}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Strict{secure}")
}

pub(crate) fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, value)| *key == name && !value.is_empty())
        .map(|(_, value)| value)
}

#[derive(Debug, PartialEq, Eq)]
enum Host {
    Ip(IpAddr),
    /// Lowercase, without a trailing dot.
    Name(String),
}

fn parse_authority(text: &str) -> Option<(Host, Option<u16>)> {
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (ip, rest) = rest.split_once(']')?;
        (Host::Ip(IpAddr::V6(ip.parse().ok()?)), rest)
    } else {
        let end = text.find(':').unwrap_or(text.len());
        let (name, rest) = text.split_at(end);
        (parse_host_name(name)?, rest)
    };
    let port = match port {
        "" => None,
        port => {
            let digits = port.strip_prefix(':')?;
            if !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(digits.parse().ok()?)
        }
    };
    Some((host, port))
}

fn parse_host_name(name: &str) -> Option<Host> {
    let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    if let Ok(ip) = name.parse() {
        return Some(Host::Ip(IpAddr::V4(ip)));
    }
    let valid_label = |label: &str| {
        !label.is_empty()
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    name.split('.').all(valid_label).then_some(Host::Name(name))
}

/// The scheme and authority of an `Origin`, when it is one a page of ours can have.
fn split_origin(origin: &str) -> Option<(&str, &str)> {
    let (scheme, authority) = origin.split_once("://")?;
    let known = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    (known && parse_authority(authority).is_some()).then_some((scheme, authority))
}

/// The form in which an extra host name is stored in [`crate::Config::allowed_hosts`].
/// `None` when it is not a host name.
pub fn normalize_host(host: &str) -> Option<String> {
    match parse_authority(host)? {
        (Host::Name(name), None) => Some(name),
        (Host::Ip(ip), None) => Some(ip.to_string()),
        _ => None,
    }
}

/// Whether a `Host` header names this server. An attacker's page can make its own name
/// resolve to 127.0.0.1, but cannot make a browser send another name than that one.
pub fn host_allowed(host: &str, allowed: &[String]) -> bool {
    match parse_authority(host) {
        Some((Host::Ip(_), _)) => true,
        Some((Host::Name(name), _)) => {
            name == "localhost"
                || name.ends_with(".localhost")
                || allowed
                    .iter()
                    .any(|entry| normalize_host(entry).is_some_and(|entry| entry == name))
        }
        None => false,
    }
}

/// Whether a page at `origin` was served by the server addressed as `host`.
pub fn origin_matches(origin: &str, host: &str) -> bool {
    let Some((scheme, authority)) = split_origin(origin) else {
        return false;
    };
    let default_port = if is_https(scheme) { 443 } else { 80 };
    let effective = |text| {
        let (host, port) = parse_authority(text)?;
        Some((host, port.unwrap_or(default_port)))
    };
    let page = effective(authority);
    page.is_some() && page == effective(host)
}

/// Whether an origin, or its scheme alone, is encrypted.
pub(crate) fn is_https(origin: &str) -> bool {
    let scheme = origin.split("://").next().unwrap_or_default();
    scheme.eq_ignore_ascii_case("https")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_host_names_are_accepted() {
        let allowed = ["Crew.Example.com.".to_owned()];
        for (host, expected) in [
            ("127.0.0.1", true),
            ("127.0.0.1:4577", true),
            ("192.168.1.4:4577", true),
            ("[::1]", true),
            ("[::1]:4577", true),
            ("[fe80::1]:4577", true),
            ("localhost", true),
            ("LocalHost:4577", true),
            ("localhost.:4577", true),
            ("app.localhost:4577", true),
            ("crew.example.com", true),
            ("CREW.example.com.:443", true),
            // Rebinding and look-alike names
            ("evil.example", false),
            ("localhost.evil.example", false),
            ("notlocalhost", false),
            ("127.0.0.1.evil.example", false),
            ("127.0.0.1.nip.io:4577", false),
            ("sub.crew.example.com", false),
            ("example.com", false),
            // Not a host at all
            ("", false),
            (":4577", false),
            (".", false),
            ("localhost..", false),
            ("null", false),
            ("::1", false),
            ("[::1", false),
            ("[::1]4577", false),
            ("[localhost]:4577", false),
            ("localhost:", false),
            ("localhost:+80", false),
            ("localhost:99999", false),
            ("localhost:4577:1", false),
            ("user@localhost", false),
            ("localhost/", false),
            ("localhost evil", false),
            ("localhost,evil.example", false),
            ("löcalhost", false),
        ] {
            assert_eq!(host_allowed(host, &allowed), expected, "{host:?}");
        }
    }

    #[test]
    fn origins_must_equal_the_host() {
        for (origin, host, expected) in [
            ("http://127.0.0.1:4577", "127.0.0.1:4577", true),
            ("http://localhost:4577", "LOCALHOST:4577", true),
            ("http://localhost.:4577", "localhost:4577", true),
            ("HTTP://localhost", "localhost:80", true),
            ("http://[::1]:4577", "[::1]:4577", true),
            ("http://[0:0::1]:4577", "[::1]:4577", true),
            ("https://crew.example.com", "crew.example.com", true),
            ("https://crew.example.com:443", "crew.example.com", true),
            ("https://crew.example.com", "crew.example.com:80", false),
            ("http://localhost:4578", "localhost:4577", false),
            ("http://localhost", "localhost:4577", false),
            ("http://127.0.0.1:4577", "localhost:4577", false),
            ("http://evil.example", "localhost:4577", false),
            (
                "http://localhost:4577.evil.example",
                "localhost:4577",
                false,
            ),
            ("http://localhost:4577/", "localhost:4577", false),
            ("http://a@localhost:4577", "localhost:4577", false),
            ("null", "localhost:4577", false),
            ("null", "null", false),
            ("", "localhost:4577", false),
            ("", "", false),
            ("http://", "", false),
            ("localhost:4577", "localhost:4577", false),
            ("file://", "localhost:4577", false),
            ("chrome-extension://localhost:4577", "localhost:4577", false),
        ] {
            assert_eq!(
                origin_matches(origin, host),
                expected,
                "{origin:?} {host:?}"
            );
        }
    }

    #[test]
    fn allowed_hosts_are_plain_names() {
        assert_eq!(
            normalize_host("Crew.Example.").as_deref(),
            Some("crew.example")
        );
        assert_eq!(normalize_host("10.0.0.1").as_deref(), Some("10.0.0.1"));
        for wrong in ["", "https://crew.example", "crew.example:443", "*", "a b"] {
            assert_eq!(normalize_host(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn codes_are_typed_forgivingly() {
        let code = new_code();
        assert_eq!(code.len(), 14);
        assert_ne!(code, new_code());
        let plain = canonical_code(&code);
        assert_eq!(plain.len(), CODE_CHARS);
        assert_eq!(canonical_code(&code.to_lowercase()), plain);
        assert_eq!(
            canonical_code(&format!("  {} ", code.replace('-', " "))),
            plain
        );
        assert_eq!(canonical_code("oil0-é"), "0110");
        assert_eq!(canonical_code(""), "");
        // A longer text never equals a valid code by being cut.
        assert_ne!(canonical_code(&format!("{code}Z")), plain);
        assert_eq!(canonical_code(&"A".repeat(1_000_000)).len(), CODE_CHARS + 1);
    }

    #[test]
    fn device_names_are_cleaned() {
        assert_eq!(
            clean_device_name(" Firefox\n on\u{1b} Android "),
            "Firefox on Android"
        );
        assert_eq!(clean_device_name(" \t "), "Unnamed device");
        assert_eq!(clean_device_name(&"é".repeat(65)), "é".repeat(64));
        assert_eq!(clean_device_name(&"é".repeat(64)), "é".repeat(64));
    }

    #[test]
    fn guessing_is_limited_per_address() {
        let mut failures = Failures::default();
        let start = Instant::now();
        let ip = |n: u8| IpAddr::from([10, 0, 0, n]);
        for _ in 0..FAILURES_PER_ADDRESS {
            failures.record(ip(1), start).unwrap();
        }
        let later = start + Duration::from_secs(60);
        assert_eq!(
            failures.record(ip(1), later),
            Err(FAILURE_WINDOW - Duration::from_secs(60))
        );
        failures.record(ip(2), later).unwrap();
        failures.record(ip(1), start + FAILURE_WINDOW).unwrap();
    }

    #[test]
    fn guessing_is_limited_in_total() {
        let mut failures = Failures::default();
        let start = Instant::now();
        let address = |n: usize| IpAddr::from([10, 0, 1, n as u8]);
        for n in 0..FAILURES_IN_TOTAL {
            failures.record(address(n), start).unwrap();
        }
        assert!(failures.record(address(200), start).is_err());
        assert_eq!(failures.recent.len(), FAILURES_IN_TOTAL);
        failures
            .record(address(200), start + FAILURE_WINDOW)
            .unwrap();
        assert_eq!(failures.recent.len(), 1);
    }

    #[test]
    fn addresses_of_one_network_count_together() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        assert_eq!(
            network_of(ip("2001:db8::1")),
            network_of(ip("2001:db8::ffff:1"))
        );
        assert_ne!(
            network_of(ip("2001:db8::1")),
            network_of(ip("2001:db8:0:1::1"))
        );
        assert_eq!(network_of(ip("::ffff:10.0.0.1")), ip("10.0.0.1"));
        assert_ne!(network_of(ip("10.0.0.1")), network_of(ip("10.0.0.2")));
    }

    #[test]
    fn mcp_tokens_name_one_thread_until_revoked() {
        let auth = Auth::new();
        let (a, b) = ("a".into(), "b".into());
        let token = auth.mcp_token(&a);
        assert_eq!(auth.mcp_token(&a), token);
        assert_ne!(auth.mcp_token(&b), token);
        assert_eq!(auth.mcp_thread(&token), Some(a.clone()));
        assert_eq!(auth.mcp_thread(""), None);
        auth.mcp_revoke(&a);
        assert_eq!(auth.mcp_thread(&token), None);
        assert_ne!(auth.mcp_token(&a), token);
        auth.mcp_revoke(&"unknown".into());
    }

    #[test]
    fn credentials_are_read_from_headers() {
        let mut headers = HeaderMap::new();
        assert_eq!(bearer(&headers), None);
        headers.insert(header::AUTHORIZATION, "bearer  abc ".parse().unwrap());
        assert_eq!(bearer(&headers), Some("abc"));
        for wrong in ["Basic abc", "Bearer", "Bearer  "] {
            headers.insert(header::AUTHORIZATION, wrong.parse().unwrap());
            assert_eq!(bearer(&headers), None, "{wrong:?}");
        }
        headers.append(header::COOKIE, "a=1; rustycrew_1=x".parse().unwrap());
        headers.append(header::COOKIE, "rustycrew_2=y".parse().unwrap());
        assert_eq!(cookie(&headers, "rustycrew_2"), Some("y"));
        assert_eq!(cookie(&headers, "rustycrew_1"), Some("x"));
        assert_eq!(cookie(&headers, "rustycrew"), None);
    }

    #[test]
    fn cookies_are_locked_down() {
        let cookie = session_cookie(4577, "tok", true);
        assert!(cookie.starts_with("rustycrew_4577=tok; Path=/; "));
        for attribute in ["; HttpOnly", "; SameSite=Strict", "; Secure"] {
            assert!(cookie.contains(attribute), "{cookie}");
        }
        assert!(!session_cookie(4577, "tok", false).contains("Secure"));
        assert!(expired_cookie(4577, false).contains("Max-Age=0"));
    }

    #[test]
    fn hashes_compare_whole() {
        assert!(constant_time_eq("ab", "ab"));
        assert!(!constant_time_eq("ab", "ac"));
        assert!(!constant_time_eq("ab", "a"));
        assert!(!constant_time_eq("", "a"));
    }

    #[test]
    fn qr_codes_are_square_with_finder_corners() {
        let matrix = qr_matrix("http://192.168.1.4:4577/#pair=7K2M-9QXD-0HTR").unwrap();
        assert!(matrix.iter().all(|row| row.len() == matrix.len()));
        assert!(matrix[0][..7].iter().all(|dark| *dark));
        assert!(!matrix[0][7]);
        assert!(qr_matrix(&"x".repeat(10_000)).is_err());
    }
}

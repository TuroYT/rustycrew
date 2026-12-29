//! WebSockets over plain TCP or TLS: to the `/peer` route of a machine, or to Connect.

use crate::{
    address::Address,
    connect::Relay,
    error::CoreError,
    http::{AGENT, status_error},
};
use rustls::{ClientConfig, pki_types::ServerName};
use rustls_platform_verifier::BuilderVerifierExt;
use rustycrew_i18n::{Text, text};
use rustycrew_peer::{HEADER, MAX_PAYLOAD};
use std::{io, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{
        self,
        client::IntoClientRequest,
        error::ProtocolError,
        handshake::client::Request,
        http::{HeaderValue, header},
        protocol::WebSocketConfig,
    },
};
use url::Host;

pub(crate) trait Bytes: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Bytes for T {}

pub(crate) type Socket = WebSocketStream<Box<dyn Bytes>>;

/// Checks certificates against the store of the system, so a private authority that the user
/// installed works.
pub(crate) fn system_tls() -> Result<Arc<ClientConfig>, CoreError> {
    let start = |error: rustls::Error| CoreError::Start(error.to_string());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(start)?
        .with_platform_verifier()
        .map_err(start)?
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// To a machine itself.
pub(crate) async fn open(address: &Address, tls: &Arc<ClientConfig>) -> Result<Socket, CoreError> {
    let stream = dial(address, tls).await?;
    let request = address.peer_url().into_client_request();
    let request = request.map_err(|error| refused(address, error))?;
    upgrade(request, stream)
        .await
        .map_err(|error| refused(address, error))
}

/// To Connect, as a client that is signed in.
pub(crate) async fn open_relay(
    relay: &Relay,
    tls: &Arc<ClientConfig>,
) -> Result<Socket, CoreError> {
    let origin = &relay.origin;
    let address = Address::parse(origin)?;
    let stream = dial(&address, tls)
        .await
        .map_err(|error| error.of_connect(origin))?;
    let failed = |error| refused_by_connect(origin, error);
    // `https://` becomes `wss://`.
    let url = format!("{}/link/client", origin.replacen("http", "ws", 1));
    let mut request = url.into_client_request().map_err(failed)?;
    let headers = request.headers_mut();
    for (name, value) in [
        (header::ORIGIN, origin.as_str()),
        (header::COOKIE, relay.cookies()),
        (header::USER_AGENT, AGENT),
    ] {
        let value = HeaderValue::try_from(value);
        headers.insert(name, value.map_err(|error| failed(error.into()))?);
    }
    upgrade(request, stream).await.map_err(failed)
}

pub(crate) async fn dial(
    address: &Address,
    tls: &Arc<ClientConfig>,
) -> Result<Box<dyn Bytes>, CoreError> {
    let tcp = connect(address)
        .await
        .map_err(|error| unreachable(address, &error))?;
    if address.tls {
        encrypt(address, tls, tcp).await
    } else {
        Ok(Box::new(tcp))
    }
}

async fn upgrade(request: Request, stream: Box<dyn Bytes>) -> Result<Socket, tungstenite::Error> {
    // Written at once: the link chooses each frame when the socket has room, and a buffer here
    // would keep an urgent one behind others.
    let config = WebSocketConfig::default()
        .read_buffer_size(32 * 1024)
        .write_buffer_size(0)
        .max_message_size(Some(HEADER + MAX_PAYLOAD))
        .max_frame_size(Some(HEADER + MAX_PAYLOAD));
    let (socket, _) = client_async_with_config(request, stream, Some(config)).await?;
    Ok(socket)
}

async fn connect(address: &Address) -> io::Result<TcpStream> {
    let port = address.port;
    let tcp = match &address.host {
        Host::Domain(name) => TcpStream::connect((name.as_str(), port)).await?,
        Host::Ipv4(ip) => TcpStream::connect((*ip, port)).await?,
        Host::Ipv6(ip) => TcpStream::connect((*ip, port)).await?,
    };
    tcp.set_nodelay(true)?;
    Ok(tcp)
}

async fn encrypt(
    address: &Address,
    tls: &Arc<ClientConfig>,
    tcp: TcpStream,
) -> Result<Box<dyn Bytes>, CoreError> {
    let name = match &address.host {
        Host::Domain(name) => ServerName::try_from(name.clone())
            .map_err(|_| CoreError::BadAddress(address.to_string()))?,
        Host::Ipv4(ip) => ServerName::IpAddress((*ip).into()),
        Host::Ipv6(ip) => ServerName::IpAddress((*ip).into()),
    };
    let stream = TlsConnector::from(tls.clone())
        .connect(name, tcp)
        .await
        .map_err(|error| tls_failed(address, &error))?;
    Ok(Box::new(stream))
}

fn unreachable(address: &Address, error: &io::Error) -> CoreError {
    CoreError::Unreachable {
        address: address.to_string(),
        reason: plain(&error.to_string()),
    }
}

/// Without the number that Rust adds to errors of the system, which tells the user nothing.
fn plain(reason: &str) -> String {
    // not translated: what Rust writes
    match reason.split_once(" (os error ") {
        Some((words, _)) => words.to_owned(),
        None => reason.to_owned(),
    }
}

fn tls_failed(address: &Address, error: &io::Error) -> CoreError {
    let cause = error
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<rustls::Error>());
    let address = address.to_string();
    match cause {
        Some(rustls::Error::InvalidCertificate(reason)) => CoreError::Certificate {
            address,
            reason: reason.to_string(),
        },
        Some(other) => CoreError::NotAMachine {
            address,
            reason: other.to_string(),
        },
        None => CoreError::Unreachable {
            address,
            reason: plain(&error.to_string()),
        },
    }
}

const HUNG_UP: Text = text!(
    "the connection was closed without an answer",
    "la connexion a été fermée sans réponse"
);

/// A proxy or a tunnel takes the connection, and nothing runs behind it.
fn hung_up(error: &tungstenite::Error) -> bool {
    matches!(
        error,
        tungstenite::Error::Protocol(ProtocolError::HandshakeIncomplete)
    )
}

fn refused(address: &Address, error: tungstenite::Error) -> CoreError {
    let place = address.to_string();
    match error {
        tungstenite::Error::Http(answer) if matches!(answer.status().as_u16(), 429 | 503) => {
            CoreError::Busy(place)
        }
        tungstenite::Error::Http(answer) => CoreError::NotAMachine {
            address: place,
            reason: format!("HTTP {}", answer.status()),
        },
        tungstenite::Error::Io(error) => unreachable(address, &error),
        error if hung_up(&error) => CoreError::Unreachable {
            address: place,
            reason: HUNG_UP.get().to_owned(),
        },
        other => CoreError::NotAMachine {
            address: place,
            reason: other.to_string(),
        },
    }
}

fn refused_by_connect(origin: &str, error: tungstenite::Error) -> CoreError {
    let address = origin.to_owned();
    match error {
        tungstenite::Error::Http(answer) => match answer.status().as_u16() {
            401 => CoreError::SignedOut(address),
            429 => CoreError::Busy(address),
            status => status_error(origin, status),
        },
        tungstenite::Error::Io(error) => CoreError::ConnectUnreachable {
            address,
            reason: plain(&error.to_string()),
        },
        error if hung_up(&error) => CoreError::ConnectUnreachable {
            address,
            reason: HUNG_UP.get().to_owned(),
        },
        other => CoreError::NotConnect {
            address,
            reason: other.to_string(),
        },
    }
}

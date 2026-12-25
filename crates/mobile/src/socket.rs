//! A WebSocket to the `/peer` route of a machine, over plain TCP or TLS.

use crate::{address::Address, error::CoreError};
use rustls::{ClientConfig, pki_types::ServerName};
use rustls_platform_verifier::BuilderVerifierExt;
use rustycrew_peer::{HEADER, MAX_PAYLOAD};
use std::{io, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{self, protocol::WebSocketConfig},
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

pub(crate) async fn open(address: &Address, tls: &Arc<ClientConfig>) -> Result<Socket, CoreError> {
    let tcp = connect(address)
        .await
        .map_err(|error| unreachable(address, &error))?;
    let stream: Box<dyn Bytes> = if address.tls {
        encrypt(address, tls, tcp).await?
    } else {
        Box::new(tcp)
    };
    // Written at once: the link chooses each frame when the socket has room, and a buffer here
    // would keep an urgent one behind others.
    let config = WebSocketConfig::default()
        .read_buffer_size(32 * 1024)
        .write_buffer_size(0)
        .max_message_size(Some(HEADER + MAX_PAYLOAD))
        .max_frame_size(Some(HEADER + MAX_PAYLOAD));
    client_async_with_config(address.peer_url(), stream, Some(config))
        .await
        .map(|(socket, _)| socket)
        .map_err(|error| refused(address, error))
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
        other => CoreError::NotAMachine {
            address: place,
            reason: other.to_string(),
        },
    }
}

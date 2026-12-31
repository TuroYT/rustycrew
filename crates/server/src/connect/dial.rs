//! A WebSocket to a Connect server, over TLS or, on this computer, plain TCP.

use rustls::{ClientConfig, pki_types::ServerName};
use rustls_platform_verifier::BuilderVerifierExt;
use rustycrew_connect_api::link::STATUS_DISABLED;
use std::{fmt, io, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{
        self,
        client::IntoClientRequest,
        http::{HeaderValue, header},
        protocol::WebSocketConfig,
    },
};
use url::{Host, Url};

/// For the whole of it.
const PATIENCE: Duration = Duration::from_secs(20);

pub trait Bytes: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Bytes for T {}

pub type Socket = WebSocketStream<Box<dyn Bytes>>;

/// Why there is no socket.
#[derive(Debug, PartialEq, Eq)]
pub enum DialError {
    /// The server does not know this machine, or not any more.
    NotAllowed,
    /// The account of this machine is disabled on the server, for now.
    Disabled,
    /// Anything else, in words for the user.
    Failed(String),
}

impl fmt::Display for DialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAllowed => f.write_str("The server does not know this machine."),
            Self::Disabled => f.write_str("The account of this machine is disabled there."),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

/// Checks certificates against the store of the system, so a private authority that the user
/// installed works.
fn system_tls() -> Result<ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    Ok(ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()?
        .with_no_client_auth())
}

fn tls_of_this_machine() -> Result<ClientConfig, DialError> {
    system_tls().map_err(|error| {
        DialError::Failed(format!(
            "The certificates of this machine cannot be read: {error}"
        ))
    })
}

/// Opens `path` at the address `origin`, with messages up to `most` bytes.
pub async fn open(origin: &str, path: &str, token: &str, most: usize) -> Result<Socket, DialError> {
    let opening = open_with(origin, path, token, most, tls_of_this_machine);
    match timeout(PATIENCE, opening).await {
        Ok(opened) => opened,
        Err(_) => Err(DialError::Failed(format!("{origin} does not answer."))),
    }
}

async fn open_with(
    origin: &str,
    path: &str,
    token: &str,
    most: usize,
    tls: impl FnOnce() -> Result<ClientConfig, DialError>,
) -> Result<Socket, DialError> {
    let wrong = || DialError::Failed(format!("{origin} is not an address."));
    let url = Url::parse(origin).map_err(|_| wrong())?;
    let stream = reach_with(origin, &url, tls).await?;
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    let rest = origin.split_once("://").map_or(origin, |(_, rest)| rest);
    let mut request = format!("{scheme}://{rest}{path}")
        .into_client_request()
        .map_err(|_| wrong())?;
    let headers = request.headers_mut();
    let bearer = HeaderValue::try_from(format!("Bearer {token}"));
    headers.insert(
        header::AUTHORIZATION,
        bearer.map_err(|_| DialError::NotAllowed)?,
    );
    headers.insert(
        header::USER_AGENT,
        HeaderValue::from_static(concat!("rustycrew/", env!("CARGO_PKG_VERSION"))),
    );
    // Written at once: the link chooses each frame when the socket has room, and a buffer here
    // would keep an urgent one behind others.
    let config = WebSocketConfig::default()
        .read_buffer_size(32 * 1024)
        .write_buffer_size(0)
        .max_message_size(Some(most))
        .max_frame_size(Some(most));
    client_async_with_config(request, stream, Some(config))
        .await
        .map(|(socket, _)| socket)
        .map_err(|error| refused(origin, error))
}

/// A connection to the server of `url`, for something else than Connect.
pub(crate) async fn reach(url: &Url) -> Result<Box<dyn Bytes>, DialError> {
    let origin = url.origin().ascii_serialization();
    reach_with(&origin, url, tls_of_this_machine).await
}

/// A connection to the server of `url`, encrypted when the address says so. `origin` is how to
/// call it in an error.
async fn reach_with(
    origin: &str,
    url: &Url,
    tls: impl FnOnce() -> Result<ClientConfig, DialError>,
) -> Result<Box<dyn Bytes>, DialError> {
    let wrong = || DialError::Failed(format!("{origin} is not an address."));
    let host = url.host().ok_or_else(wrong)?.to_owned();
    let port = url.port_or_known_default().ok_or_else(wrong)?;
    let tcp = connect(&host, port)
        .await
        .map_err(|error| unreachable(origin, &error))?;
    if url.scheme() == "https" {
        encrypt(origin, host, tls()?, tcp).await
    } else {
        Ok(Box::new(tcp))
    }
}

async fn connect(host: &Host, port: u16) -> io::Result<TcpStream> {
    let tcp = match host {
        Host::Domain(name) => TcpStream::connect((name.as_str(), port)).await?,
        Host::Ipv4(ip) => TcpStream::connect((*ip, port)).await?,
        Host::Ipv6(ip) => TcpStream::connect((*ip, port)).await?,
    };
    tcp.set_nodelay(true)?;
    Ok(tcp)
}

async fn encrypt(
    origin: &str,
    host: Host,
    tls: ClientConfig,
    tcp: TcpStream,
) -> Result<Box<dyn Bytes>, DialError> {
    let name = match host {
        Host::Domain(name) => ServerName::try_from(name)
            .map_err(|_| DialError::Failed(format!("{origin} is not an address.")))?,
        Host::Ipv4(ip) => ServerName::IpAddress(ip.into()),
        Host::Ipv6(ip) => ServerName::IpAddress(ip.into()),
    };
    let stream = TlsConnector::from(Arc::new(tls))
        .connect(name, tcp)
        .await
        .map_err(|error| tls_failed(origin, &error))?;
    Ok(Box::new(stream))
}

fn unreachable(origin: &str, error: &io::Error) -> DialError {
    let reason = error.to_string();
    // Without the number that Rust adds to errors of the system, which tells the user nothing.
    let reason = reason
        .split_once(" (os error ")
        .map_or(reason.as_str(), |(words, _)| words);
    DialError::Failed(format!("{origin} cannot be reached: {reason}."))
}

fn tls_failed(origin: &str, error: &io::Error) -> DialError {
    let cause = error.get_ref();
    match cause.and_then(|cause| cause.downcast_ref::<rustls::Error>()) {
        Some(rustls::Error::InvalidCertificate(reason)) => DialError::Failed(format!(
            "This machine does not trust the certificate of {origin}: {reason}."
        )),
        Some(other) => not_connect(origin, &other.to_string()),
        None => unreachable(origin, error),
    }
}

fn not_connect(origin: &str, reason: &str) -> DialError {
    DialError::Failed(format!(
        "{origin} does not answer like a Connect server ({reason}). Check the address, and that its proxy lets WebSockets through."
    ))
}

fn refused(origin: &str, error: tungstenite::Error) -> DialError {
    match error {
        tungstenite::Error::Http(answer) => match answer.status().as_u16() {
            401 => DialError::NotAllowed,
            STATUS_DISABLED => DialError::Disabled,
            429 => DialError::Failed(format!(
                "The Connect server at {origin} has had too many attempts from this network. Try again in a few seconds."
            )),
            // What proxies say while the server behind them restarts.
            502..=504 => {
                DialError::Failed(format!("The Connect server at {origin} is not running."))
            }
            _ => not_connect(origin, &format!("HTTP {}", answer.status())),
        },
        tungstenite::Error::Io(error) => unreachable(origin, &error),
        other => not_connect(origin, &other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{RootCertStore, ServerConfig, pki_types::PrivateKeyDer};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    use tokio_rustls::TlsAcceptor;

    /// A server on a free port that answers each request with this, or accepts the WebSocket.
    async fn server(answer: Option<&'static str>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                match answer {
                    None => drop(tokio_tungstenite::accept_async(stream).await),
                    Some(answer) => {
                        let _ = stream.read(&mut [0; 4096]).await;
                        let _ = stream.write_all(answer.as_bytes()).await;
                    }
                }
            }
        });
        format!("http://{address}")
    }

    async fn failure(origin: &str) -> String {
        match open(origin, "/link/new", "token", 1024).await {
            Ok(_) => panic!("{origin} accepted"),
            Err(error) => error.to_string(),
        }
    }

    #[tokio::test]
    async fn what_went_wrong_is_said_in_words() {
        let ok = server(None).await;
        assert!(open(&ok, "/link/new", "token", 1024).await.is_ok());
        let page = server(Some("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")).await;
        assert!(
            failure(&page)
                .await
                .contains("not answer like a Connect server (HTTP 200")
        );
        let away = server(Some(
            "HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\n\r\n",
        ))
        .await;
        assert!(failure(&away).await.contains("is not running"));
        let refused = server(Some(
            "HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\n\r\n",
        ))
        .await;
        let error = open(&refused, "/link/machine", "", 1024).await.err();
        assert_eq!(error, Some(DialError::NotAllowed));
        let disabled = server(Some("HTTP/1.1 423 Locked\r\ncontent-length: 0\r\n\r\n")).await;
        let error = open(&disabled, "/link/machine", "", 1024).await.err();
        assert_eq!(error, Some(DialError::Disabled));
        let strange = server(Some("SSH-2.0-OpenSSH\r\n")).await;
        assert!(failure(&strange).await.contains("not answer like"));

        let port = {
            let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            unused.local_addr().unwrap().port()
        };
        let text = failure(&format!("http://127.0.0.1:{port}")).await;
        assert!(
            text.contains("cannot be reached") && !text.contains("os error"),
            "{text}"
        );
        let text = failure("https://nothing.invalid").await;
        assert!(text.contains("cannot be reached"), "{text}");
        let plain = page.replace("http://", "https://");
        assert!(!failure(&plain).await.is_empty());
    }

    #[tokio::test]
    async fn only_trusted_certificates_are_taken() {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let key = PrivateKeyDer::Pkcs8(made.signing_key.serialize_der().into());
        let served = ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![made.cert.der().clone()], key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(served));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if let Ok(stream) = acceptor.accept(stream).await {
                    drop(tokio_tungstenite::accept_async(stream).await);
                }
            }
        });
        let origin = format!("https://localhost:{port}");
        let text = failure(&origin).await;
        assert!(text.contains("does not trust the certificate"), "{text}");

        let mut roots = RootCertStore::empty();
        roots.add(made.cert.der().clone()).unwrap();
        let trusting = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let opened = open_with(&origin, "/link/new", "t", 1024, || Ok(trusting)).await;
        assert!(opened.is_ok(), "{:?}", opened.err());
    }
}

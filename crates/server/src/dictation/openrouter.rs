//! The requests to OpenRouter. Nothing else in this server talks to it.

use super::{key::Key, models, scribe};
use crate::connect::dial::{Bytes as Stream, DialError, reach};
use base64::{Engine, engine::general_purpose::STANDARD};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    HeaderMap, Method, Request, StatusCode,
    body::Bytes,
    client::conn::http1,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HOST, RETRY_AFTER, USER_AGENT},
};
use hyper_util::rt::TokioIo;
use rustycrew_connect_api::link::plain;
use rustycrew_proto::{DICTATION_RATE, DictationModels};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fmt, future::Future, time::Duration};
use tokio::time::timeout;
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{self, client::IntoClientRequest, http::HeaderValue, protocol::WebSocketConfig},
};
use url::Url;

const AGENT: &str = concat!("rustycrew/", env!("CARGO_PKG_VERSION"));
/// OpenRouter itself gives a model a minute.
const PATIENCE: Duration = Duration::from_secs(70);
const LIST_PATIENCE: Duration = Duration::from_secs(20);
const MAX_ANSWER: usize = 8 * 1024 * 1024;
const MAX_MESSAGE: usize = 1024 * 1024;
const MAX_WORDS: usize = 200;

pub(super) type Socket = WebSocketStream<Box<dyn Stream>>;

/// Why OpenRouter did not do it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    WrongKey,
    NoCredit,
    TooMany {
        after: Option<Duration>,
    },
    NoSuchModel,
    Unreachable,
    /// It has a problem of its own for now.
    Down(u16),
    Other(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongKey => f.write_str(
                "OpenRouter does not accept the key. Check it in Settings > General.",
            ),
            Self::NoCredit => f.write_str(
                "The OpenRouter account has no credit left. Add some on openrouter.ai, then dictate again.",
            ),
            Self::TooMany { .. } => {
                f.write_str("OpenRouter takes no more dictation from this key for now. Try again in a minute.")
            }
            Self::NoSuchModel => f.write_str(
                "OpenRouter does not offer this model. Choose another one in Settings > General.",
            ),
            Self::Unreachable => {
                f.write_str("OpenRouter cannot be reached from the machine of RustyCrew. Check its internet connection.")
            }
            Self::Down(status) => {
                write!(f, "OpenRouter does not work right now (HTTP {status}). Try again later.")
            }
            Self::Other(words) => write!(f, "OpenRouter refused the dictation: {words}"),
        }
    }
}

impl Refusal {
    /// Whether the same request can work a moment later.
    pub fn is_passing(&self) -> bool {
        matches!(
            self,
            Self::TooMany { .. } | Self::Unreachable | Self::Down(_)
        )
    }

    fn of(status: u16, headers: &HeaderMap, body: &[u8]) -> Self {
        match status {
            401 => Self::WrongKey,
            402 => Self::NoCredit,
            404 => Self::NoSuchModel,
            429 => {
                let after = headers.get(RETRY_AFTER);
                let seconds = after.and_then(|value| value.to_str().ok()?.parse().ok());
                Self::TooMany {
                    after: seconds.map(Duration::from_secs),
                }
            }
            500.. => Self::Down(status),
            _ => Self::Other(match said(body) {
                words if words.is_empty() => format!("HTTP {status}"),
                words => format!("{words} (HTTP {status})"),
            }),
        }
    }
}

/// The words of `{"error":{"message":…}}`, for the person.
fn said(body: &[u8]) -> String {
    let body: Option<Value> = serde_json::from_slice(body).ok();
    let message = body
        .as_ref()
        .and_then(|body| body.pointer("/error/message"));
    plain(
        message.and_then(Value::as_str).unwrap_or_default(),
        MAX_WORDS,
    )
}

#[derive(Clone, Debug)]
pub(super) struct OpenRouter {
    base: Url,
    key: Key,
}

impl OpenRouter {
    pub fn new(base: &str, key: Key) -> Option<Self> {
        let base = Url::parse(base).ok()?;
        Some(Self { base, key })
    }

    /// The final words of one piece.
    pub async fn write(
        &self,
        model: &str,
        language: &str,
        sound: &[i16],
    ) -> Result<String, Refusal> {
        #[derive(Deserialize)]
        struct Answer {
            text: String,
        }
        let mut body = json!({
            "model": model,
            "input_audio": { "data": STANDARD.encode(wav(sound)), "format": "wav" },
        });
        if !language.is_empty() {
            body["language"] = language.into();
        }
        let sent = self.send(
            Method::POST,
            "/api/v1/audio/transcriptions",
            body.to_string(),
        );
        let answer = within(PATIENCE, sent).await?;
        serde_json::from_slice::<Answer>(&answer)
            .map(|answer| answer.text)
            .map_err(|_| Refusal::Other("its answer holds no text".into()))
    }

    pub async fn models(&self) -> Result<DictationModels, Refusal> {
        let live = self.send(Method::GET, "/api/alpha/realtime/models", String::new());
        let pieces = self.send(
            Method::GET,
            "/api/v1/audio/transcriptions/models",
            String::new(),
        );
        let both = async { tokio::try_join!(live, pieces) };
        let (live, pieces) = within(LIST_PATIENCE, both).await?;
        let strange = || Refusal::Other("its list of models cannot be read".into());
        Ok(DictationModels {
            live: models::live(&live).ok_or_else(strange)?,
            pieces: models::pieces(&pieces).ok_or_else(strange)?,
        })
    }

    async fn send(&self, method: Method, path: &str, body: String) -> Result<Bytes, Refusal> {
        let stream = self.stream().await?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|error| interrupted(&error))?;
        // Ends with the sender.
        tokio::spawn(connection);
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, self.host())
            .header(AUTHORIZATION, self.bearer()?)
            .header(USER_AGENT, AGENT)
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| Refusal::Unreachable)?;
        let answer = sender.send_request(request).await;
        let (head, body) = answer.map_err(|error| interrupted(&error))?.into_parts();
        let body = Limited::new(body, MAX_ANSWER)
            .collect()
            .await
            .map_err(|error| {
                tracing::warn!("the answer of OpenRouter was cut short: {error}");
                Refusal::Unreachable
            })?;
        let body = body.to_bytes();
        if head.status == StatusCode::OK {
            Ok(body)
        } else {
            Err(Refusal::of(head.status.as_u16(), &head.headers, &body))
        }
    }

    /// Costs money from the moment it opens, for the live models of ElevenLabs.
    pub async fn listen(&self, model: &str, language: &str) -> Result<Socket, Refusal> {
        let stream = self.stream().await?;
        let scheme = if self.base.scheme() == "https" {
            "wss"
        } else {
            "ws"
        };
        let path = scribe::path(model, language);
        let mut request = format!("{scheme}://{}{path}", self.host())
            .into_client_request()
            .map_err(|_| Refusal::Unreachable)?;
        let headers = request.headers_mut();
        headers.insert(AUTHORIZATION, self.bearer()?);
        headers.insert(USER_AGENT, HeaderValue::from_static(AGENT));
        let config = WebSocketConfig::default()
            .read_buffer_size(16 * 1024)
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        match client_async_with_config(request, stream, Some(config)).await {
            Ok((socket, _)) => Ok(socket),
            Err(tungstenite::Error::Http(answer)) => {
                let body = answer.body().as_deref().unwrap_or_default();
                let status = answer.status().as_u16();
                Err(Refusal::of(status, answer.headers(), body))
            }
            Err(error) => {
                tracing::warn!("no live connection to OpenRouter: {error}");
                Err(Refusal::Unreachable)
            }
        }
    }

    async fn stream(&self) -> Result<Box<dyn Stream>, Refusal> {
        reach(&self.base).await.map_err(|error: DialError| {
            tracing::warn!("{error}");
            Refusal::Unreachable
        })
    }

    fn bearer(&self) -> Result<HeaderValue, Refusal> {
        let mut value = HeaderValue::try_from(format!("Bearer {}", self.key.expose()))
            .map_err(|_| Refusal::WrongKey)?;
        // Kept out of what libraries print.
        value.set_sensitive(true);
        Ok(value)
    }

    fn host(&self) -> String {
        let host = self.base.host_str().unwrap_or_default();
        match self.base.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        }
    }
}

fn interrupted(error: &hyper::Error) -> Refusal {
    tracing::warn!("the connection to OpenRouter failed: {error}");
    Refusal::Unreachable
}

async fn within<T>(
    patience: Duration,
    work: impl Future<Output = Result<T, Refusal>>,
) -> Result<T, Refusal> {
    let done = timeout(patience, work).await;
    done.unwrap_or(Err(Refusal::Unreachable))
}

/// The samples behind the header that says what they are.
fn wav(sound: &[i16]) -> Vec<u8> {
    let bytes = (sound.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + sound.len() * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    // PCM, one channel.
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&DICTATION_RATE.to_le_bytes());
    wav.extend_from_slice(&(DICTATION_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    wav.extend(sound.iter().flat_map(|sample| sample.to_le_bytes()));
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_is_a_whole_wav_file() {
        let file = wav(&[1, -1, 2]);
        assert_eq!(file.len(), 50);
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(file[4..8], 42u32.to_le_bytes());
        assert_eq!(file[24..28], 16_000u32.to_le_bytes());
        assert_eq!(file[40..44], 6u32.to_le_bytes());
        assert_eq!(file[44..], [1, 0, 0xff, 0xff, 2, 0]);
        assert_eq!(wav(&[]).len(), 44);
    }

    #[test]
    fn refusals_are_told_apart() {
        let mut headers = HeaderMap::new();
        let of =
            |status, headers: &HeaderMap, body: &str| Refusal::of(status, headers, body.as_bytes());
        assert_eq!(of(401, &headers, ""), Refusal::WrongKey);
        assert_eq!(of(402, &headers, ""), Refusal::NoCredit);
        assert_eq!(of(503, &headers, "<html>"), Refusal::Down(503));
        assert_eq!(of(429, &headers, ""), Refusal::TooMany { after: None });
        headers.insert(RETRY_AFTER, HeaderValue::from_static("7"));
        let after = Some(Duration::from_secs(7));
        assert_eq!(of(429, &headers, ""), Refusal::TooMany { after });
        let body = r#"{"error":{"code":403,"message":"Not\nin your\u202e region"}}"#;
        let words = "Notin your region (HTTP 403)".to_owned();
        assert_eq!(of(403, &headers, body), Refusal::Other(words));
        assert_eq!(of(400, &headers, "[]"), Refusal::Other("HTTP 400".into()));
        assert!(!Refusal::NoCredit.is_passing() && Refusal::Down(502).is_passing());
    }
}

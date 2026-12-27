//! A stand-in for OpenRouter, for tests: no test may reach the real one.
//!
//! What it does depends on the key, so that a test chooses it the way a person would:
//! - `wrong`: every request is refused.
//! - `no-credit`: every request asks for credit.
//! - `no-live`: the live model is unavailable, pieces work.
//! - `mute-live`: the live model never says it is ready.
//! - `dies`: the live model leaves when it is first asked for final words.
//! - `busy-once`: the first piece is refused as one too many.
//! - anything else: everything works.

use axum::{
    Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, Uri, header::AUTHORIZATION},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::{net::TcpListener, task::JoinHandle};

/// What it was asked.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    /// Path and query of each request.
    pub paths: Vec<String>,
    /// The bodies sent to be transcribed.
    pub pieces: Vec<Value>,
    /// Samples the live model got.
    pub heard: usize,
    /// Live sessions that are open.
    pub open: usize,
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Seen>>);

impl Shared {
    fn seen<T>(&self, change: impl FnOnce(&mut Seen) -> T) -> T {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Listens on this computer until it is dropped.
pub struct FakeOpenRouter {
    pub port: u16,
    shared: Shared,
    serving: JoinHandle<()>,
}

impl Drop for FakeOpenRouter {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

impl FakeOpenRouter {
    pub async fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let shared = Shared::default();
        let routes = Router::new()
            .route("/api/alpha/realtime", get(realtime))
            .route("/api/alpha/realtime/models", get(live_models))
            .route("/api/v1/audio/transcriptions", post(transcribe))
            .route("/api/v1/audio/transcriptions/models", get(piece_models))
            .with_state(shared.clone());
        let serving = tokio::spawn(async move {
            let _ = axum::serve(listener, routes).await;
        });
        Ok(Self {
            port,
            shared,
            serving,
        })
    }

    pub fn seen(&self) -> Seen {
        self.shared.seen(|seen| seen.clone())
    }
}

fn key(headers: &HeaderMap) -> &str {
    let value = headers.get(AUTHORIZATION);
    let value = value.and_then(|value| value.to_str().ok());
    value
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default()
}

fn refusal(status: StatusCode, words: &str) -> Response {
    let body = json!({ "error": { "code": status.as_u16(), "message": words } });
    (status, body.to_string()).into_response()
}

/// Notes the request and refuses the keys that never work.
fn admit(shared: &Shared, headers: &HeaderMap, uri: &Uri) -> Result<(), Box<Response>> {
    shared.seen(|seen| seen.paths.push(uri.to_string()));
    Err(Box::new(match key(headers) {
        "" | "wrong" => refusal(StatusCode::UNAUTHORIZED, "No such key."),
        "no-credit" => refusal(StatusCode::PAYMENT_REQUIRED, "No credit."),
        _ => return Ok(()),
    }))
}

async fn live_models(State(shared): State<Shared>, headers: HeaderMap, uri: Uri) -> Response {
    if let Err(refused) = admit(&shared, &headers, &uri) {
        return *refused;
    }
    json!({ "data": [
        { "id": "elevenlabs/scribe-v3-live", "name": "ElevenLabs: Scribe v3 Live" },
        { "id": "elevenlabs/scribe-v2-realtime", "name": "ElevenLabs: Scribe v2 Realtime" },
        { "id": "other/voice", "name": "Another protocol" },
    ]})
    .to_string()
    .into_response()
}

async fn piece_models(State(shared): State<Shared>, headers: HeaderMap, uri: Uri) -> Response {
    if let Err(refused) = admit(&shared, &headers, &uri) {
        return *refused;
    }
    json!({ "data": [
        { "id": "elevenlabs/scribe-v3", "name": "ElevenLabs: Scribe v3" },
        { "id": "openai/whisper-large-v3", "name": "OpenAI: Whisper Large V3" },
    ]})
    .to_string()
    .into_response()
}

async fn transcribe(
    State(shared): State<Shared>,
    headers: HeaderMap,
    uri: Uri,
    body: String,
) -> Response {
    if let Err(refused) = admit(&shared, &headers, &uri) {
        return *refused;
    }
    let body: Value = serde_json::from_str(&body).unwrap_or_default();
    let number = shared.seen(|seen| {
        seen.pieces.push(body);
        seen.pieces.len()
    });
    if key(&headers) == "busy-once" && number == 1 {
        let answer = refusal(StatusCode::TOO_MANY_REQUESTS, "Slow down.");
        return ([("retry-after", "0")], answer).into_response();
    }
    json!({ "text": format!("piece {number}.") })
        .to_string()
        .into_response()
}

async fn realtime(
    State(shared): State<Shared>,
    headers: HeaderMap,
    uri: Uri,
    upgrade: WebSocketUpgrade,
) -> Response {
    if let Err(refused) = admit(&shared, &headers, &uri) {
        return *refused;
    }
    let key = key(&headers).to_owned();
    if key == "no-live" {
        return refusal(StatusCode::SERVICE_UNAVAILABLE, "Not now.");
    }
    upgrade.on_upgrade(move |socket| async move {
        shared.seen(|seen| seen.open += 1);
        listen(&shared, socket, &key).await;
        shared.seen(|seen| seen.open -= 1);
    })
}

async fn say(socket: &mut WebSocket, message: Value) -> bool {
    let text = Message::Text(message.to_string().into());
    socket.send(text).await.is_ok()
}

/// Speaks the protocol of the live models of ElevenLabs.
async fn listen(shared: &Shared, mut socket: WebSocket, key: &str) {
    if key != "mute-live" && !say(&mut socket, json!({ "message_type": "session_started" })).await {
        return;
    }
    let mut written = 0;
    while let Some(Ok(message)) = socket.recv().await {
        let Message::Text(text) = message else {
            continue;
        };
        let message: Value = serde_json::from_str(&text).unwrap_or_default();
        let sound = message["audio_base_64"].as_str().unwrap_or_default();
        let sound = STANDARD.decode(sound).unwrap_or_default();
        shared.seen(|seen| seen.heard += sound.len() / 2);
        let commit = message["commit"] == true;
        if commit && key == "dies" {
            return;
        }
        let answer = if commit {
            written += 1;
            json!({ "message_type": "committed_transcript", "text": format!("live {written}.") })
        } else if sound.iter().any(|&byte| byte != 0) {
            json!({ "message_type": "partial_transcript", "text": "hearing" })
        } else {
            continue;
        };
        if !say(&mut socket, answer).await {
            return;
        }
    }
}

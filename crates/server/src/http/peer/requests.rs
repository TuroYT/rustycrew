//! The `http` streams of a circuit: each runs through the routes of
//! [`device_routes`](super::super::device_routes) in this process.

use super::{
    super::{Failure, Web, device_routes},
    port::Port,
};
use crate::util::internal;
use axum::{
    Router,
    body::{Body, Bytes},
    http::{Request, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::{FutureExt, StreamExt, stream};
use rustycrew_peer::{Event, ResetCode};
use rustycrew_proto::{Device, ErrorCode};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, future::pending, io, panic::AssertUnwindSafe, sync::Arc};
use tokio::{
    sync::mpsc,
    task::{AbortHandle, JoinSet},
};
use tower::ServiceExt;

/// The device whose encrypted connection a request came through.
#[derive(Clone)]
pub struct Carried(pub Device);

#[derive(Deserialize)]
struct Head {
    method: String,
    /// With the query.
    path: String,
    content_type: Option<String>,
}

#[derive(Serialize)]
struct AnswerHead<'a> {
    status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_type: Option<&'a str>,
}

enum Part {
    Bytes(Vec<u8>),
    End,
}

struct Running {
    /// The body as it comes. The window of the circuit bounds what waits here.
    body: mpsc::UnboundedSender<Part>,
    task: AbortHandle,
}

pub(super) struct Requests {
    routes: Router,
    port: Arc<Port>,
    circuit: u32,
    device: Device,
    running: HashMap<u32, Running>,
    /// Dropped with the circuit, which ends them.
    tasks: JoinSet<u32>,
}

impl Requests {
    pub fn new(web: &Web, port: &Arc<Port>, circuit: u32, device: &Device) -> Self {
        let refused = async || {
            Failure::new(
                StatusCode::FORBIDDEN,
                ErrorCode::Forbidden,
                "This request is not possible over an encrypted connection.",
            )
        };
        Self {
            routes: device_routes()
                .fallback(refused)
                .method_not_allowed_fallback(refused)
                .with_state(web.clone()),
            port: port.clone(),
            circuit,
            device: device.clone(),
            running: HashMap::new(),
            tasks: JoinSet::new(),
        }
    }

    pub fn hear(&mut self, event: Event) {
        match event {
            Event::Head { stream, bytes } => self.start(stream, &bytes),
            Event::Body { stream, bytes } => self.feed(stream, Part::Bytes(bytes)),
            Event::End { stream } => self.feed(stream, Part::End),
            Event::Reset { stream, .. } => {
                if let Some(running) = self.running.remove(&stream) {
                    running.task.abort();
                }
            }
            _ => {}
        }
    }

    /// Forgets the requests that ended. Never resolves while there is none.
    pub async fn clean(&mut self) {
        match self.tasks.join_next().await {
            Some(Ok(stream)) => {
                self.running.remove(&stream);
            }
            // Given up by the client, and forgotten then.
            Some(Err(_)) => {}
            None => pending().await,
        }
    }

    fn start(&mut self, stream: u32, head: &[u8]) {
        let (body, parts) = mpsc::unbounded_channel();
        let answer = Answer {
            port: self.port.clone(),
            circuit: self.circuit,
            stream,
        };
        let request = self.request(head, answer.clone(), parts);
        let routes = self.routes.clone();
        let task = self.tasks.spawn(async move {
            let response = match request {
                Ok(request) => handle(routes, request).await,
                Err(failure) => failure.into_response(),
            };
            answer.send(response).await;
            stream
        });
        self.running.insert(stream, Running { body, task });
    }

    fn feed(&self, stream: u32, part: Part) {
        if let Some(running) = self.running.get(&stream) {
            // Fails when the answer did not wait for the whole body.
            let _ = running.body.send(part);
        }
    }

    fn request(
        &self,
        head: &[u8],
        answer: Answer,
        parts: mpsc::UnboundedReceiver<Part>,
    ) -> Result<Request<Body>, Failure> {
        let unreadable = || Failure::invalid("The head of this request makes no sense.");
        let head: Head = serde_json::from_slice(head).map_err(|_| unreadable())?;
        let mut request = Request::builder()
            .method(head.method.as_str())
            .uri(head.path)
            .extension(Carried(self.device.clone()));
        if let Some(content_type) = head.content_type {
            request = request.header(header::CONTENT_TYPE, content_type);
        }
        request
            .body(received(answer, parts))
            .map_err(|_| unreadable())
    }
}

async fn handle(routes: Router, request: Request<Body>) -> Response {
    match AssertUnwindSafe(routes.oneshot(request))
        .catch_unwind()
        .await
    {
        Ok(Ok(response)) => response,
        Ok(Err(never)) => match never {},
        Err(_) => Failure::from(internal("a request panicked")).into_response(),
    }
}

/// The body of a request. Its room goes back to the client as the route reads it.
fn received(answer: Answer, parts: mpsc::UnboundedReceiver<Part>) -> Body {
    let state = Some((answer, parts));
    Body::from_stream(stream::unfold(state, async |state| {
        let (answer, mut parts) = state?;
        match parts.recv().await {
            Some(Part::Bytes(bytes)) => {
                answer.take(bytes.len());
                Some((Ok(Bytes::from(bytes)), Some((answer, parts))))
            }
            Some(Part::End) => None,
            None => Some((Err(io::Error::from(io::ErrorKind::UnexpectedEof)), None)),
        }
    }))
}

/// Where the answer of one request goes.
#[derive(Clone)]
struct Answer {
    port: Arc<Port>,
    circuit: u32,
    stream: u32,
}

impl Answer {
    fn take(&self, bytes: usize) {
        self.port.act(|link| {
            if let Ok(circuit) = link.circuit(self.circuit) {
                circuit.take(self.stream, bytes);
            }
        });
    }

    async fn send(&self, response: Response) {
        // Fails when the request or its circuit is gone: nobody waits for the rest.
        if self.try_send(response).await.is_none() {
            self.port.act(|link| {
                if let Ok(circuit) = link.circuit(self.circuit) {
                    circuit.reset(self.stream, ResetCode::Cancelled);
                }
            });
        }
    }

    async fn try_send(&self, response: Response) -> Option<()> {
        let (parts, body) = response.into_parts();
        let content_type = parts.headers.get(header::CONTENT_TYPE);
        let head = serde_json::to_vec(&AnswerHead {
            status: parts.status.as_u16(),
            content_type: content_type.and_then(|value| value.to_str().ok()),
        })
        .ok()?;
        self.port
            .act(|link| link.circuit(self.circuit)?.respond(self.stream, &head))
            .ok()?;
        let mut body = body.into_data_stream();
        while let Some(chunk) = body.next().await {
            self.send_chunk(&chunk.ok()?).await?;
        }
        self.port
            .act(|link| link.circuit(self.circuit)?.end(self.stream))
            .ok()
    }

    async fn send_chunk(&self, mut chunk: &[u8]) -> Option<()> {
        while !chunk.is_empty() {
            let sent = self
                .port
                .act(|link| link.circuit(self.circuit)?.body(self.stream, chunk))
                .ok()?;
            chunk = &chunk[sent..];
            if sent == 0 {
                let has_room =
                    |circuit: &rustycrew_peer::Circuit| circuit.body_room(self.stream) > 0;
                self.port.room(self.circuit, has_room).await;
            }
        }
        Some(())
    }
}

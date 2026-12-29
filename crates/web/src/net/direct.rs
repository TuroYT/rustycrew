//! The machine that serves this page: a cookie, `/api` and one WebSocket.

use super::http::{self, Purpose, device_name};
use super::link::{Channel, Content, Link, Outbox, Refusal, Task};
use futures_channel::oneshot;
use futures_util::{FutureExt, StreamExt};
use gloo_net::http::{Request, Response};
use gloo_net::websocket::{Message, futures::WebSocket};
use leptos::prelude::location;
use rustycrew_proto::version::Offer;
use rustycrew_proto::*;
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortController, Blob, ProgressEvent, XmlHttpRequest};

pub struct Direct;

impl Link for Direct {
    fn connect(&self) -> Task<Result<Channel, Refusal>> {
        async {
            let session = session().await?;
            Offer::CLIENT
                .accepts(session.offer())
                .map_err(Refusal::Incompatible)?;
            open_socket().ok_or(Refusal::Unreachable)
        }
        .boxed_local()
    }

    fn pair(&self, code: &str) -> Task<Result<(), RpcError>> {
        let request = PairRequest {
            code: code.trim().to_owned(),
            device_name: device_name(),
        };
        async move {
            let request = Request::post("/api/pair").json(&request);
            let response = request.map_err(unreachable)?.send().await;
            let (status, body) = text(response.map_err(unreachable)?).await?;
            http::answer::<PairResponse>(status, &body, Purpose::Pair).map(|_| ())
        }
        .boxed_local()
    }

    fn log_out(&self) -> Task<Result<(), RpcError>> {
        async {
            let response = Request::post("/api/logout").send().await;
            accepted(response.map_err(unreachable)?).await.map(|_| ())
        }
        .boxed_local()
    }

    fn upload(
        &self,
        name: &str,
        file: &Blob,
        sent: Box<dyn Fn(u64)>,
    ) -> Task<Result<Attachment, RpcError>> {
        let (path, file) = (http::upload_path(name), file.clone());
        async move {
            let (answered, answer) = oneshot::channel();
            // Kept until the answer is there: dropping it stops the upload.
            let _upload = Upload::start(&path, &file, sent, answered);
            let (status, body) = answer.await.unwrap_or_default();
            http::answer(status, &body, Purpose::Upload)
        }
        .boxed_local()
    }

    fn fetch(&self, content: &Content) -> Task<Result<Blob, RpcError>> {
        let path = content.path();
        async move {
            let stop = Stop(AbortController::new().ok());
            let signal = stop.0.as_ref().map(AbortController::signal);
            let request = Request::get(&path).abort_signal(signal.as_ref());
            let response = accepted(request.send().await.map_err(unreachable)?).await?;
            let blob = web_sys::Response::from(response).blob();
            let blob = blob.map_err(|_| http::unreachable())?;
            // Fails when the connection drops half-way.
            let blob = JsFuture::from(blob).await;
            Ok(blob.map_err(|_| http::unreachable())?.unchecked_into())
        }
        .boxed_local()
    }

    fn address(&self, content: &Content) -> Option<String> {
        Some(content.path())
    }
}

/// Gives a request up when dropped, which does nothing to one that is over.
struct Stop(Option<AbortController>);

impl Drop for Stop {
    fn drop(&mut self) {
        if let Some(controller) = &self.0 {
            controller.abort();
        }
    }
}

fn unreachable(_: gloo_net::Error) -> RpcError {
    http::unreachable()
}

async fn text(response: Response) -> Result<(u16, String), RpcError> {
    let body = response.text().await.map_err(unreachable)?;
    Ok((response.status(), body))
}

/// The response, or the reason the server gave for not doing it.
async fn accepted(response: Response) -> Result<Response, RpcError> {
    if response.ok() {
        return Ok(response);
    }
    let (status, body) = text(response).await?;
    Err(http::failure(status, &body, Purpose::Other))
}

async fn session() -> Result<SessionInfo, Refusal> {
    let response = Request::get("/api/session")
        .send()
        .await
        .map_err(|_| Refusal::Unreachable)?;
    match response.status() {
        401 => Err(Refusal::Unpaired),
        200 => response.json().await.map_err(|_| Refusal::Unreachable),
        _ => Err(Refusal::Unreachable),
    }
}

struct Socket(web_sys::WebSocket);

impl Outbox for Socket {
    fn send(&self, frame: &str) -> bool {
        self.0.send_with_str(frame).is_ok()
    }

    fn close(&self) {
        let _ = self.0.close();
    }
}

fn open_socket() -> Option<Channel> {
    let location = location();
    let scheme = match location.protocol().ok()?.as_str() {
        "https:" => "wss",
        _ => "ws",
    };
    let url = format!("{scheme}://{}/ws", location.host().ok()?);
    let socket = web_sys::WebSocket::new(&url).ok()?;
    let stream = WebSocket::try_from(socket.clone()).ok()?;
    // Ends at the first error or close. A frame we cannot read is treated as an end
    // too: carrying on would leave the screen silently out of date.
    let frames = stream
        .map(|message| match message {
            Ok(Message::Text(text)) => match serde_json::from_str(&text) {
                Ok(frame) => Some(frame),
                Err(error) => {
                    leptos::logging::error!("unreadable frame: {error}");
                    None
                }
            },
            _ => None,
        })
        .take_while(|frame| std::future::ready(frame.is_some()))
        .filter_map(std::future::ready);
    Some(Channel {
        outbox: Rc::new(Socket(socket)),
        frames: frames.boxed_local(),
    })
}

/// Status and body. Status 0 means that there was no answer.
type Answered = oneshot::Sender<(u16, String)>;

/// A file on its way. `fetch` cannot tell how much of it left, `XMLHttpRequest` can.
struct Upload {
    request: XmlHttpRequest,
    _on_progress: Closure<dyn FnMut(ProgressEvent)>,
    _on_end: Closure<dyn FnMut()>,
}

impl Upload {
    fn start(path: &str, file: &Blob, sent: Box<dyn Fn(u64)>, answered: Answered) -> Option<Self> {
        let request = XmlHttpRequest::new().ok()?;
        request.open_with_async("POST", path, true).ok()?;
        let on_progress =
            Closure::<dyn FnMut(_)>::new(move |event: ProgressEvent| sent(event.loaded() as u64));
        let progress = Some(on_progress.as_ref().unchecked_ref());
        request.upload().ok()?.set_onprogress(progress);
        let answered = Cell::new(Some(answered));
        // Runs once, whether the server answered or the connection broke.
        let on_end = Closure::<dyn FnMut()>::new({
            let request = request.clone();
            move || {
                if let Some(answered) = answered.take() {
                    let status = request.status().unwrap_or_default();
                    let body = request.response_text().ok().flatten();
                    let _ = answered.send((status, body.unwrap_or_default()));
                }
            }
        });
        request.set_onloadend(Some(on_end.as_ref().unchecked_ref()));
        request.send_with_opt_blob(Some(file)).ok()?;
        Some(Self {
            request,
            _on_progress: on_progress,
            _on_end: on_end,
        })
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        // First, because `abort` would call them.
        self.request.set_onloadend(None);
        if let Ok(upload) = self.request.upload() {
            upload.set_onprogress(None);
        }
        let _ = self.request.abort();
    }
}

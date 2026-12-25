//! Adding a machine: its socket at `/link/new`, and the page that somebody opens for it.

use super::{
    Failure, Reply, SESSION, Shared, SignedIn, Visitor, body, cookie_digest, link::bearer, now,
    too_many,
};
use crate::{
    links::{Asker, LIFETIME, Machine, Request},
    store::{Added, NewMachine},
};
use axum::{
    Json,
    extract::{
        Path, State,
        rejection::JsonRejection,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::Response,
};
use rustycrew_connect_api::link::{
    FromMachine, LinkAsk, LinkOffer, MAX_LINK_MESSAGE, MAX_MACHINE_NAME, ToMachine, plain,
};
use rustycrew_peer::{HANDSHAKE_TIME, PING_EVERY, SILENCE};
use rustycrew_proto::ErrorCode;
use std::time::Duration;
use tokio::time::{Instant, sleep, timeout_at};

const MAX_SHORT: usize = 32;

pub(super) async fn upgrade(
    State(app): State<Shared>,
    visitor: Visitor,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Reply<Response> {
    let token = bearer(&headers)?;
    Ok(upgrade
        .max_message_size(MAX_LINK_MESSAGE)
        .max_frame_size(MAX_LINK_MESSAGE)
        .on_upgrade(async move |socket| {
            let mut line = Line(socket);
            if let Err(message) = add(&app, &visitor, token, &mut line).await {
                let _ = line.say(&ToMachine::Refused { message }).await;
            }
            let _ = line.0.send(Message::Close(None)).await;
        }))
}

/// The socket of a machine that wants to be added.
struct Line(WebSocket);

const GONE: &str = "The connection was lost.";

impl Line {
    async fn say(&mut self, message: &ToMachine) -> Result<(), String> {
        let text = serde_json::to_string(message).map_err(|error| error.to_string())?;
        let sent = self.0.send(Message::Text(text.into())).await;
        sent.map_err(|_| GONE.to_owned())
    }

    /// The next message. Only an error of the socket ends it, or `until`.
    async fn hear(&mut self, until: Instant) -> Result<FromMachine, String> {
        const LATE: &str = "The request has ended: nobody answered in time.";
        const STRANGE: &str = "Connect did not understand this machine. Update both.";
        let mut heard = Instant::now();
        loop {
            // The pings also keep proxies from closing a socket that says nothing.
            let message = tokio::select! {
                message = timeout_at(until, self.0.recv()) => message.map_err(|_| LATE)?,
                () = sleep(PING_EVERY) => {
                    if heard.elapsed() > SILENCE || self.0.send(Message::Ping("".into())).await.is_err() {
                        return Err(GONE.into());
                    }
                    continue;
                }
            };
            heard = Instant::now();
            match message {
                Some(Ok(Message::Text(text))) => match serde_json::from_str(&text) {
                    Ok(FromMachine::Unknown) => {}
                    Ok(message) => return Ok(message),
                    Err(_) => return Err(STRANGE.into()),
                },
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Binary(_))) => return Err(STRANGE.into()),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(GONE.into()),
            }
        }
    }
}

async fn add(
    app: &Shared,
    visitor: &Visitor,
    token: String,
    line: &mut Line,
) -> Result<(), String> {
    let first = line.hear(Instant::now() + HANDSHAKE_TIME).await?;
    let (machine, key) = introduction(first).ok_or("The machine did not say who it is.")?;
    let added = app
        .links
        .add(machine.clone(), visitor.0, visitor.household(), now());
    let (code, request, mut asked) =
        added.ok_or("Too many machines wait to be added. Try again in some minutes.")?;
    line.say(&ToMachine::Code { code }).await?;
    let until = Instant::now() + Duration::from_millis(LIFETIME.unsigned_abs());
    let asker = tokio::select! {
        asker = &mut asked => asker.map_err(|_| GONE)?,
        // It has nothing to say yet: this ends with the time or the socket.
        early = line.hear(until) => {
            return Err(early.err().unwrap_or_else(|| "The machine answered too early.".into()));
        }
    };
    let question = ToMachine::Asked {
        account: asker.account_name.clone(),
        browser: asker.browser.clone(),
        address: asker.address.to_string(),
    };
    line.say(&question).await?;
    let answer = line.hear(until).await;
    let new = NewMachine {
        name: machine.name,
        public_key: key,
        token_hash: token,
        version: machine.version,
    };
    decide(app, request, asker, new, answer, line).await
}

fn introduction(message: FromMachine) -> Option<(Machine, Vec<u8>)> {
    let FromMachine::Ask {
        name,
        system,
        version,
        key,
    } = message
    else {
        return None;
    };
    let name = match plain(&name, MAX_MACHINE_NAME) {
        name if name.is_empty() => "Unnamed machine".into(),
        name => name,
    };
    let machine = Machine {
        name,
        system: plain(&system, MAX_SHORT),
        version: plain(&version, MAX_SHORT),
    };
    Some((machine, read_key(&key)?))
}

/// 32 bytes in hexadecimal digits.
fn read_key(text: &str) -> Option<Vec<u8>> {
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let pairs = (0..text.len()).step_by(2);
    pairs
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// The user of the machine answered, or not. Tells both sides what came of it.
async fn decide(
    app: &Shared,
    request: Request,
    asker: Asker,
    machine: NewMachine,
    answer: Result<FromMachine, String>,
    line: &mut Line,
) -> Result<(), String> {
    let outcome = match answer {
        Ok(FromMachine::Answer { accept: true }) => accept(app, &asker, machine).await,
        Ok(_) => Err("The answer on the machine was no.".into()),
        Err(message) => Err(message),
    };
    if outcome.is_ok() {
        tracing::info!(account = asker.account_name, "machine added");
        app.relay.list_changed();
    }
    // The machine first: the browser then finds it on its way online.
    let told = match &outcome {
        Ok(id) => {
            let machine = id.clone();
            line.say(&ToMachine::Linked { machine }).await
        }
        Err(message) => Err(message.clone()),
    };
    request.finish(outcome, now());
    told
}

async fn accept(app: &Shared, asker: &Asker, machine: NewMachine) -> Result<String, String> {
    let broken = |error: anyhow::Error| {
        tracing::error!("cannot add a machine: {error:#}");
        "Something went wrong on the server. Its log has the details.".to_owned()
    };
    let visit = app.store.visit(asker.session.clone(), now()).await;
    let visit = visit.map_err(broken)?;
    let visit = visit.filter(|visit| visit.account.id == asker.account);
    if visit.is_none() {
        return Err("The browser that asked has signed out.".into());
    }
    let add = app
        .store
        .add_machine(asker.account.clone(), machine, now())
        .await;
    match add.map_err(broken)? {
        Added::Machine(id) => {
            // An older link of the same machine has just lost its token.
            app.relay.end_machine(&id);
            Ok(id)
        }
        Added::Full(limit) => Err(format!(
            "This account has {limit} machines already, the most that this server allows. Remove one first."
        )),
    }
}

fn unknown_code() -> Failure {
    Failure::new(
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
        "No machine waits with this code. Check it, or run the command again to get a new one.",
    )
}

pub(super) async fn look(
    State(app): State<Shared>,
    SignedIn(visit): SignedIn,
    visitor: Visitor,
    Path(code): Path<String>,
) -> Reply<Json<LinkOffer>> {
    let keys = [visitor.key()];
    app.limits.take(&keys, now()).map_err(too_many)?;
    let offer = app.links.look(&code, &visit.account.id, now());
    let offer = offer.ok_or_else(unknown_code)?;
    app.limits.give_back(&keys);
    Ok(Json(offer))
}

pub(super) async fn ask(
    State(app): State<Shared>,
    SignedIn(visit): SignedIn,
    visitor: Visitor,
    headers: HeaderMap,
    Path(code): Path<String>,
    form: Result<Json<LinkAsk>, JsonRejection>,
) -> Reply<StatusCode> {
    let form = body(form)?;
    let keys = [visitor.key()];
    app.limits.take(&keys, now()).map_err(too_many)?;
    let asker = Asker {
        account: visit.account.id,
        account_name: visit.account.name,
        session: cookie_digest(&headers, SESSION).unwrap_or_default(),
        browser: super::entry::clean_name(&form.browser),
        address: visitor.0,
    };
    if !app.links.ask(&code, asker, now()) {
        return Err(unknown_code());
    }
    app.limits.give_back(&keys);
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_32_bytes() {
        assert_eq!(read_key(&"0f".repeat(32)), Some(vec![15; 32]));
        for wrong in [
            String::new(),
            "0f".repeat(31),
            "0f".repeat(33),
            "é".repeat(32),
            "+f".repeat(32),
        ] {
            assert_eq!(read_key(&wrong), None, "{wrong}");
        }
    }

    #[test]
    fn machines_are_shown_in_plain_words() {
        let ask = |name: &str| FromMachine::Ask {
            name: name.into(),
            system: "Linux\n".into(),
            version: "1".repeat(99),
            key: "00".repeat(32),
        };
        let (machine, key) = introduction(ask("de\u{1b}sk")).unwrap();
        assert_eq!(
            (machine.name.as_str(), machine.system.as_str()),
            ("desk", "Linux")
        );
        assert_eq!((machine.version.len(), key.len()), (MAX_SHORT, 32));
        assert_eq!(
            introduction(ask("\u{7}")).unwrap().0.name,
            "Unnamed machine"
        );
        assert!(introduction(FromMachine::Answer { accept: true }).is_none());
    }
}

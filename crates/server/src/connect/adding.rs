//! Getting this machine into an account: a code, somebody who opens it, and the question that
//! only the user of this machine answers. Nothing is stored before the yes.

use super::{
    Connect, adopt,
    dial::{self, DialError, Socket},
    shown,
};
use crate::{
    Shared,
    api::{Reply, invalid, not_found},
    auth::{Auth, new_code, scannable_qr},
    util::{first_chars, now, random_token},
};
use futures_util::{SinkExt, StreamExt};
use rustycrew_connect_api::{
    address,
    link::{
        FromMachine, LINK_MINUTES, MAX_LINK_MESSAGE, MAX_MACHINE_NAME, ToMachine, from_hex,
        key_check_context, plain, to_hex,
    },
};
use rustycrew_peer::MAX_TARGET;
use rustycrew_proto::{
    Access, ConnectRequest, ConnectStatus, ConnectStep, ErrorCode, Millis, RpcError,
};
use rustycrew_store::ConnectAccount;
use std::time::Duration;
use tokio::{sync::mpsc, time::timeout};
use tokio_tungstenite::tungstenite::Message;

/// How long the server may take to give a code.
const FIRST_ANSWER: Duration = Duration::from_secs(10);
/// The server pings more often than that.
const SILENCE: Duration = Duration::from_secs(60);
const LOST: &str = "The connection to the Connect server was lost. Start again.";

pub(super) struct Pending {
    request: ConnectRequest,
    /// Takes the answer. Its task ends when this is dropped.
    answer: mpsc::Sender<bool>,
}

impl Pending {
    pub fn shown(&self) -> ConnectRequest {
        self.request.clone()
    }
}

impl Connect {
    /// Answers the question of a request, or gives it up.
    pub(crate) fn answer(&self, code: &str, accept: bool) -> Reply<ConnectStatus> {
        const GONE: &str = "This request has ended. Start again.";
        let mut state = self.state();
        let pending = state.request.as_mut();
        let Some(pending) = pending.filter(|pending| pending.request.code == code) else {
            return Err(not_found(GONE));
        };
        if pending.request.step == ConnectStep::Adding {
            return Err(invalid("This question is answered already."));
        }
        if !accept {
            // The task tells the server, or finds that nobody waits for it any more.
            let _ = pending.answer.try_send(false);
            state.request = None;
        } else if matches!(pending.request.step, ConnectStep::Asked { .. }) {
            pending.answer.try_send(true).map_err(|_| not_found(GONE))?;
            pending.request.step = ConnectStep::Adding;
        } else {
            return Err(invalid("Nobody has asked for this machine yet."));
        }
        drop(state);
        Ok(self.status())
    }

    /// Changes the request of this code. False when it is gone.
    fn advance(&self, code: &str, step: Option<ConnectStep>) -> bool {
        let mut state = self.state();
        let pending = state.request.as_mut();
        let Some(pending) = pending.filter(|pending| pending.request.code == code) else {
            return false;
        };
        match step {
            Some(step) => pending.request.step = step,
            None => state.request = None,
        }
        true
    }
}

/// `connect.example.com` alone is meant as HTTPS.
fn origin(typed: &str) -> Reply<String> {
    let typed = typed.trim();
    let address = if typed.contains("://") {
        typed.to_owned()
    } else {
        format!("https://{typed}")
    };
    address::origin(&address).map_err(|problem| {
        let mut words = problem.chars();
        let first = words.next().map(|c| c.to_uppercase().to_string());
        invalid(format!("{}{}.", first.unwrap_or_default(), words.as_str()))
    })
}

/// Asks the server at `url` for a code.
pub(crate) async fn start(app: &Shared, url: &str) -> Reply<ConnectStatus> {
    let url = origin(url)?;
    app.connect.may_start(&url)?;
    let token = random_token();
    let external = |message: String| RpcError::new(ErrorCode::External, message);
    let socket = dial::open(&url, "/link/new", &token, MAX_LINK_MESSAGE).await;
    let socket = socket.map_err(|error| {
        external(match error {
            DialError::NotAllowed | DialError::Disabled => {
                format!("{url} refused this machine.")
            }
            DialError::Failed(message) => message,
        })
    })?;
    let mut line = Line(socket);
    line.say(&introduction(app)).await.map_err(external)?;
    let first = timeout(FIRST_ANSWER, first_answer(app, &url, &mut line)).await;
    let code = match first.unwrap_or_else(|_| Err(LOST.into())) {
        Ok(ToMachine::Code { code }) => shown(&code),
        Ok(ToMachine::Refused { message }) => return Err(external(shown(&message))),
        Ok(_) => return Err(external(format!("{url} did not give a code. Update it."))),
        Err(message) => return Err(external(message)),
    };
    let approves = app.connect.browsers().allows(Access::Full);
    let pairing = approves.map(|access| (new_code(), access));
    let link = match &pairing {
        // In the fragment: the server never sees the second half, which lets a browser in.
        Some((pairing, _)) => format!("{url}/add#{code}-{pairing}"),
        None => format!("{url}/add#{code}"),
    };
    let request = ConnectRequest {
        qr: scannable_qr(&link)?,
        link,
        approves,
        url: url.clone(),
        code: code.clone(),
        expires_at: now() + Millis::from(LINK_MINUTES) * 60 * 1000,
        step: ConnectStep::Waiting,
    };
    let (answer, answers) = mpsc::channel(1);
    // In place of an earlier request, whose task ends with its channel.
    app.connect.state().request = Some(Pending { request, answer });
    let wanted = Wanted {
        url,
        token,
        pairing,
    };
    tokio::spawn(follow(app.clone(), line, code, wanted, answers));
    Ok(app.connect.status())
}

/// What the server says once this machine has shown that its key is its own.
async fn first_answer(app: &Shared, url: &str, line: &mut Line) -> Result<ToMachine, String> {
    loop {
        match line.hear().await? {
            ToMachine::Prove { question } => {
                let answer = from_hex(&question).and_then(|question| {
                    app.machine.answer_check(&question, &key_check_context(url))
                });
                // Without an answer the server says why it refuses, and with which address.
                let answer = to_hex(&answer.unwrap_or_default());
                line.say(&FromMachine::Proof { answer }).await?;
            }
            ToMachine::Unknown => {}
            other => return Ok(other),
        }
    }
}

fn introduction(app: &Shared) -> FromMachine {
    let system = match std::env::consts::OS {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        other => other,
    };
    FromMachine::Ask {
        name: first_chars(&app.config.server_name, MAX_MACHINE_NAME).to_owned(),
        system: system.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        key: to_hex(app.machine.public().as_bytes()),
    }
}

/// The socket of a request.
struct Line(Socket);

impl Line {
    async fn say(&mut self, message: &FromMachine) -> Result<(), String> {
        let text = serde_json::to_string(message).map_err(|error| error.to_string())?;
        let sent = self.0.send(Message::text(text)).await;
        sent.map_err(|_| LOST.to_owned())
    }

    async fn hear(&mut self) -> Result<ToMachine, String> {
        loop {
            let message = timeout(SILENCE, self.0.next()).await;
            match message.map_err(|_| LOST)? {
                Some(Ok(Message::Text(text))) => {
                    return serde_json::from_str(&text)
                        .map_err(|_| "The server says something unknown. Update it.".to_owned());
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(LOST.into()),
                Some(Ok(_)) => {}
            }
        }
    }
}

/// What a yes will store.
struct Wanted {
    url: String,
    token: String,
    /// Lets the browser in that opened the link.
    pairing: Option<(String, Access)>,
}

/// The list that has this machine now.
struct Added {
    account: String,
    machine: String,
}

/// Follows a request to its end, and shows what comes of it.
async fn follow(
    app: Shared,
    mut line: Line,
    code: String,
    wanted: Wanted,
    answers: mpsc::Receiver<bool>,
) {
    let ended = match settle(&app, &mut line, &code, answers).await {
        Ok(Some(added)) => {
            let adopted = keep(&app, added, wanted).await;
            adopted.err().map(|error| {
                tracing::error!("cannot keep the link: {error:#}");
                "The link could not be saved. The log of RustyCrew has the details.".into()
            })
        }
        // Given up here: there is nothing to show any more.
        Ok(None) => None,
        Err(message) => Some(message),
    };
    let step = ended.map(|message| ConnectStep::Ended { message });
    app.connect.advance(&code, step);
    let _ = line.0.close(None).await;
}

async fn keep(app: &Shared, added: Added, wanted: Wanted) -> anyhow::Result<()> {
    let Added { account, machine } = added;
    // Before the machine is online: the browser tries as soon as it is.
    if let Some((code, access)) = wanted.pairing
        && app.connect.browsers().allows(access).is_some()
    {
        let kept = Auth::keep_code(app, &code, access, None).await;
        kept.map_err(|error| anyhow::anyhow!(error.message))?;
    }
    let account = ConnectAccount {
        url: wanted.url,
        account,
        machine,
    };
    adopt(app, account, wanted.token).await
}

/// `None` when the user gave the request up.
async fn settle(
    app: &Shared,
    line: &mut Line,
    code: &str,
    mut answers: mpsc::Receiver<bool>,
) -> Result<Option<Added>, String> {
    let mut asker = None;
    loop {
        let heard = tokio::select! {
            answer = answers.recv() => {
                let accept = answer == Some(true);
                let said = line.say(&FromMachine::Answer { accept }).await;
                if !accept {
                    return Ok(None);
                }
                said?;
                continue;
            }
            heard = line.hear() => heard?,
        };
        match heard {
            ToMachine::Asked {
                account,
                browser,
                address,
            } => {
                let account = shown(&account);
                asker = Some(account.clone());
                let step = ConnectStep::Asked {
                    account,
                    browser: shown(&browser),
                    address: shown(&address),
                };
                app.connect.advance(code, Some(step));
            }
            // A server that skips the question gets no machine.
            ToMachine::Linked { machine } if is_answered(app, code) => {
                let machine = plain(&machine, MAX_TARGET);
                return Ok(asker.map(|account| Added { account, machine }));
            }
            ToMachine::Linked { .. } => {
                return Err("The server did not wait for your answer.".into());
            }
            ToMachine::Refused { message } => return Err(shown(&message)),
            ToMachine::Prove { .. } | ToMachine::Code { .. } | ToMachine::Unknown => {}
        }
    }
}

fn is_answered(app: &Shared, code: &str) -> bool {
    let state = app.connect.state();
    let pending = state.request.as_ref();
    pending.is_some_and(|pending| {
        pending.request.code == code && pending.request.step == ConnectStep::Adding
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_name_is_an_https_address() {
        let ok = |typed| origin(typed).unwrap();
        assert_eq!(ok(" Connect.example.com "), "https://connect.example.com");
        assert_eq!(
            ok("https://connect.example.com/"),
            "https://connect.example.com"
        );
        assert_eq!(ok("http://localhost:8080"), "http://localhost:8080");
        for wrong in ["", "http://connect.example.com", "https://a.b/c", "é é"] {
            let message = origin(wrong).unwrap_err().message;
            assert!(message.ends_with('.'), "{message}");
            assert!(!message.starts_with(char::is_lowercase), "{message}");
        }
    }
}

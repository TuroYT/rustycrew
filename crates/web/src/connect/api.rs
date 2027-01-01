//! The calls of the Connect pages.

use gloo_net::http::{Method, Request, RequestBuilder, Response};
use rustycrew_connect_api::link::{LinkAsk, LinkOffer, MachineList};
use rustycrew_connect_api::*;
use rustycrew_i18n::{t, tf};
use rustycrew_proto::RpcError;
use serde::{Serialize, de::DeserializeOwned};
use web_sys::AbortSignal;

/// Why a call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Written to be shown as it is.
    pub message: String,
    /// The session ended.
    pub signed_out: bool,
}

impl Problem {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            signed_out: false,
        }
    }
}

type Reply<T> = Result<T, Problem>;

pub async fn state() -> Reply<State> {
    read(Method::GET, "/api/state").await
}

pub async fn set_up(form: &SetUp) -> Reply<()> {
    send(Method::POST, "/api/setup", Some(form)).await
}

pub async fn reset(form: &Reset) -> Reply<()> {
    send(Method::POST, "/api/reset", Some(form)).await
}

pub async fn public() -> Reply<Public> {
    read(Method::GET, "/api/public").await
}

pub async fn sign_up(form: &SignUp) -> Reply<()> {
    let sent = send(Method::POST, "/api/sign-up", Some(form)).await;
    sent.map_err(not_a_session)
}

pub async fn delete_account(password: String) -> Reply<()> {
    let body = DeleteAccount { password };
    send(Method::POST, "/api/account/delete", Some(&body)).await
}

pub async fn overview() -> Reply<Overview> {
    read(Method::GET, "/api/overview").await
}

pub async fn registration() -> Reply<Registration> {
    read(Method::GET, "/api/registration").await
}

pub async fn save_registration(new: &Registration) -> Reply<()> {
    send(Method::PUT, "/api/registration", Some(new)).await
}

pub async fn legal() -> Reply<Legal> {
    read(Method::GET, "/api/legal").await
}

pub async fn save_legal(legal: &Legal) -> Reply<()> {
    send(Method::PUT, "/api/legal", Some(legal)).await
}

pub async fn sign_in(form: &SignIn) -> Reply<()> {
    // A refusal here is about the password and not about a session.
    let sent = send(Method::POST, "/api/sign-in", Some(form)).await;
    sent.map_err(not_a_session)
}

pub async fn sign_out() -> Reply<()> {
    act(Method::POST, "/api/sign-out").await
}

pub async fn change_password(form: &ChangePassword) -> Reply<()> {
    send(Method::POST, "/api/password", Some(form)).await
}

pub async fn sessions() -> Reply<Vec<Session>> {
    read(Method::GET, "/api/sessions").await
}

pub async fn end_session(id: i64) -> Reply<()> {
    act(Method::DELETE, &format!("/api/sessions/{id}")).await
}

/// The machines, once they differ from the list of the tag `known`. The server answers after a
/// while in any case.
pub async fn machines(known: &str, cancel: &AbortSignal) -> Reply<MachineList> {
    let path = format!("/api/machines?known={known}");
    let request = RequestBuilder::new(&path).abort_signal(Some(cancel));
    understood(sent(request.build()).await?).await
}

pub async fn link_offer(code: &str) -> Reply<LinkOffer> {
    read(Method::GET, &link_path(code)).await
}

pub async fn link_ask(code: &str, form: &LinkAsk) -> Reply<()> {
    send(Method::POST, &link_path(code), Some(form)).await
}

fn link_path(code: &str) -> String {
    format!("/api/links/{}", crate::router::encode(code))
}

pub async fn remove_machine(id: &str) -> Reply<()> {
    let path = format!("/api/machines/{}", crate::router::encode(id));
    act(Method::DELETE, &path).await
}

pub async fn settings() -> Reply<Settings> {
    read(Method::GET, "/api/settings").await
}

pub async fn save_settings(settings: &Settings) -> Reply<()> {
    send(Method::PUT, "/api/settings", Some(settings)).await
}

pub async fn members() -> Reply<Members> {
    read(Method::GET, "/api/members").await
}

/// A link for a new member, or for a new password of the member `member`.
pub async fn invite(member: Option<String>) -> Reply<Invited> {
    let body = Invite { member };
    let sent = answer(Method::POST, "/api/invitations", Some(&body)).await;
    understood(sent?).await
}

pub async fn cancel_invitation(id: i64) -> Reply<()> {
    act(Method::DELETE, &format!("/api/invitations/{id}")).await
}

pub async fn set_disabled(id: &str, disabled: bool) -> Reply<()> {
    let path = format!("/api/members/{}", crate::router::encode(id));
    send(Method::PUT, &path, Some(&Disable { disabled })).await
}

pub async fn delete_member(id: &str) -> Reply<()> {
    let path = format!("/api/members/{}", crate::router::encode(id));
    act(Method::DELETE, &path).await
}

/// What a link is for. A refusal is about the link and not about a session.
pub async fn join_look(code: &str) -> Reply<Joining> {
    let body = Look {
        code: code.to_owned(),
    };
    let sent = answer(Method::POST, "/api/join/look", Some(&body)).await;
    understood(sent.map_err(not_a_session)?).await
}

pub async fn join(form: &Join) -> Reply<()> {
    send(Method::POST, "/api/join", Some(form))
        .await
        .map_err(not_a_session)
}

fn not_a_session(problem: Problem) -> Problem {
    Problem::new(problem.message)
}

pub async fn forget_restore() -> Reply<()> {
    act(Method::DELETE, "/api/restored").await
}

async fn act(method: Method, path: &str) -> Reply<()> {
    send(method, path, None::<&()>).await
}

async fn send(method: Method, path: &str, body: Option<&impl Serialize>) -> Reply<()> {
    answer(method, path, body).await.map(|_| ())
}

async fn read<T: DeserializeOwned>(method: Method, path: &str) -> Reply<T> {
    understood(answer(method, path, None::<&()>).await?).await
}

async fn understood<T: DeserializeOwned>(answer: Response) -> Reply<T> {
    let value = answer.json().await;
    value.map_err(|_| {
        Problem::new(t!(
            "The server sent an answer this page does not understand. Reload the page.",
            "Le serveur a envoyé une réponse que cette page ne comprend pas. Rechargez la page."
        ))
    })
}

async fn answer(method: Method, path: &str, body: Option<&impl Serialize>) -> Reply<Response> {
    let request = RequestBuilder::new(path).method(method);
    sent(match body {
        Some(body) => request.json(body),
        None => request.build(),
    })
    .await
}

async fn sent(request: Result<Request, gloo_net::Error>) -> Reply<Response> {
    let unreachable = |_| {
        Problem::new(t!(
            "The server cannot be reached. Check your connection, then try again.",
            "Le serveur est injoignable. Vérifiez votre connexion, puis réessayez."
        ))
    };
    let response = request.map_err(unreachable)?.send().await;
    let response = response.map_err(unreachable)?;
    if response.ok() {
        return Ok(response);
    }
    let status = response.status();
    let message = match response.json::<RpcError>().await {
        Ok(error) => error.message,
        Err(_) => tf!(
            "The server answered with error {status}. Try again in a moment.",
            "Le serveur a répondu avec l’erreur {status}. Réessayez dans un instant."
        ),
    };
    Err(Problem {
        message,
        signed_out: status == 401,
    })
}

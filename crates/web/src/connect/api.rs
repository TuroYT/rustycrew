//! The calls of the Connect pages.

use gloo_net::http::{Method, RequestBuilder, Response};
use rustycrew_connect_api::*;
use rustycrew_proto::RpcError;
use serde::{Serialize, de::DeserializeOwned};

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

pub async fn sign_in(form: &SignIn) -> Reply<()> {
    // A refusal here is about the password and not about a session.
    let refused = |problem: Problem| Problem::new(problem.message);
    let sent = send(Method::POST, "/api/sign-in", Some(form)).await;
    sent.map_err(refused)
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

pub async fn machines() -> Reply<Vec<Machine>> {
    read(Method::GET, "/api/machines").await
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
    let answer = answer(method, path, None::<&()>).await?;
    let value = answer.json().await;
    value.map_err(|_| {
        Problem::new("The server sent an answer this page does not understand. Reload the page.")
    })
}

async fn answer(method: Method, path: &str, body: Option<&impl Serialize>) -> Reply<Response> {
    let unreachable =
        |_| Problem::new("The server cannot be reached. Check your connection, then try again.");
    let request = RequestBuilder::new(path).method(method);
    let request = match body {
        Some(body) => request.json(body),
        None => request.build(),
    };
    let response = request.map_err(unreachable)?.send().await;
    let response = response.map_err(unreachable)?;
    if response.ok() {
        return Ok(response);
    }
    let status = response.status();
    let message = match response.json::<RpcError>().await {
        Ok(error) => error.message,
        Err(_) => format!("The server answered with error {status}. Try again in a moment."),
    };
    Err(Problem {
        message,
        signed_out: status == 401,
    })
}

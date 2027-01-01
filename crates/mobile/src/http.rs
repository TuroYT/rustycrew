//! The few requests of the Connect server, over the same TLS as its sockets.

use crate::{address::Address, answer::one_line, error::CoreError, socket};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    HeaderMap, Method, Request, StatusCode,
    body::Bytes,
    client::conn::http1,
    header::{ACCEPT, CONTENT_TYPE, COOKIE, HOST, ORIGIN, SET_COOKIE, USER_AGENT},
};
use hyper_util::rt::TokioIo;
use rustls::ClientConfig;
use rustycrew_i18n::t;
use rustycrew_proto::RpcError;
use serde::{Serialize, de::DeserializeOwned};
use std::{sync::Arc, time::Duration};
use tokio::time::timeout;

pub(crate) const AGENT: &str = if cfg!(target_os = "ios") {
    concat!("rustycrew-ios/", env!("CARGO_PKG_VERSION"))
} else {
    concat!("rustycrew-android/", env!("CARGO_PKG_VERSION"))
};
/// Enough for 500 machines, the most that an account can have.
const MAX_ANSWER: usize = 1024 * 1024;

/// Of what a server says about a refusal. The app shows it in its own window.
const MAX_WORDS: usize = 300;

/// A Connect server and the cookies that this phone has from it.
pub(crate) struct Site<'a> {
    pub tls: &'a Arc<ClientConfig>,
    /// As browsers write it.
    pub origin: &'a str,
    pub cookies: String,
}

pub(crate) struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
    origin: String,
}

impl Site<'_> {
    pub async fn get(&self, path: &str, patience: Duration) -> Result<Answer, CoreError> {
        self.send(Method::GET, path, Vec::new(), patience).await
    }

    pub async fn post(
        &self,
        path: &str,
        form: &impl Serialize,
        patience: Duration,
    ) -> Result<Answer, CoreError> {
        let body = serde_json::to_vec(form).map_err(|error| self.strange(&error))?;
        self.send(Method::POST, path, body, patience).await
    }

    pub async fn send(
        &self,
        method: Method,
        path: &str,
        body: Vec<u8>,
        patience: Duration,
    ) -> Result<Answer, CoreError> {
        let exchange = self.exchange(method, path, body);
        timeout(patience, exchange).await.unwrap_or_else(|_| {
            Err(CoreError::ConnectUnreachable {
                address: self.origin.to_owned(),
                reason: t!("it does not answer in time", "pas de réponse à temps").into(),
            })
        })
    }

    async fn exchange(
        &self,
        method: Method,
        path: &str,
        body: Vec<u8>,
    ) -> Result<Answer, CoreError> {
        let address = Address::parse(self.origin)?;
        let stream = socket::dial(&address, self.tls)
            .await
            .map_err(|error| error.of_connect(self.origin))?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|error| self.strange(&error))?;
        // Ends with the sender.
        tokio::spawn(connection);
        let host = self.origin.split_once("://").map_or("", |(_, host)| host);
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, host)
            .header(ORIGIN, self.origin)
            .header(USER_AGENT, AGENT)
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .header(COOKIE, &self.cookies)
            .body(Full::new(Bytes::from(body)))
            .map_err(|error| self.strange(&error))?;
        let answer = sender
            .send_request(request)
            .await
            .map_err(|error| self.interrupted(&error))?;
        let (head, body) = answer.into_parts();
        let body = Limited::new(body, MAX_ANSWER)
            .collect()
            .await
            .map_err(|error| self.strange(&error))?;
        Ok(Answer {
            status: head.status,
            headers: head.headers,
            body: body.to_bytes(),
            origin: self.origin.to_owned(),
        })
    }

    /// A server that stops answers nothing, which is not the answer of another program.
    fn interrupted(&self, error: &hyper::Error) -> CoreError {
        if error.is_parse() {
            return self.strange(error);
        }
        CoreError::ConnectUnreachable {
            address: self.origin.to_owned(),
            reason: t!("it closed the connection", "la connexion a été fermée").into(),
        }
    }

    fn strange(&self, reason: &dyn std::fmt::Display) -> CoreError {
        CoreError::NotConnect {
            address: self.origin.to_owned(),
            reason: reason.to_string(),
        }
    }
}

impl Answer {
    /// Fails with the words of the server when it refused.
    pub fn accepted(self) -> Result<Self, CoreError> {
        if self.status.is_success() {
            return Ok(self);
        }
        Err(match serde_json::from_slice::<RpcError>(&self.body) {
            Ok(error) => CoreError::Connect {
                message: one_line(&error.message).chars().take(MAX_WORDS).collect(),
                address: self.origin,
            },
            Err(_) => status_error(&self.origin, self.status.as_u16()),
        })
    }

    pub fn is_signed_out(&self) -> bool {
        self.status == StatusCode::UNAUTHORIZED
    }

    pub fn read<T: DeserializeOwned>(&self) -> Result<T, CoreError> {
        serde_json::from_slice(&self.body).map_err(|error| CoreError::NotConnect {
            address: self.origin.clone(),
            reason: error.to_string(),
        })
    }

    /// The value of a cookie that the server sets.
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.headers
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|line| line.to_str().ok()?.split(';').next()?.split_once('='))
            .find(|(key, value)| key.trim() == name && !value.is_empty())
            .map(|(_, value)| value.to_owned())
    }
}

/// For an answer without words of Connect: a proxy, or something else at this address.
pub(crate) fn status_error(origin: &str, status: u16) -> CoreError {
    let address = origin.to_owned();
    match status {
        502..=504 => CoreError::ConnectUnreachable {
            address,
            reason: t!(
                "its proxy answers, but Connect does not run behind it",
                "son proxy répond, mais Connect ne tourne pas derrière"
            )
            .into(),
        },
        _ => CoreError::NotConnect {
            address,
            reason: format!("HTTP {status}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: u16, cookies: &[&str], body: &'static str) -> Answer {
        let mut headers = HeaderMap::new();
        for cookie in cookies {
            headers.append(SET_COOKIE, cookie.parse().unwrap());
        }
        Answer {
            status: StatusCode::from_u16(status).unwrap(),
            headers,
            body: Bytes::from_static(body.as_bytes()),
            origin: "https://c.example.com".into(),
        }
    }

    #[test]
    fn cookies_are_found_by_their_whole_name() {
        let answer = answer(204, &["ab=1; Path=/", "b=a=b; Secure", "c=; Max-Age=0"], "");
        assert_eq!(answer.cookie("ab").as_deref(), Some("1"));
        assert_eq!(answer.cookie("b").as_deref(), Some("a=b"));
        assert_eq!(answer.cookie("c"), None);
        assert_eq!(answer.cookie("a"), None);
    }

    #[test]
    fn refusals_are_said_in_the_words_of_the_server() {
        let words = r#"{"code":"forbidden","message":"No."}"#;
        let refused = answer(403, &[], words).accepted().err();
        assert_eq!(
            refused.map(|error| error.to_string()).as_deref(),
            Some("https://c.example.com says: No.")
        );
        let turned = r#"{"code":"forbidden","message":"a\n\u202eb"}"#;
        let refused = answer(403, &[], turned).accepted().err().unwrap();
        assert!(
            refused.to_string().ends_with(" says: a U+202Eb"),
            "{refused}"
        );
        for length in [300, 301] {
            let error = RpcError::new(rustycrew_proto::ErrorCode::Invalid, "é".repeat(length));
            let long = Answer {
                body: serde_json::to_vec(&error).unwrap().into(),
                ..answer(403, &[], "")
            };
            let said = long.accepted().err().unwrap().to_string();
            assert_eq!(said.matches('é').count(), 300, "{length}");
        }
        let away = answer(502, &[], "<html>").accepted().err().unwrap();
        assert!(matches!(away, CoreError::ConnectUnreachable { .. }));
        let page = answer(404, &[], "<html>").accepted().err().unwrap();
        assert!(matches!(page, CoreError::NotConnect { .. }), "{page}");
        assert!(answer(204, &[], "").accepted().is_ok());
        assert!(answer(200, &[], "<html>").read::<RpcError>().is_err());
    }
}

//! The few HTTP routes: session, pairing, uploads.

use crate::router::ONE_PAGE;
use gloo_net::http::{Request, Response};
use rustycrew_proto::*;
use serde::de::DeserializeOwned;

/// What the client of the site answers instead of asking the site for an address of the server.
pub fn alone() -> RpcError {
    RpcError::new(
        ErrorCode::Conflict,
        "This is a demo without a server, so nothing can be sent.",
    )
}

/// Where an attachment's bytes are served.
pub fn attachment_url(id: &AttachmentId) -> String {
    format!("/api/attachments/{}", crate::router::encode(id.as_str()))
}

#[derive(Debug, PartialEq, Eq)]
pub enum SessionError {
    /// This browser is not paired, or no longer.
    Unpaired,
    /// No usable answer. The server is down, or something else listens there.
    Unreachable,
}

pub async fn session() -> Result<SessionInfo, SessionError> {
    let response = Request::get("/api/session")
        .send()
        .await
        .map_err(|_| SessionError::Unreachable)?;
    match response.status() {
        401 => Err(SessionError::Unpaired),
        200 => response.json().await.map_err(|_| SessionError::Unreachable),
        _ => Err(SessionError::Unreachable),
    }
}

pub async fn pair(code: &str) -> Result<PairResponse, RpcError> {
    if ONE_PAGE {
        return Err(alone());
    }
    let request = PairRequest {
        code: code.trim().to_owned(),
        device_name: device_name(),
    };
    let request = Request::post("/api/pair").json(&request);
    read(request.map_err(unreachable)?.send().await).await
}

pub async fn logout() -> Result<(), RpcError> {
    if ONE_PAGE {
        return Err(alone());
    }
    let response = Request::post("/api/logout")
        .send()
        .await
        .map_err(unreachable)?;
    if response.ok() {
        Ok(())
    } else {
        Err(failure(response).await)
    }
}

/// Sends a file and returns what to put in `MessageInput::attachments`.
pub async fn upload(name: &str, file: &web_sys::Blob) -> Result<Attachment, RpcError> {
    if ONE_PAGE {
        return Err(alone());
    }
    if file.size() > MAX_ATTACHMENT_BYTES as f64 {
        let limit = MAX_ATTACHMENT_BYTES / 1024 / 1024;
        let message = format!("{name} is larger than {limit} MB.");
        return Err(RpcError::new(ErrorCode::Invalid, message));
    }
    let url = format!("/api/attachments?name={}", crate::router::encode(name));
    let request = Request::post(&url).body(file.clone());
    read(request.map_err(unreachable)?.send().await).await
}

async fn read<T: DeserializeOwned>(
    response: Result<Response, gloo_net::Error>,
) -> Result<T, RpcError> {
    let response = response.map_err(unreachable)?;
    if !response.ok() {
        return Err(failure(response).await);
    }
    response.json().await.map_err(|_| {
        RpcError::new(
            ErrorCode::Internal,
            "The server sent an answer this page does not understand. Reload the page.",
        )
    })
}

fn unreachable(_: gloo_net::Error) -> RpcError {
    RpcError::new(
        ErrorCode::External,
        "The server did not answer. Check that RustyCrew is running, then try again.",
    )
}

/// The server's own words when it sent some, else a plain reading of the status.
async fn failure(response: Response) -> RpcError {
    let status = response.status();
    match response.json::<RpcError>().await {
        Ok(error) => error,
        Err(_) => status_error(status),
    }
}

fn status_error(status: u16) -> RpcError {
    let (code, message) = match status {
        401 => (
            ErrorCode::Forbidden,
            "The code is wrong, already used or expired. Create a new one.".to_owned(),
        ),
        403 => (
            ErrorCode::Forbidden,
            "This device may not do that.".to_owned(),
        ),
        413 => (ErrorCode::Invalid, "The file is too large.".to_owned()),
        429 => (
            ErrorCode::Conflict,
            "Too many attempts. Wait a minute, then try again.".to_owned(),
        ),
        other => (
            ErrorCode::Internal,
            format!("The server answered with error {other}."),
        ),
    };
    RpcError::new(code, message)
}

fn device_name() -> String {
    let agent = web_sys::window()
        .and_then(|window| window.navigator().user_agent().ok())
        .unwrap_or_default();
    describe(&agent)
}

/// `Firefox on Android`, from a user agent string.
fn describe(agent: &str) -> String {
    // Order matters: Edge and Opera also say Chrome, and Chrome also says Safari.
    let browser = [
        ("Firefox/", "Firefox"),
        ("FxiOS/", "Firefox"),
        ("Edg", "Edge"),
        ("OPR/", "Opera"),
        ("CriOS/", "Chrome"),
        ("Chrome/", "Chrome"),
        ("Safari/", "Safari"),
    ];
    // Android also says Linux, and iPhones also say Mac OS X.
    let system = [
        ("Android", "Android"),
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Windows", "Windows"),
        ("Mac OS X", "Mac"),
        ("CrOS", "ChromeOS"),
        ("Linux", "Linux"),
    ];
    let find = |names: &[(&str, &'static str)], other| {
        names
            .iter()
            .find(|(token, _)| agent.contains(token))
            .map_or(other, |(_, name)| *name)
    };
    let browser = find(&browser, "Browser");
    match find(&system, "") {
        "" => browser.to_owned(),
        system => format!("{browser} on {system}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_named_after_browser_and_system() {
        for (agent, expected) in [
            (
                "Mozilla/5.0 (Android 16; Mobile; rv:147.0) Gecko/147.0 Firefox/147.0",
                "Firefox on Android",
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36 Edg/144.0.0.0",
                "Edge on Windows",
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Mobile/15E148 Safari/604.1",
                "Safari on iPhone",
            ),
            (
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36",
                "Chrome on Linux",
            ),
            ("", "Browser"),
        ] {
            assert_eq!(describe(agent), expected);
        }
    }

    #[test]
    fn attachment_urls_escape_their_id() {
        assert_eq!(attachment_url(&"a/b".into()), "/api/attachments/a%2Fb");
    }
}

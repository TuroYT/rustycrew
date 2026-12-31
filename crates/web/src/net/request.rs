//! The requests of a link that carries them inside its own session, and not over HTTP: what is
//! asked, and the reading of a whole answer.

use super::http::{self, Purpose};
use rustycrew_i18n::t;
use rustycrew_proto::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, BlobPropertyBag};

#[derive(Serialize)]
struct RequestHead<'a> {
    method: &'a str,
    path: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_type: Option<&'a str>,
}

/// The first part of a request.
pub fn head(method: &str, path: &str) -> Result<String, RpcError> {
    write_head(method, path, None)
}

/// The first part of an upload. The type is a hint for the agent, as the browser gives it to a
/// server that it reaches directly.
pub fn upload_head(path: &str, file: &Blob) -> Result<String, RpcError> {
    let mime = file.type_();
    write_head(
        "POST",
        path,
        Some(mime.as_str()).filter(|mime| !mime.is_empty()),
    )
}

fn write_head(method: &str, path: &str, content_type: Option<&str>) -> Result<String, RpcError> {
    let head = RequestHead {
        method,
        path,
        content_type,
    };
    serde_json::to_string(&head)
        .map_err(|error| RpcError::new(ErrorCode::Internal, error.to_string()))
}

#[derive(Debug, Deserialize)]
pub struct AnswerHead {
    pub status: u16,
    #[serde(default)]
    pub content_type: Option<String>,
}

impl AnswerHead {
    pub fn read(json: &[u8]) -> Result<Self, RpcError> {
        serde_json::from_slice(json).map_err(|_| http::unreadable())
    }
}

#[derive(Debug)]
pub struct Answer {
    pub head: AnswerHead,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }

    /// Fails with the reason of the machine when it did not do what was asked.
    pub fn accepted(self) -> Result<Self, RpcError> {
        match self.head.status {
            200..300 => Ok(self),
            status => Err(http::failure(status, &self.text(), Purpose::Other)),
        }
    }

    pub fn attachment(&self) -> Result<Attachment, RpcError> {
        http::answer(self.head.status, &self.text(), Purpose::Upload)
    }

    /// The body, with the type that the machine says it has.
    pub fn blob(self) -> Result<Blob, RpcError> {
        let answer = self.accepted()?;
        let bytes = js_sys::Uint8Array::from(answer.body.as_slice());
        let options = BlobPropertyBag::new();
        options.set_type(answer.head.content_type.as_deref().unwrap_or_default());
        let parts = js_sys::Array::of1(&bytes);
        Blob::new_with_u8_array_sequence_and_options(&parts, &options)
            .map_err(|_| http::unreadable())
    }
}

/// Reads the bytes `from..to` of a file.
pub async fn part_of(file: &Blob, from: u64, to: u64) -> Result<Vec<u8>, RpcError> {
    let unreadable = |_| {
        RpcError::new(
            ErrorCode::Invalid,
            t!(
                "The file could not be read. Attach it again.",
                "Impossible de lire le fichier. Joignez-le à nouveau."
            ),
        )
    };
    let part = file.slice_with_f64_and_f64(from as f64, to as f64);
    let bytes = JsFuture::from(part.map_err(unreadable)?.array_buffer()).await;
    Ok(js_sys::Uint8Array::new(&bytes.map_err(unreadable)?).to_vec())
}

/// For a request without a body.
pub async fn nothing(_: u64, _: u64) -> Result<Vec<u8>, RpcError> {
    Ok(Vec::new())
}

pub fn too_large() -> RpcError {
    http::failure(413, "", Purpose::Other)
}

pub fn too_many() -> RpcError {
    RpcError::new(
        ErrorCode::Conflict,
        t!(
            "Too many files are on their way. Try again in a moment.",
            "Trop de fichiers sont en cours d’envoi. Réessayez dans un instant."
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_type_is_said_only_when_it_is_known() {
        assert_eq!(
            head("GET", "/é").unwrap(),
            r#"{"method":"GET","path":"/é"}"#
        );
        assert_eq!(
            write_head("POST", "/a", Some("application/pdf")).unwrap(),
            r#"{"method":"POST","path":"/a","content_type":"application/pdf"}"#
        );
    }
}

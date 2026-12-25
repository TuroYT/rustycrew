//! The requests of a link that carries them inside its own session, and not over HTTP: what is
//! asked, and the reading of a whole answer.

use super::http::{self, Purpose};
use rustycrew_proto::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, BlobPropertyBag};

#[derive(Serialize)]
struct RequestHead<'a> {
    method: &'a str,
    path: &'a str,
}

/// The first part of a request.
pub fn head(method: &str, path: &str) -> Result<String, RpcError> {
    serde_json::to_string(&RequestHead { method, path })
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
            "The file could not be read. Attach it again.",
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
        "Too many files are on their way. Try again in a moment.",
    )
}

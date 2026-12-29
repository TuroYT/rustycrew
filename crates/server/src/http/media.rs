//! `GET /api/threads/{id}/media?path=…`: a picture, video or sound of the thread's workspace,
//! whole or one range of it, read as it is sent.
//!
//! The page asks with its cookie, so no address holds a secret. Only files that their first
//! bytes prove to be media are served, never a page or an SVG, and the answer is sandboxed.

use super::{Failure, Paired, READ_ONLY, Web, attachments};
use crate::{
    api::{files, workspace},
    util::internal,
};
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use rustycrew_proto::{Access, ErrorCode, ThreadId};
use serde::Deserialize;
use std::io::SeekFrom;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

#[derive(Deserialize)]
pub(super) struct Asked {
    path: String,
    /// `1` to save the file instead of showing it.
    download: Option<String>,
}

pub(super) async fn media(
    State(web): State<Web>,
    Paired(device): Paired,
    Path(id): Path<String>,
    Query(asked): Query<Asked>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    // Like `FileRead`: a device that only watches does not see files.
    if device.access == Access::ReadOnly {
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            ErrorCode::Forbidden,
            READ_ONLY,
        ));
    }
    let located = workspace::locate(&web.app, &ThreadId::new(id)).await?;
    let (root, path) = (located.root, asked.path.clone());
    let (file, info) = tokio::task::spawn_blocking(move || files::open_media(&root, &path))
        .await
        .map_err(internal)??;
    let Some(mime) = info.mime else {
        return Err(Failure::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ErrorCode::Invalid,
            "This file is not a picture, a video or a sound.",
        ));
    };

    let size = info.size;
    let range = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    let (status, from, length) = match wanted(range, size) {
        Wanted::Whole => (StatusCode::OK, 0, size),
        Wanted::Part(from, to) => (StatusCode::PARTIAL_CONTENT, from, to - from + 1),
        Wanted::Nothing => {
            let range = [(header::CONTENT_RANGE, format!("bytes */{size}"))];
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, range).into_response());
        }
    };
    let mut file = tokio::fs::File::from_std(file);
    file.seek(SeekFrom::Start(from)).await.map_err(internal)?;
    let body: Body = attachments::contents(file.take(length));

    let name = asked.path.rsplit(['/', '\\']).next().unwrap_or_default();
    let kind = match asked.download.as_deref() {
        Some("1") => "attachment",
        _ => "inline",
    };
    let fixed = [
        (header::CONTENT_TYPE, mime),
        (header::CONTENT_LENGTH, length.to_string()),
        (header::CONTENT_DISPOSITION, disposition(kind, name)),
        (header::ACCEPT_RANGES, "bytes".to_owned()),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox; frame-ancestors 'none'".to_owned(),
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        (header::CACHE_CONTROL, "private, no-cache".to_owned()),
    ];
    let mut response = (status, fixed, body).into_response();
    if status == StatusCode::PARTIAL_CONTENT {
        let part = format!("bytes {from}-{}/{size}", from + length - 1);
        let part = HeaderValue::from_str(&part).map_err(internal)?;
        response.headers_mut().insert(header::CONTENT_RANGE, part);
    }
    Ok(response)
}

fn disposition(kind: &str, name: &str) -> String {
    let name: String = name
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => char::from(b).into(),
            b => format!("%{b:02X}"),
        })
        .collect();
    format!("{kind}; filename*=UTF-8''{name}")
}

#[derive(Debug, PartialEq, Eq)]
enum Wanted {
    Whole,
    /// The first and the last byte.
    Part(u64, u64),
    /// Nothing of the file is in the range.
    Nothing,
}

/// Reads a `Range` header. What is not one range of bytes is ignored, as HTTP allows.
fn wanted(range: Option<&str>, size: u64) -> Wanted {
    let Some((from, to)) = range
        .and_then(|range| range.strip_prefix("bytes="))
        .and_then(|range| range.trim().split_once('-'))
    else {
        return Wanted::Whole;
    };
    let number = |text: &str| {
        text.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| text.parse())
    };
    let last = size.saturating_sub(1);
    let part = match (from.is_empty(), to.is_empty()) {
        // The last `to` bytes.
        (true, false) => match number(to) {
            Some(Ok(0)) => return Wanted::Nothing,
            Some(Ok(length)) => (size.saturating_sub(length), last),
            _ => return Wanted::Whole,
        },
        (false, true) => match number(from) {
            Some(Ok(from)) => (from, last),
            _ => return Wanted::Whole,
        },
        (false, false) => match (number(from), number(to)) {
            (Some(Ok(from)), Some(Ok(to))) if from <= to => (from, to.min(last)),
            _ => return Wanted::Whole,
        },
        (true, true) => return Wanted::Whole,
    };
    if part.0 >= size {
        Wanted::Nothing
    } else {
        Wanted::Part(part.0, part.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_stay_inside_the_file() {
        let of = |range| wanted(Some(range), 10);
        assert_eq!(of("bytes=0-"), Wanted::Part(0, 9));
        assert_eq!(of("bytes=0-0"), Wanted::Part(0, 0));
        assert_eq!(of("bytes=9-9"), Wanted::Part(9, 9));
        assert_eq!(of("bytes=2-99"), Wanted::Part(2, 9));
        assert_eq!(of("bytes=-3"), Wanted::Part(7, 9));
        assert_eq!(of("bytes=-99"), Wanted::Part(0, 9));
        assert_eq!(of("bytes=10-"), Wanted::Nothing);
        assert_eq!(of("bytes=10-20"), Wanted::Nothing);
        assert_eq!(of("bytes=-0"), Wanted::Nothing);
        for ignored in [
            "bytes=5-2",
            "bytes=0-1,4-5",
            "bytes=-",
            "bytes=a-",
            "bytes=+1-",
            "bytes=99999999999999999999-",
            "items=0-1",
            "",
        ] {
            assert_eq!(of(ignored), Wanted::Whole, "{ignored}");
        }
        assert_eq!(wanted(None, 10), Wanted::Whole);
        assert_eq!(wanted(Some("bytes=0-"), 0), Wanted::Nothing);
        assert_eq!(wanted(Some("bytes=-5"), 0), Wanted::Nothing);
        assert_eq!(wanted(None, 0), Wanted::Whole);
    }
}

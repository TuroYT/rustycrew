//! Uploads and downloads of message attachments.

use super::{Failure, Paired, SANDBOX, Web};
use crate::util::{first_chars, internal, new_id, now};
use axum::{
    Json,
    body::{Body, BodyDataStream},
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream};
use rustycrew_platform::files;
use rustycrew_proto::{Access, Attachment, AttachmentId, ErrorCode, MAX_ATTACHMENT_BYTES};
use serde::Deserialize;
use std::{path::PathBuf, time::Duration};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt, BufWriter},
};

const MAX_NAME: usize = 200;
/// Longest silence in the middle of an upload.
const STALL: Duration = Duration::from_secs(60);
/// How long the rest of a refused upload is waited for.
const REFUSED: Duration = Duration::from_secs(5);
/// Bytes of a download read at once.
const PIECE: usize = 64 * 1024;
/// Enough for every signature in [`image_type`].
const SIGNATURE: usize = 12;

#[derive(Deserialize)]
pub(super) struct Upload {
    #[serde(default)]
    name: String,
}

pub(super) async fn upload(
    State(web): State<Web>,
    Paired(device): Paired,
    Query(query): Query<Upload>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Attachment>, Failure> {
    if device.access == Access::ReadOnly {
        return Err(Failure::read_only());
    }
    let announced = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok());
    if announced.is_some_and(|size| size > MAX_ATTACHMENT_BYTES as u64) {
        return Err(too_large(body.into_data_stream()).await);
    }

    let id = AttachmentId::new(new_id("att"));
    let path = web.app.config.attachment(&id);
    let partial = Partial(path.with_extension("part"));
    let (size, start) = receive(body, &partial.0).await?;
    let attachment = Attachment {
        id,
        name: clean_name(&query.name),
        mime: mime(&start, &headers),
        size,
    };
    let (from, to) = (partial.0.clone(), path.clone());
    tokio::task::spawn_blocking(move || files::replace(&from, &to))
        .await
        .map_err(internal)?
        .map_err(internal)?;
    if let Err(error) = web.app.store.attachment_add(&attachment, now()).await {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(internal(error).into());
    }
    Ok(Json(attachment))
}

/// Removes an unfinished upload, also when the client leaves and the request is dropped.
struct Partial(PathBuf);

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Writes the body to `path`. Returns its size and first bytes.
async fn receive(body: Body, path: &std::path::Path) -> Result<(u64, Vec<u8>), Failure> {
    let mut file = BufWriter::new(File::create(path).await.map_err(internal)?);
    let mut chunks = body.into_data_stream();
    let mut size = 0;
    let mut start = Vec::with_capacity(SIGNATURE);
    loop {
        let chunk = tokio::time::timeout(STALL, chunks.next())
            .await
            .map_err(|_| interrupted())?;
        let Some(chunk) = chunk else { break };
        let chunk = chunk.map_err(|_| interrupted())?;
        size += chunk.len();
        if size > MAX_ATTACHMENT_BYTES {
            return Err(too_large(chunks).await);
        }
        let missing = SIGNATURE - start.len();
        start.extend_from_slice(&chunk[..chunk.len().min(missing)]);
        file.write_all(&chunk).await.map_err(internal)?;
    }
    if size == 0 {
        return Err(Failure::invalid("This file is empty."));
    }
    file.flush().await.map_err(internal)?;
    Ok((size as u64, start))
}

/// Takes in what is still coming first: a connection closed in the middle of an upload
/// loses the answer, always so on Windows.
async fn too_large(mut rest: BodyDataStream) -> Failure {
    let sent = async { while let Some(Ok(_)) = rest.next().await {} };
    let _ = tokio::time::timeout(REFUSED, sent).await;
    Failure::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        ErrorCode::Invalid,
        format!(
            "Files can be up to {} MB.",
            MAX_ATTACHMENT_BYTES / (1024 * 1024)
        ),
    )
}

fn interrupted() -> Failure {
    Failure::new(
        StatusCode::REQUEST_TIMEOUT,
        ErrorCode::Invalid,
        "The upload was interrupted.",
    )
}

pub(super) async fn download(
    State(web): State<Web>,
    _device: Paired,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let missing = || {
        Failure::new(
            StatusCode::NOT_FOUND,
            ErrorCode::NotFound,
            "This file no longer exists.",
        )
    };
    // Only ids the store knows become a path, so `id` cannot point elsewhere.
    let known = web
        .app
        .store
        .attachments(&[AttachmentId::new(id)])
        .await
        .map_err(internal)?;
    let attachment = known.into_iter().next().ok_or_else(missing)?;
    let path = web.app.config.attachment(&attachment.id);
    let file = File::open(path).await.map_err(|_| missing())?;
    let size = file.metadata().await.map_err(internal)?.len();

    let mime = if attachment.is_image() {
        &attachment.mime
    } else {
        "application/octet-stream"
    };
    let headers = [
        (header::CONTENT_LENGTH, HeaderValue::from(size)),
        (
            header::CONTENT_TYPE,
            HeaderValue::from_str(mime).map_err(internal)?,
        ),
        (
            header::CONTENT_DISPOSITION,
            HeaderValue::from_str(&disposition(&attachment)).map_err(internal)?,
        ),
        (
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(SANDBOX),
        ),
        (
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=31536000, immutable"),
        ),
    ];
    Ok((headers, contents(file)).into_response())
}

/// Read as it is sent: many downloads that wait must not hold their files in memory.
pub(super) fn contents(file: impl AsyncReadExt + Unpin + Send + 'static) -> Body {
    Body::from_stream(stream::try_unfold(file, async |mut file| {
        let mut bytes = Vec::with_capacity(PIECE);
        let read = file.read_buf(&mut bytes).await?;
        std::io::Result::Ok((read > 0).then_some((bytes, file)))
    }))
}

fn disposition(attachment: &Attachment) -> String {
    let kind = if attachment.is_image() {
        "inline"
    } else {
        "attachment"
    };
    content_disposition(kind, &attachment.name)
}

/// A `Content-Disposition` value that carries any file name, percent-encoded.
pub(super) fn content_disposition(kind: &str, name: &str) -> String {
    let name: String = name
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => char::from(b).into(),
            b => format!("%{b:02X}"),
        })
        .collect();
    format!("{kind}; filename*=UTF-8''{name}")
}

/// The last component of what the browser sent, safe to show and to save under.
fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let printable: String = last.chars().filter(|c| !c.is_control()).collect();
    match printable.trim() {
        "" | "." | ".." => "file".into(),
        name => shorten(name),
    }
}

/// Cuts a long name before its extension, which tells what the file is.
fn shorten(name: &str) -> String {
    if name.chars().count() <= MAX_NAME {
        return name.into();
    }
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| extension.chars().count() <= 16);
    match extension {
        Some(extension) => {
            let room = MAX_NAME - 1 - extension.chars().count();
            format!("{}.{extension}", first_chars(name, room))
        }
        None => first_chars(name, MAX_NAME).into(),
    }
}

/// Images are recognised by their content only. For other files the browser's word is
/// kept as a hint for the agent; they are never served under it.
fn mime(start: &[u8], headers: &HeaderMap) -> String {
    if let Some(image) = image_type(start) {
        return image.into();
    }
    let declared = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| is_mime(value) && !value.starts_with("image/"));
    declared.unwrap_or_else(|| "application/octet-stream".into())
}

fn image_type(start: &[u8]) -> Option<&'static str> {
    match start {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

fn is_mime(value: &str) -> bool {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b))
    };
    value.len() <= 100
        && value
            .split_once('/')
            .is_some_and(|(kind, subtype)| token(kind) && token(subtype))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, value.parse().unwrap());
        headers
    }

    #[test]
    fn images_are_recognised_by_content_only() {
        let none = HeaderMap::new();
        let png = b"\x89PNG\r\n\x1a\n....";
        assert_eq!(mime(png, &declared("text/html")), "image/png");
        assert_eq!(mime(&png[..7], &none), "application/octet-stream");
        assert_eq!(mime(b"\xff\xd8\xff\xe0", &none), "image/jpeg");
        assert_eq!(mime(b"GIF89a", &none), "image/gif");
        assert_eq!(mime(b"RIFF1234WEBP", &none), "image/webp");
        assert_eq!(mime(b"RIFF1234WAVE", &none), "application/octet-stream");
        assert_eq!(
            mime(b"<svg>", &declared("image/svg+xml")),
            "application/octet-stream"
        );
        assert_eq!(
            mime(b"<html>", &declared("image/png")),
            "application/octet-stream"
        );
        assert_eq!(
            mime(b"a", &declared("Text/Plain; charset=utf-8")),
            "text/plain"
        );
        assert_eq!(
            mime(b"a", &declared("nonsense")),
            "application/octet-stream"
        );
        assert_eq!(mime(b"", &none), "application/octet-stream");
    }

    #[test]
    fn names_are_reduced_to_a_file_name() {
        for (name, expected) in [
            ("a.txt", "a.txt"),
            ("../../etc/passwd", "passwd"),
            ("C:\\x\\é.png", "é.png"),
            ("a\r\nb\0.txt", "ab.txt"),
            ("", "file"),
            ("..", "file"),
            ("dir/", "file"),
        ] {
            assert_eq!(clean_name(name), expected, "{name:?}");
        }
    }

    #[test]
    fn long_names_keep_their_extension() {
        let exact = "é".repeat(MAX_NAME);
        assert_eq!(clean_name(&exact), exact);
        let long = clean_name(&format!("{}.png", "é".repeat(MAX_NAME)));
        assert_eq!(long, format!("{}.png", "é".repeat(MAX_NAME - 4)));
        let no_extension = clean_name(&"é".repeat(MAX_NAME + 1));
        assert_eq!(no_extension, exact);
        let odd = clean_name(&format!("a.{}", "é".repeat(MAX_NAME)));
        assert_eq!(odd.chars().count(), MAX_NAME);
    }

    #[test]
    fn only_images_open_in_the_page() {
        let mut file = Attachment {
            id: "a".into(),
            name: "é \"x\".png".into(),
            mime: "image/png".into(),
            size: 1,
        };
        assert_eq!(
            disposition(&file),
            "inline; filename*=UTF-8''%C3%A9%20%22x%22.png"
        );
        file.mime = "text/html".into();
        assert!(disposition(&file).starts_with("attachment; "));
    }
}

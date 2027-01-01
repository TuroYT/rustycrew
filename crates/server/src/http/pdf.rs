//! `GET /api/threads/{id}/pdf?path=…&page=…&width=…`: a page of a PDF of the thread's
//! workspace as a picture. Without `page`, the file itself, to save.

use super::{Failure, Paired, READ_ONLY, SANDBOX, Web, attachments};
use crate::{api::workspace, pdf, util::internal};
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use rustycrew_proto::{Access, ErrorCode, ThreadId};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Asked {
    path: String,
    /// Counted from 1.
    page: Option<u32>,
    #[serde(default)]
    width: u32,
}

pub(super) async fn pdf(
    State(web): State<Web>,
    Paired(device): Paired,
    Path(id): Path<String>,
    Query(asked): Query<Asked>,
) -> Result<Response, Failure> {
    if device.access == Access::ReadOnly {
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            ErrorCode::Forbidden,
            READ_ONLY,
        ));
    }
    let root = workspace::locate(&web.app, &ThreadId::new(id)).await?.root;
    let path = asked.path.clone();
    let (kind, length, body) = match asked.page {
        Some(page) => {
            let png = pdf::apart(move || pdf::draw(pdf::read(&root, &path)?.0, page, asked.width));
            let png = png.await?;
            ("image/png", png.len() as u64, Body::from(png))
        }
        None => {
            let (file, size, _) = tokio::task::spawn_blocking(move || pdf::open(&root, &path))
                .await
                .map_err(internal)??;
            let file = tokio::io::AsyncReadExt::take(tokio::fs::File::from_std(file), size);
            (
                "application/octet-stream",
                size,
                attachments::contents(file),
            )
        }
    };
    let name = asked.path.rsplit(['/', '\\']).next().unwrap_or_default();
    let disposition = match asked.page {
        Some(_) => "inline".to_owned(),
        None => attachments::content_disposition("attachment", name),
    };
    let headers = [
        (header::CONTENT_TYPE, kind.to_owned()),
        (header::CONTENT_LENGTH, length.to_string()),
        (header::CONTENT_DISPOSITION, disposition),
        (header::CONTENT_SECURITY_POLICY, SANDBOX.to_owned()),
        (header::CACHE_CONTROL, "private, no-cache".to_owned()),
    ];
    Ok((headers, body).into_response())
}

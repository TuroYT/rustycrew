//! `GET /api/projects/{id}/icon`: the favicon of a project, found in the usual places of its
//! folder.
//!
//! An SVG can carry script, so the answer is never trusted as a page: it is typed from its
//! content, `nosniff`, and sandboxed by a policy that allows nothing. Only fixed names are
//! tried, links must stay inside the folder, and a file over [`MAX_BYTES`] is skipped.

use super::{Failure, Web, authenticate};
use crate::{
    api::{files, paths},
    util::internal,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use rustycrew_proto::{ErrorCode, ProjectId};
use std::{io::Read, path::Path as FsPath};

/// An icon is small; anything larger is a picture that is not one.
const MAX_BYTES: u64 = 256 * 1024;
/// Where each file of [`NAMES`] is looked for, in this order.
const FOLDERS: &[&str] = &[
    "",
    "public",
    "static",
    "assets",
    "app",
    "src/app",
    "src/assets",
    "web/public",
    "client/public",
    "frontend/public",
    "src/main/resources",
];
const NAMES: &[&str] = &[
    "favicon.svg",
    "favicon.ico",
    "favicon.png",
    "icon.svg",
    "icon.png",
    "logo.svg",
    "logo.png",
    "apple-touch-icon.png",
];

pub(super) async fn project_icon(
    State(web): State<Web>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    authenticate(&web.app, &Method::GET, &headers).await?;
    let missing = || {
        Failure::new(
            StatusCode::NOT_FOUND,
            ErrorCode::NotFound,
            "This project has no icon.",
        )
    };
    let project = web
        .app
        .store
        .project(&ProjectId::new(id))
        .await
        .map_err(internal)?
        .ok_or_else(missing)?;
    let found = tokio::task::spawn_blocking(move || {
        let root = paths::canonical(FsPath::new(&project.path)).ok()?;
        find(&root)
    })
    .await
    .map_err(internal)?
    .ok_or_else(missing)?;
    let response_headers = [
        (header::CONTENT_TYPE, HeaderValue::from_static(found.mime)),
        (
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; sandbox; frame-ancestors 'none'"),
        ),
        (
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=300"),
        ),
    ];
    Ok((response_headers, found.bytes).into_response())
}

struct Icon {
    mime: &'static str,
    bytes: Vec<u8>,
}

/// The first usable icon below `root`, which must be canonical.
fn find(root: &FsPath) -> Option<Icon> {
    FOLDERS
        .iter()
        .flat_map(|folder| NAMES.iter().map(move |name| (folder, name)))
        .find_map(|(folder, name)| {
            let relative = match folder.is_empty() {
                true => (*name).to_owned(),
                false => format!("{folder}/{name}"),
            };
            read(root, &relative, name)
        })
}

fn read(root: &FsPath, relative: &str, name: &str) -> Option<Icon> {
    // Resolves every link on the way and refuses those that leave the folder.
    let located = files::locate(root, relative).ok()?;
    let real = located.existing()?;
    let meta = std::fs::metadata(real).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(real)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let mime = typed(name, &bytes).filter(|_| bytes.len() as u64 <= MAX_BYTES)?;
    Some(Icon { mime, bytes })
}

/// The type the content proves for a file of this name. A name that lies gets nothing.
fn typed(name: &str, bytes: &[u8]) -> Option<&'static str> {
    let extension = name.rsplit_once('.')?.1;
    match extension {
        "svg" if looks_like_svg(bytes) => Some("image/svg+xml"),
        "png" if bytes.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']) => {
            Some("image/png")
        }
        "ico" if bytes.starts_with(&[0, 0, 1, 0]) => Some("image/x-icon"),
        _ => None,
    }
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.starts_with('<') && head.contains("<svg")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_platform::testing::{link_file, link_folder};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";
    const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";

    fn put(root: &FsPath, name: &str, bytes: &[u8]) {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn root() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = rustycrew_platform::path::canonicalize(dir.path())
            .unwrap()
            .join("project");
        std::fs::create_dir(&root).unwrap();
        (dir, root)
    }

    #[test]
    fn the_first_name_in_the_first_folder_wins() {
        let (_dir, root) = root();
        assert!(find(&root).is_none());
        put(&root, "public/favicon.ico", &[0, 0, 1, 0, 9]);
        assert_eq!(find(&root).unwrap().mime, "image/x-icon");
        put(&root, "public/favicon.svg", SVG.as_bytes());
        assert_eq!(find(&root).unwrap().mime, "image/svg+xml");
        put(&root, "logo.png", PNG);
        assert_eq!(
            find(&root).unwrap().mime,
            "image/png",
            "the root comes first"
        );
    }

    #[test]
    fn a_name_that_lies_about_its_content_is_not_served() {
        let (_dir, root) = root();
        put(
            &root,
            "favicon.svg",
            b"<html><script>alert(1)</script></html>",
        );
        put(&root, "favicon.png", b"<svg onload=alert(1)>");
        put(&root, "favicon.ico", b"MZ\x90\x00");
        assert!(find(&root).is_none());
        put(
            &root,
            "icon.svg",
            b"\xef\xbb\xbf  <?xml version=\"1.0\"?><svg/>",
        );
        assert_eq!(find(&root).unwrap().mime, "image/svg+xml");
    }

    #[test]
    fn size_is_bounded_at_the_limit() {
        let (_dir, root) = root();
        let fill = |size: u64| {
            let mut bytes = PNG.to_vec();
            bytes.resize(usize::try_from(size).unwrap(), 0);
            bytes
        };
        put(&root, "favicon.png", &fill(MAX_BYTES + 1));
        assert!(find(&root).is_none());
        put(&root, "favicon.png", &fill(MAX_BYTES));
        assert_eq!(find(&root).unwrap().bytes.len() as u64, MAX_BYTES);
        put(&root, "favicon.png", b"");
        assert!(find(&root).is_none(), "an empty file is no icon");
    }

    #[test]
    fn links_out_of_the_folder_are_refused_and_links_inside_are_followed() {
        let (dir, root) = root();
        let outside = dir.path().join("secret.png");
        std::fs::write(&outside, PNG).unwrap();
        let can_link = link_file(&outside, root.join("favicon.png"));
        assert!(find(&root).is_none());
        put(&root, "brand/mark.png", PNG);
        if can_link {
            assert!(link_file(
                root.join("brand/mark.png"),
                root.join("icon.png")
            ));
            assert_eq!(find(&root).unwrap().mime, "image/png");
            std::fs::remove_file(root.join("icon.png")).unwrap();
            std::fs::remove_file(root.join("favicon.png")).unwrap();
        }
        // A folder that links out hides what is below it too.
        std::fs::create_dir(dir.path().join("elsewhere")).unwrap();
        std::fs::write(dir.path().join("elsewhere/favicon.png"), PNG).unwrap();
        link_folder(&dir.path().join("elsewhere"), &root.join("public"));
        assert!(find(&root).is_none());
    }
}

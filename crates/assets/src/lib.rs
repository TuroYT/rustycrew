//! The web client, embedded in release builds and read from disk in debug ones, and the
//! headers it needs. For every program that serves it.

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};
#[cfg(any(embed_web, test))]
use {flate2::read::GzDecoder, std::io::Read};

/// Bytes to send, and how they are encoded.
type Encoded = (Bytes, Option<&'static str>);

/// A file of the web client.
enum Stored {
    Plain(Bytes),
    /// Release builds keep nothing else of the files that shrink.
    #[cfg(any(embed_web, test))]
    Packed {
        br: &'static [u8],
        gzip: &'static [u8],
    },
}

impl Stored {
    /// For a browser that takes these encodings.
    #[cfg_attr(not(any(embed_web, test)), expect(unused_variables))]
    fn encoded(self, request: &HeaderMap) -> Encoded {
        match self {
            Self::Plain(bytes) => (bytes, None),
            #[cfg(any(embed_web, test))]
            Self::Packed { br, .. } if accepts(request, "br") => (br.into(), Some("br")),
            #[cfg(any(embed_web, test))]
            Self::Packed { gzip, .. } if accepts(request, "gzip") => (gzip.into(), Some("gzip")),
            #[cfg(any(embed_web, test))]
            Self::Packed { gzip, .. } => (unpack(gzip), None),
        }
    }
}

/// Every browser takes one of the encodings: this is for scripts.
#[cfg(any(embed_web, test))]
fn unpack(gzip: &[u8]) -> Bytes {
    let mut bytes = Vec::new();
    match GzDecoder::new(gzip).read_to_end(&mut bytes) {
        Ok(_) => bytes.into(),
        // Our own build made it.
        Err(error) => unreachable!("a file of the web client is damaged: {error}"),
    }
}

/// Whether `Accept-Encoding` names this encoding, and not with `q=0`, which refuses it.
#[cfg(any(embed_web, test))]
fn accepts(request: &HeaderMap, encoding: &str) -> bool {
    request
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|value| {
            let (name, weight) = value.split_once(';').unwrap_or((value, ""));
            let weight = weight.trim().strip_prefix("q=").map(str::parse::<f32>);
            name.trim().eq_ignore_ascii_case(encoding) && weight != Some(Ok(0.0))
        })
}

#[cfg(embed_web)]
mod embedded {
    use super::Stored;

    include!(concat!(env!("OUT_DIR"), "/web.rs"));
}

#[derive(Clone, Debug)]
pub enum Assets {
    #[cfg(embed_web)]
    Embedded,
    Folder(PathBuf),
}

impl Default for Assets {
    fn default() -> Self {
        #[cfg(embed_web)]
        return Self::Embedded;
        #[cfg(not(embed_web))]
        Self::Folder(concat!(env!("CARGO_MANIFEST_DIR"), "/../web/dist").into())
    }
}

impl Assets {
    /// Whether there is a web client to serve.
    pub async fn is_built(&self) -> bool {
        self.read("index.html").await.is_some()
    }

    /// `path` is the URL's, percent-encoded and with its leading slash. `head` is HTML to add
    /// to the head of the page, for what the client must know of the program that serves it.
    pub async fn serve(&self, path: &str, request: &HeaderMap, head: &str) -> Response {
        let name = path.trim_start_matches('/');
        if !name.is_empty()
            && name != "index.html"
            && let Some(found) = self.read(name).await
        {
            return file(name, found.encoded(request), request);
        }
        // The client owns every other address, except those that look like a missing file.
        let last = name.rsplit('/').next().unwrap_or_default();
        if last.contains('.') && name != "index.html" {
            return StatusCode::NOT_FOUND.into_response();
        }
        match self.read("index.html").await {
            Some(html) => page(StatusCode::OK, with_head(html.encoded(request).0, head)),
            None => page(StatusCode::SERVICE_UNAVAILABLE, NOT_BUILT.into()),
        }
    }

    /// Files of a folder are compressed on the way out, by the layer around the routes.
    async fn read(&self, name: &str) -> Option<Stored> {
        match self {
            #[cfg(embed_web)]
            Self::Embedded => embedded::FILES
                .iter()
                .find(|(file, _)| *file == name)
                .map(|(_, stored)| stored()),
            Self::Folder(folder) => {
                let relative = Path::new(name);
                let inside = relative
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)));
                if !inside {
                    return None;
                }
                tokio::fs::read(folder.join(relative))
                    .await
                    .ok()
                    .map(|bytes| Stored::Plain(bytes.into()))
            }
        }
    }
}

fn with_head(html: Bytes, head: &str) -> Bytes {
    const END: &[u8] = b"</head>";
    let end = html.windows(END.len()).position(|part| part == END);
    match end.filter(|_| !head.is_empty()) {
        Some(end) => [&html[..end], head.as_bytes(), &html[end..]]
            .concat()
            .into(),
        None => html,
    }
}

const NOT_BUILT: &str = include_str!("not_built.html");

fn page(status: StatusCode, html: Bytes) -> Response {
    let policy = content_security_policy(&String::from_utf8_lossy(&html));
    let mut response = (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        html,
    )
        .into_response();
    if let Ok(policy) = HeaderValue::from_str(&policy) {
        response
            .headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    response
}

fn file(name: &str, (bytes, encoding): Encoded, request: &HeaderMap) -> Response {
    let hashed = has_content_hash(name);
    let cache = if hashed {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    // Weak, because compression changes the bytes on the wire.
    let tag = if hashed {
        format!("W/\"{name}\"")
    } else {
        format!("W/\"{}\"", URL_SAFE_NO_PAD.encode(Sha256::digest(&bytes)))
    };
    let known = request
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|value| value.trim() == tag);
    let (status, body) = if known {
        (StatusCode::NOT_MODIFIED, Body::empty())
    } else {
        (StatusCode::OK, Body::from(bytes))
    };
    let headers = [
        (header::CONTENT_TYPE, content_type(name).to_owned()),
        (header::CACHE_CONTROL, cache.to_owned()),
        (header::ETAG, tag),
        (header::VARY, "accept-encoding".to_owned()),
    ];
    let mut response = (status, headers, body).into_response();
    if let Some(encoding) = encoding {
        let encoding = HeaderValue::from_static(encoding);
        response
            .headers_mut()
            .insert(header::CONTENT_ENCODING, encoding);
    }
    response
}

/// Trunk names files `client-0123456789abcdef.js`, or `…_bg.wasm`.
fn has_content_hash(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or_default();
    let stem = file.split('.').next().unwrap_or_default();
    let stem = stem.strip_suffix("_bg").unwrap_or(stem);
    stem.rsplit_once('-')
        .is_some_and(|(_, hash)| hash.len() >= 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn content_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    match extension.to_ascii_lowercase().as_str() {
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "woff2" => "font/woff2",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "webp" => "image/webp",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Lets the page run its own inline scripts and WebAssembly, and nothing else.
fn content_security_policy(html: &str) -> String {
    let hashes: String = inline_scripts(html)
        .map(|script| format!(" 'sha256-{}'", STANDARD.encode(Sha256::digest(script))))
        .collect();
    // Styles are set through `style` attributes, which only 'unsafe-inline' allows.
    format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'{hashes}; \
         style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; font-src 'self'; \
         connect-src 'self'; manifest-src 'self'; worker-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    )
}

/// The exact text of each `<script>` without `src`, as browsers hash it.
fn inline_scripts(html: &str) -> impl Iterator<Item = &str> {
    // Same length as `html`, so its offsets are valid there.
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let tag = at + lower[at..].find("<script")? + "<script".len();
            let start = tag + lower[tag..].find('>')? + 1;
            let end = start + lower[start..].find("</script")?;
            at = end;
            let is_script = lower[tag..].starts_with([' ', '>', '\n', '\t', '\r']);
            if is_script && !has_src(&lower[tag..start - 1]) {
                return Some(&html[start..end]);
            }
        }
    })
}

fn has_src(attributes: &str) -> bool {
    attributes
        .split_ascii_whitespace()
        .any(|attribute| attribute == "src" || attribute.starts_with("src="))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use std::io::Write;

    async fn body(response: Response) -> Vec<u8> {
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec()
    }

    fn value<'a>(response: &'a Response, name: &str) -> &'a str {
        response.headers()[name].to_str().unwrap()
    }

    fn built() -> (tempfile::TempDir, Assets) {
        let dir = tempfile::tempdir().unwrap();
        let dist = dir.path().join("dist");
        std::fs::create_dir_all(dist.join("fonts")).unwrap();
        for (name, content) in [
            ("dist/index.html", "<script type=\"module\">go()</script>"),
            ("dist/web-0123456789abcdef_bg.wasm", "wasm"),
            ("dist/fonts/a.woff2", "font"),
            ("secret.txt", "secret"),
        ] {
            std::fs::write(dir.path().join(name), content).unwrap();
        }
        (dir, Assets::Folder(dist))
    }

    #[tokio::test]
    async fn files_are_served_with_their_type_and_cache_rule() {
        let (_dir, assets) = built();
        let none = HeaderMap::new();
        let wasm = assets
            .serve("/web-0123456789abcdef_bg.wasm", &none, "")
            .await;
        assert_eq!(value(&wasm, "content-type"), "application/wasm");
        assert!(value(&wasm, "cache-control").contains("immutable"));
        assert_eq!(body(wasm).await, b"wasm");

        let font = assets.serve("/fonts/a.woff2", &none, "").await;
        assert_eq!(value(&font, "cache-control"), "no-cache");
        let mut known = HeaderMap::new();
        let tags = format!("\"other\", {}", value(&font, "etag"));
        known.insert(header::IF_NONE_MATCH, tags.parse().unwrap());
        let again = assets.serve("/fonts/a.woff2", &known, "").await;
        assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
        assert!(body(again).await.is_empty());
    }

    #[test]
    fn packed_files_come_as_the_browser_takes_them() {
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        zip.write_all("é wasm".as_bytes()).unwrap();
        let gzip: &[u8] = zip.finish().unwrap().leak();
        let ask = |accept: Option<&str>| {
            let mut request = HeaderMap::new();
            if let Some(accept) = accept {
                request.insert(header::ACCEPT_ENCODING, accept.parse().unwrap());
            }
            let packed = Stored::Packed { br: b"br", gzip };
            packed.encoded(&request)
        };
        assert_eq!(ask(Some("gzip, deflate, br, zstd")).1, Some("br"));
        assert_eq!(ask(Some("BR;q=0.5")), ("br".into(), Some("br")));
        // Browsers do not take brotli over plain HTTP from another machine.
        assert_eq!(ask(Some("gzip, deflate")).1, Some("gzip"));
        assert_eq!(ask(Some("br; q=0, gzip")).1, Some("gzip"));
        assert_eq!(ask(Some("br;q=0.0")), ("é wasm".into(), None));
        assert_eq!(ask(Some("")), ("é wasm".into(), None));
        assert_eq!(ask(None), ("é wasm".into(), None));
        // The name of another one inside.
        assert_eq!(ask(Some("brotli, x-gzip")).1, None);
    }

    #[tokio::test]
    async fn unknown_addresses_get_the_page_and_missing_files_do_not() {
        let (_dir, assets) = built();
        let none = HeaderMap::new();
        for path in ["/", "/index.html", "/thread/thr_1", "/fonts"] {
            let page = assets.serve(path, &none, "").await;
            assert_eq!(page.status(), StatusCode::OK, "{path}");
            assert_eq!(value(&page, "cache-control"), "no-cache");
            let policy = value(&page, "content-security-policy");
            let hash = STANDARD.encode(Sha256::digest("go()"));
            assert!(policy.contains(&format!("'wasm-unsafe-eval' 'sha256-{hash}'")));
        }
        for path in ["/missing.js", "/../secret.txt", "/fonts/../../secret.txt"] {
            let response = assets.serve(path, &none, "").await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }

    #[test]
    fn the_head_gets_what_the_client_must_know() {
        let page = Bytes::from("<head><title>é</title></head><body></body>");
        let added = with_head(page.clone(), "<meta>");
        assert_eq!(added, "<head><title>é</title><meta></head><body></body>");
        assert_eq!(with_head(page.clone(), ""), page);
        assert_eq!(with_head("no head".into(), "<meta>"), "no head");
        assert_eq!(with_head(Bytes::new(), "<meta>"), "");
    }

    #[tokio::test]
    async fn a_client_that_was_not_built_is_explained() {
        let assets = Assets::Folder("/nonexistent".into());
        let page = assets.serve("/", &HeaderMap::new(), "").await;
        assert_eq!(page.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            String::from_utf8(body(page).await)
                .unwrap()
                .contains("trunk build")
        );
    }

    #[test]
    fn only_inline_scripts_are_hashed_and_byte_for_byte() {
        let html = "<SCRIPT>\n é \n</SCRIPT><script src=\"a.js\"></script><script\ntype=module data-src=x>b</script >\
                    <scripture>no</scripture><script></script><script>unclosed";
        let scripts: Vec<_> = inline_scripts(html).collect();
        assert_eq!(scripts, ["\n é \n", "b", ""]);
        assert_eq!(inline_scripts("").count(), 0);
        assert_eq!(inline_scripts("<script").count(), 0);
    }

    #[test]
    fn content_hashes_are_recognised() {
        for (name, hashed) in [
            ("rustycrew-web-0123456789abcdef.js", true),
            ("rustycrew-web-0123456789abcdef_bg.wasm", true),
            ("a/tokens-0123456789abcdef.css", true),
            ("fonts/commit-mono-latin-400-normal.woff2", false),
            ("base-0123456789abcde.css", false),
            ("0123456789abcdef.js", false),
            ("", false),
        ] {
            assert_eq!(has_content_hash(name), hashed, "{name}");
        }
    }
}

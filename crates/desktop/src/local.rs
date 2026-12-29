//! The pages shown while there is no server to show: starting, and could not start.

use base64::{Engine, engine::general_purpose::STANDARD};
use rustycrew_i18n::t;
use rustycrew_proto::PRODUCT;
use std::{borrow::Cow, path::Path};
use wry::http::{Response, header};

pub const SCHEME: &str = "rustycrew";
/// WebView2 has no schemes of our own. wry answers this address itself instead, and nothing
/// is ever sent to it.
#[cfg(windows)]
const ORIGIN: &str = "http://rustycrew.localhost";
#[cfg(windows)]
pub const STARTING: &str = "http://rustycrew.localhost/starting";
#[cfg(windows)]
pub const FAILED: &str = "http://rustycrew.localhost/failed";
#[cfg(not(windows))]
const ORIGIN: &str = "rustycrew://localhost";
#[cfg(not(windows))]
pub const STARTING: &str = "rustycrew://localhost/starting";
#[cfg(not(windows))]
pub const FAILED: &str = "rustycrew://localhost/failed";

pub fn is_ours(url: &str) -> bool {
    crate::links::within(url, ORIGIN).is_some()
}

/// What went wrong, for the page at [`FAILED`].
#[derive(Clone, Debug, Default)]
pub struct Failure {
    pub reason: String,
}

pub fn serve(path: &str, failure: &Failure, logs: &Path) -> Response<Cow<'static, [u8]>> {
    let page = match path {
        "/failed" => failed(&failure.reason, logs),
        _ => starting(),
    };
    let mut response = Response::new(Cow::Owned(page.into_bytes()));
    let headers = response.headers_mut();
    let fixed = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; font-src data:",
        ),
    ];
    for (name, value) in fixed {
        headers.insert(name, header::HeaderValue::from_static(value));
    }
    response
}

fn starting() -> String {
    let title = t!(
        format!("Starting {PRODUCT}"),
        format!("Démarrage de {PRODUCT}")
    );
    page(
        &title,
        &format!(r#"<p class="late muted" role="status">{title}...</p>"#),
    )
}

fn failed(reason: &str, logs: &Path) -> String {
    let title = t!(
        format!("{PRODUCT} could not start"),
        format!("{PRODUCT} n’a pas pu démarrer")
    );
    let version = env!("CARGO_PKG_VERSION");
    let (reason, logs) = (escape(reason), escape(&logs.display().to_string()));
    let why = t!(
        "Its server did not start, or stopped. This is the reason:",
        "Son serveur n’a pas démarré, ou s’est arrêté. En voici la raison :"
    );
    let label = t!("Reason", "Raison");
    let retry = t!("Try again", "Réessayer");
    let copy = t!("Copy details", "Copier les détails");
    let open_logs = t!("Open logs", "Ouvrir les journaux");
    let quit = t!("Quit", "Quitter");
    let kept = t!(
        format!("Version {version}. Logs: {logs}"),
        format!("Version {version}. Journaux : {logs}")
    );
    // Words of the script, quoted as it writes them.
    let copied = serde_json::json!(t!("Copied", "Copié"));
    let not_copied = serde_json::json!(t!("Could not copy", "Copie impossible"));
    let again = serde_json::json!(copy);
    let body = format!(
        r#"<main>
<h1>{title}</h1>
<p>{why}</p>
<pre id="reason" tabindex="0" aria-label="{label}">{reason}</pre>
<div class="actions">
<button class="primary" data-send="retry" autofocus>{retry}</button>
<button data-copy>{copy}</button>
<button data-send="open_logs">{open_logs}</button>
<button data-send="close">{quit}</button>
</div>
<p class="muted">{kept}</p>
</main>
<script>
for (const button of document.querySelectorAll("[data-send]"))
  button.onclick = () => window.ipc.postMessage(JSON.stringify({{ type: button.dataset.send }}));
const copy = document.querySelector("[data-copy]");
copy.onclick = async () => {{
  const text = "{title} {version}\n" + document.getElementById("reason").textContent;
  try {{
    await navigator.clipboard.writeText(text);
    copy.textContent = {copied};
  }} catch {{
    getSelection().selectAllChildren(document.getElementById("reason"));
    copy.textContent = document.execCommand("copy") ? {copied} : {not_copied};
  }}
  setTimeout(() => (copy.textContent = {again}), 1500);
}};
</script>"#
    );
    page(&title, &body)
}

fn page(title: &str, body: &str) -> String {
    let (cut, text) = (STANDARD.encode(CUT), STANDARD.encode(TEXT));
    let lang = rustycrew_i18n::lang().tag();
    format!(
        r#"<!doctype html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<title>{title}</title>
<style>
@font-face {{ font-family: "RC Cut"; src: url("data:font/woff2;base64,{cut}"); }}
@font-face {{ font-family: "Atkinson Hyperlegible Next"; font-weight: 200 800; src: url("data:font/woff2;base64,{text}"); }}
{STYLE}</style>
</head>
<body>{body}</body>
</html>"#
    )
}

const STYLE: &str = include_str!("local.css");
/// The faces of the app, whose server is not there to give them.
const CUT: &[u8] = include_bytes!("../../web/public/fonts/rc-cut.woff2");
const TEXT: &[u8] = include_bytes!("../../web/public/fonts/atkinson-next.woff2");

fn escape(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            c => safe.push(c),
        }
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_text_and_never_markup() {
        let failure = Failure {
            reason: "cannot open <script>\"é\" & co".into(),
        };
        let response = serve("/failed", &failure, Path::new("/logs/<b>"));
        let page = String::from_utf8(response.into_body().into_owned()).unwrap();
        assert!(page.contains("cannot open &lt;script&gt;&quot;é&quot; &amp; co"));
        assert!(page.contains("/logs/&lt;b&gt;"));
    }

    #[test]
    fn our_pages_are_told_from_others() {
        assert!(is_ours(STARTING) && is_ours(FAILED));
        assert!(!is_ours(&format!("{ORIGIN}.example/")));
        assert!(!is_ours("http://localhost/starting"));
        assert!(!is_ours("http://127.0.0.1:4577/"));
    }
}

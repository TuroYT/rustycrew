//! Where an address may open. The window only ever shows RustyCrew.

use crate::local;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// In the window.
    Here,
    /// Among the downloads: a file of a conversation.
    Download,
    /// Among the downloads too: a file that the page made, which only the page can read.
    Made,
    /// In the user's browser, or their mail program.
    Outside,
    /// Files, scripts, and whatever other programs registered.
    Nowhere,
}

/// `site` is the origin of the server in the window, once there is one.
pub fn place(url: &str, site: Option<&str>) -> Place {
    if local::is_ours(url) || url == "about:blank" {
        return Place::Here;
    }
    let made = url.strip_prefix("blob:").zip(site);
    if made.is_some_and(|(url, site)| within(url, site).is_some()) {
        return Place::Made;
    }
    if let Some(path) = site.and_then(|site| within(url, site)) {
        // The answers of the server are not pages.
        // The media of a workspace, asked for to be saved.
        let saved = path.starts_with("/api/threads/") && path.ends_with("&download=1");
        return if path.starts_with("/api/attachments/") || saved {
            Place::Download
        } else if path.starts_with("/api/") {
            Place::Nowhere
        } else {
            Place::Here
        };
    }
    let scheme = url.split(':').next().unwrap_or_default();
    let known = ["http", "https", "mailto"]
        .iter()
        .any(|known| scheme.eq_ignore_ascii_case(known));
    if known {
        Place::Outside
    } else {
        Place::Nowhere
    }
}

/// The rest of `url` after `origin`, when it belongs to it.
pub fn within<'a>(url: &'a str, origin: &str) -> Option<&'a str> {
    let rest = url.strip_prefix(origin)?;
    (rest.is_empty() || rest.starts_with(['/', '?', '#'])).then_some(rest)
}

/// Opens a link with the user's own program for it.
pub fn open(url: &str) {
    if let Err(error) = open::that_detached(url) {
        tracing::warn!("could not open a link: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_pages_open_in_the_window() {
        let site = Some("http://127.0.0.1:4577");
        for (url, expected) in [
            ("http://127.0.0.1:4577", Place::Here),
            ("http://127.0.0.1:4577/", Place::Here),
            ("http://127.0.0.1:4577/t/a?demo=1#x", Place::Here),
            ("http://127.0.0.1:4577#x", Place::Here),
            ("about:blank", Place::Here),
            (local::STARTING, Place::Here),
            ("http://127.0.0.1:4577/api/attachments/a", Place::Download),
            ("http://127.0.0.1:4577/api/session", Place::Nowhere),
            (
                "http://127.0.0.1:4577/api/threads/t/media?path=a.mp4&v=1&download=1",
                Place::Download,
            ),
            (
                "http://127.0.0.1:4577/api/threads/t/media?path=a.mp4&v=1",
                Place::Nowhere,
            ),
            ("blob:http://127.0.0.1:4577/0f-1", Place::Made),
            ("blob:http://127.0.0.1:45771/0f-1", Place::Nowhere),
            ("blob:https://example.com/0f-1", Place::Nowhere),
            ("blob:null/0f-1", Place::Nowhere),
            ("http://127.0.0.1:45771/", Place::Outside),
            ("http://127.0.0.1:4577@evil.example/", Place::Outside),
            ("http://127.0.0.1:4577.evil.example/", Place::Outside),
            ("https://127.0.0.1:4577/", Place::Outside),
            ("HTTPS://example.com", Place::Outside),
            ("mailto:a@example.com", Place::Outside),
            ("file:///etc/passwd", Place::Nowhere),
            ("javascript:alert(1)", Place::Nowhere),
            ("vscode://file/x", Place::Nowhere),
            ("data:text/html,x", Place::Nowhere),
            ("", Place::Nowhere),
        ] {
            assert_eq!(place(url, site), expected, "{url}");
        }
        assert_eq!(place("http://127.0.0.1:4577/", None), Place::Outside);
        assert_eq!(place("blob:http://127.0.0.1:4577/0", None), Place::Nowhere);
    }
}

//! What may be opened: what a person types, and what an agent asks for.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

/// The page of a new tab.
pub const BLANK: &str = "about:blank";
const MAX_ADDRESS: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadAddress {
    #[error("Type an address or something to search for.")]
    Empty,
    #[error("This address is too long.")]
    Long,
    #[error("This is not an address: {0}")]
    Broken(String),
    #[error("Only web pages open here (http and https), not {0}: addresses.")]
    Scheme(String),
    #[error("This is RustyCrew itself. Its own pages do not open inside its browser.")]
    Own,
}

/// Turns what a person typed into an address: a web address, or a search when it does not
/// look like one. `search` is the address of a search with `%s` for the words.
pub fn typed(text: &str, search: &str, own_port: u16) -> Result<Url, BadAddress> {
    let text = text.trim();
    if text.is_empty() {
        return Err(BadAddress::Empty);
    }
    if text.len() > MAX_ADDRESS {
        return Err(BadAddress::Long);
    }
    if let Some(url) = complete(text)? {
        return web(url, own_port);
    }
    let words: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
    parse(&search.replace("%s", &words)).and_then(|url| web(url, own_port))
}

/// What an agent gave: always an address, never a search.
pub fn exact(text: &str, own_port: u16) -> Result<Url, BadAddress> {
    let text = text.trim();
    if text.is_empty() {
        return Err(BadAddress::Empty);
    }
    if text.len() > MAX_ADDRESS {
        return Err(BadAddress::Long);
    }
    let url = complete(text)?.ok_or_else(|| BadAddress::Broken(shortened(text)))?;
    web(url, own_port)
}

/// The address in `text`, with the scheme that is missing. `None` when it reads like words.
fn complete(text: &str) -> Result<Option<Url>, BadAddress> {
    if text == BLANK {
        return parse(text).map(Some);
    }
    if text.contains(char::is_whitespace) && !text.contains("://") {
        return Ok(None);
    }
    if let Some((scheme, rest)) = text.split_once(':') {
        let is_port = rest.starts_with(|c: char| c.is_ascii_digit());
        let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
        // `localhost:3000` has the form of an address with the scheme "localhost".
        if is_scheme && (!is_port || rest.starts_with("//")) {
            return parse(text).map(Some);
        }
    }
    let host = text.split(['/', '?', '#']).next().unwrap_or_default();
    let (name, has_port) = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
            (name, true)
        }
        _ => (host, false),
    };
    let is_local = is_loopback_name(name);
    let is_address = name.starts_with('[') || name.parse::<Ipv4Addr>().is_ok();
    if !is_local && !is_address && !has_port && !name.contains('.') {
        return Ok(None);
    }
    // A machine without a certificate is the rule on a local network.
    let scheme = match is_local || is_address || !name.contains('.') {
        true => "http",
        false => "https",
    };
    match parse(&format!("{scheme}://{text}")) {
        Ok(url) => Ok(Some(url)),
        // `what is 1.5` never gets here, but `3.14.x` and `a..b` do.
        Err(_) if !has_port => Ok(None),
        Err(error) => Err(error),
    }
}

fn parse(text: &str) -> Result<Url, BadAddress> {
    Url::parse(text).map_err(|_| BadAddress::Broken(shortened(text)))
}

fn shortened(text: &str) -> String {
    text.chars().take(200).collect()
}

fn web(url: Url, own_port: u16) -> Result<Url, BadAddress> {
    if url.as_str() == BLANK {
        return Ok(url);
    }
    if !matches!(url.scheme(), "http" | "https") {
        return Err(BadAddress::Scheme(url.scheme().to_owned()));
    }
    if is_own(&url, own_port) {
        return Err(BadAddress::Own);
    }
    Ok(url)
}

/// Whether this is RustyCrew's own port on this machine. The browser refuses the port on
/// every host; this gives the reason for the ones that name this machine.
fn is_own(url: &Url, own_port: u16) -> bool {
    url.port_or_known_default() == Some(own_port) && is_this_machine(url)
}

fn is_this_machine(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => is_loopback_name(name),
        Some(Host::Ipv4(ip)) => reach(ip.into()) == Reach::This,
        Some(Host::Ipv6(ip)) => reach(ip.into()) == Reach::This,
        None => false,
    }
}

fn is_loopback_name(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost" || name.ends_with(".localhost")
}

/// Where an address leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// This machine.
    This,
    /// The local network: other machines, routers, the services of a cloud.
    Local,
    Internet,
}

pub fn reach(ip: IpAddr) -> Reach {
    match ip.to_canonical() {
        IpAddr::V4(ip) => reach_v4(ip),
        IpAddr::V6(ip) => reach_v6(ip),
    }
}

fn reach_v4(ip: Ipv4Addr) -> Reach {
    let [a, b, c, _] = ip.octets();
    // 0.0.0.0 leads to this machine.
    if ip.is_loopback() || ip.is_unspecified() {
        return Reach::This;
    }
    let is_shared = a == 100 && (64..128).contains(&b);
    let is_special = a == 0 || a >= 224 || (a, b, c) == (192, 0, 0) || (a == 198 && b & 254 == 18);
    match ip.is_private() || ip.is_link_local() || is_shared || is_special {
        true => Reach::Local,
        false => Reach::Internet,
    }
}

fn reach_v6(ip: Ipv6Addr) -> Reach {
    if ip.is_loopback() || ip.is_unspecified() {
        return Reach::This;
    }
    let parts = ip.segments();
    let last = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        reach_v4(Ipv4Addr::new(a, b, c, d))
    };
    match parts {
        // Addresses that carry one of version 4: old compatible, translated, 6to4.
        [0, 0, 0, 0, 0, 0, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => last(high, low),
        [0x2002, high, low, ..] => last(high, low),
        // The internet is 2000::/3 for now.
        [first, ..] if first & 0xe000 == 0x2000 => Reach::Internet,
        _ => Reach::Local,
    }
}

/// The host of an address, to ask the system where it leads. `None` when the address says it
/// itself: see [`known`].
pub fn host_to_resolve(url: &Url) -> Option<(String, u16)> {
    let port = url.port_or_known_default()?;
    match url.host()? {
        Host::Domain(name) if !is_loopback_name(name) => Some((name.to_owned(), port)),
        _ => None,
    }
}

/// Where an address leads that needs no name service.
pub fn known(url: &Url) -> Option<IpAddr> {
    match url.host()? {
        Host::Domain(name) => is_loopback_name(name).then_some(Ipv4Addr::LOCALHOST.into()),
        Host::Ipv4(ip) => Some(ip.into()),
        Host::Ipv6(ip) => Some(ip.into()),
    }
}

/// An address without the name and the password that may stand before its host. A page can
/// choose them to pass for another site: `https://google.com@evil.example/`.
pub fn without_user(address: &str) -> String {
    let Ok(mut url) = Url::parse(address) else {
        return address.to_owned();
    };
    if url.username().is_empty() && url.password().is_none() {
        return address.to_owned();
    }
    // Fails only for addresses that have no host.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = "https://duckduckgo.com/?q=%s";

    fn open(text: &str) -> String {
        match typed(text, SEARCH, 4400) {
            Ok(url) => url.to_string(),
            Err(error) => format!("{error:?}"),
        }
    }

    #[test]
    fn addresses_are_completed_and_words_are_searched() {
        for (text, url) in [
            ("localhost:3000", "http://localhost:3000/"),
            ("localhost", "http://localhost/"),
            ("app.localhost:3000/a", "http://app.localhost:3000/a"),
            ("127.0.0.1:8080/x?y#z", "http://127.0.0.1:8080/x?y#z"),
            ("[::1]:5173", "http://[::1]:5173/"),
            ("192.168.1.20", "http://192.168.1.20/"),
            ("nas:5000", "http://nas:5000/"),
            ("example.com", "https://example.com/"),
            ("example.com:8443/a", "https://example.com:8443/a"),
            ("HTTP://Example.com", "http://example.com/"),
            ("https://é.example/ü", "https://xn--9ca.example/%C3%BC"),
            ("about:blank", "about:blank"),
            ("rust", "https://duckduckgo.com/?q=rust"),
            (
                "what is 1.5 + a&b",
                "https://duckduckgo.com/?q=what+is+1.5+%2B+a%26b",
            ),
            ("été", "https://duckduckgo.com/?q=%C3%A9t%C3%A9"),
        ] {
            assert_eq!(open(text), url, "{text}");
        }
    }

    #[test]
    fn nothing_but_the_web_opens() {
        for text in [
            "file:///etc/passwd",
            "FILE:///etc/passwd",
            "chrome://settings",
            "data:text/html,<b>x",
            "javascript:alert(1)",
            "view-source:http://localhost",
            "devtools://devtools/bundled/x",
            "ftp://example.com",
            "blob:http://localhost/x",
            "about:settings",
        ] {
            assert!(open(text).starts_with("Scheme"), "{text}: {}", open(text));
            assert!(matches!(exact(text, 4400), Err(BadAddress::Scheme(_))));
        }
        assert_eq!(open("  "), "Empty");
        assert_eq!(open(&"a".repeat(MAX_ADDRESS + 1)), "Long");
        assert!(open("http://").starts_with("Broken"));
        assert!(exact("rust", 4400).is_err());
    }

    #[test]
    fn the_own_port_is_refused_however_it_is_written() {
        for text in [
            "localhost:4400",
            "LOCALHOST.:4400",
            "x.localhost:4400",
            "127.0.0.1:4400",
            "http://127.1:4400",
            "http://2130706433:4400",
            "http://0x7f000001:4400/a",
            "http://0.0.0.0:4400",
            "[::1]:4400",
            "http://[::ffff:127.0.0.1]:4400",
        ] {
            assert_eq!(open(text), "Own", "{text}");
        }
        assert_eq!(open("http://example.com:4400"), "http://example.com:4400/");
        assert_eq!(typed("localhost", SEARCH, 80), Err(BadAddress::Own));
    }

    #[test]
    fn addresses_of_the_local_network_are_told_apart() {
        let of = |text: &str| reach(text.parse().unwrap());
        for this in [
            "127.0.0.1",
            "127.8.8.8",
            "::1",
            "0.0.0.0",
            "::",
            "::ffff:127.0.0.1",
        ] {
            assert_eq!(of(this), Reach::This, "{this}");
        }
        for local in [
            "10.0.0.2",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.1.2.3",
            "224.0.0.1",
            "255.255.255.255",
            "198.18.0.1",
            "fe80::1",
            "fd00::1",
            "ff02::1",
            "::ffff:10.0.0.1",
            "::10.0.0.1",
            "64:ff9b::a00:1",
            "2002:c0a8:101::",
        ] {
            assert_eq!(of(local), Reach::Local, "{local}");
        }
        for far in [
            "1.1.1.1",
            "172.32.0.1",
            "100.128.0.1",
            "2606:4700::1111",
            "2002:101:101::",
        ] {
            assert_eq!(of(far), Reach::Internet, "{far}");
        }
    }

    #[test]
    fn only_names_are_asked_about() {
        let url = |text: &str| Url::parse(text).unwrap();
        assert_eq!(
            host_to_resolve(&url("https://example.com/a")),
            Some(("example.com".into(), 443))
        );
        for known in ["http://localhost:3000", "http://10.1", "http://[::1]"] {
            assert_eq!(host_to_resolve(&url(known)), None);
            assert!(super::known(&url(known)).is_some());
        }
        let short = super::known(&url("http://10.1")).unwrap();
        assert_eq!(short.to_string(), "10.0.0.1");
        assert_eq!(super::known(&url("https://example.com")), None);
    }

    #[test]
    fn a_name_before_the_host_is_left_out() {
        for (address, shown) in [
            ("https://google.com@evil.example/", "https://evil.example/"),
            (
                "https://accounts.google.com:443-signin@evil.example/a?b#c",
                "https://evil.example/a?b#c",
            ),
            ("http://me:secret@localhost:1/", "http://localhost:1/"),
            ("http://:secret@localhost:1/", "http://localhost:1/"),
            ("https://a.example/@me", "https://a.example/@me"),
            ("about:blank", "about:blank"),
            ("data:text/html,a@b", "data:text/html,a@b"),
            ("nonsense@", "nonsense@"),
        ] {
            assert_eq!(without_user(address), shown);
        }
    }
}

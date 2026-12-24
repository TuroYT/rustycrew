//! Whether a request comes from a browser on the machine the server runs on.

use axum::http::{HeaderMap, header};
use std::net::IpAddr;

/// Headers a reverse proxy adds. With one in front, the peer is the proxy, which may serve
/// browsers anywhere.
const FORWARDING: [&str; 6] = [
    "forwarded",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
    "x-real-ip",
    "via",
];

/// True for a connection from the loopback address, to a loopback host name, that no proxy
/// passed along. Anything doubtful is not local: the answer unlocks opening files on this
/// machine's screen.
pub(super) fn on_this_machine(peer: IpAddr, headers: &HeaderMap) -> bool {
    peer.to_canonical().is_loopback()
        && !FORWARDING.iter().any(|name| headers.contains_key(*name))
        && headers
            .get(header::HOST)
            .and_then(|host| host.to_str().ok())
            .is_some_and(is_loopback_host)
}

fn is_loopback_host(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or(rest, |(address, _)| address),
        None => host.split(':').next().unwrap_or(host),
    };
    name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<IpAddr>()
            .is_ok_and(|address| address.to_canonical().is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(name, value)| {
                (
                    axum::http::HeaderName::from_static(name),
                    HeaderValue::from_static(value),
                )
            })
            .collect()
    }

    fn local(peer: &str, pairs: &[(&'static str, &'static str)]) -> bool {
        on_this_machine(peer.parse().unwrap(), &headers(pairs))
    }

    #[test]
    fn loopback_to_loopback_is_local() {
        for host in [
            "localhost:4577",
            "LOCALHOST",
            "127.0.0.1:4577",
            "[::1]:4577",
            "[::1]",
        ] {
            assert!(local("127.0.0.1", &[("host", host)]), "{host}");
        }
        assert!(local("::1", &[("host", "localhost")]));
        assert!(local("::ffff:127.0.0.1", &[("host", "localhost")]));
    }

    #[test]
    fn another_machine_a_proxy_or_another_name_is_not_local() {
        assert!(!local("192.168.1.9", &[("host", "localhost")]));
        assert!(!local("10.0.0.2", &[("host", "127.0.0.1")]));
        assert!(!local("127.0.0.1", &[]));
        for host in [
            "example.com",
            "192.168.1.4:4577",
            "localhost.evil.test",
            "",
            "[::2]",
        ] {
            assert!(!local("127.0.0.1", &[("host", host)]), "{host}");
        }
        for name in FORWARDING {
            assert!(
                !local("127.0.0.1", &[("host", "localhost"), (name, "1.2.3.4")]),
                "{name}"
            );
        }
    }
}

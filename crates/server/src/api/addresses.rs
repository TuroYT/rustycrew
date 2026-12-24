//! `ServerAddresses`: where another device can open this server.

use super::Reply;
use crate::Shared;
use std::net::{IpAddr, SocketAddr};

pub fn list(app: &Shared) -> Reply<Vec<String>> {
    let port = port(&app.config.local_url, app.config.bind);
    let interfaces: Vec<IpAddr> = if_addrs::get_if_addrs()
        .map(|found| {
            found
                .into_iter()
                .filter(|interface| !interface.is_loopback())
                .map(|interface| interface.ip())
                .collect()
        })
        .unwrap_or_default();
    Ok(urls(app.config.bind.ip(), port, &interfaces))
}

/// The port the server really listens on: the bound address may have asked for port 0.
fn port(local_url: &str, bind: SocketAddr) -> u16 {
    local_url
        .rsplit_once(':')
        .and_then(|(_, port)| port.trim_end_matches('/').parse().ok())
        .filter(|port| *port != 0)
        .unwrap_or_else(|| bind.port())
}

/// What can reach a server bound to `bind`: only the address itself when it is a specific
/// one, else every address of this machine that others can use. LAN addresses come first,
/// then Tailscale ones.
pub fn urls(bind: IpAddr, port: u16, interfaces: &[IpAddr]) -> Vec<String> {
    let mut reachable: Vec<IpAddr> = if bind.is_unspecified() {
        interfaces
            .iter()
            .copied()
            // A server bound to IPv4 only is not reached over IPv6, and the other way round.
            .filter(|ip| bind.is_ipv6() || ip.is_ipv4())
            .filter(|ip| usable(*ip))
            .collect()
    } else {
        vec![bind]
    };
    reachable.sort_by_key(|ip| (kind(*ip), *ip));
    reachable.dedup();
    reachable
        .into_iter()
        .map(|ip| match ip {
            IpAddr::V4(ip) => format!("http://{ip}:{port}"),
            IpAddr::V6(ip) => format!("http://[{ip}]:{port}"),
        })
        .collect()
}

/// Addresses that mean nothing to another device: link-local ones need a zone, and
/// multicast and loopback do not lead to this machine.
fn usable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_loopback() || ip.is_link_local() || ip.is_multicast() || ip.is_unspecified())
        }
        IpAddr::V6(ip) => {
            !(ip.is_loopback()
                || ip.is_multicast()
                || ip.is_unspecified()
                || (ip.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// Lower comes first: private networks, then Tailscale, then anything else.
fn kind(ip: IpAddr) -> u8 {
    if tailscale(ip) {
        1
    } else if private(ip) {
        0
    } else {
        2
    }
}

fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => (ip.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// `100.64.0.0/10` and `fd7a:115c:a1e0::/48`.
fn tailscale(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 0x40,
        IpAddr::V6(ip) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn v4(a: u8, b: u8, c: u8, d: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(a, b, c, d))
    }

    #[test]
    fn a_loopback_bind_is_reached_from_this_machine_only() {
        let found = [v4(192, 168, 1, 4)];
        assert_eq!(
            urls(v4(127, 0, 0, 1), 4577, &found),
            ["http://127.0.0.1:4577"]
        );
        assert_eq!(
            urls(IpAddr::V6(Ipv6Addr::LOCALHOST), 4577, &found),
            ["http://[::1]:4577"]
        );
    }

    #[test]
    fn a_wildcard_bind_lists_lan_then_tailscale_then_the_rest() {
        let found = [
            v4(100, 101, 102, 103),
            v4(203, 0, 113, 9),
            v4(192, 168, 1, 4),
            v4(10, 0, 0, 2),
            v4(169, 254, 3, 3),
            v4(192, 168, 1, 4),
        ];
        assert_eq!(
            urls(v4(0, 0, 0, 0), 4577, &found),
            [
                "http://10.0.0.2:4577",
                "http://192.168.1.4:4577",
                "http://100.101.102.103:4577",
                "http://203.0.113.9:4577",
            ]
        );
    }

    #[test]
    fn a_specific_bind_is_the_only_address() {
        let found = [v4(192, 168, 1, 4), v4(10, 0, 0, 2)];
        assert_eq!(urls(v4(10, 0, 0, 2), 80, &found), ["http://10.0.0.2:80"]);
    }

    #[test]
    fn ipv6_is_listed_in_brackets_when_the_bind_allows_it() {
        let ula: IpAddr = "fd12:3456::1".parse().unwrap();
        let tailnet: IpAddr = "fd7a:115c:a1e0::5".parse().unwrap();
        let linklocal: IpAddr = "fe80::1".parse().unwrap();
        let found = [tailnet, linklocal, ula, v4(192, 168, 1, 4)];
        let both = urls(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 4577, &found);
        assert_eq!(
            both,
            [
                "http://192.168.1.4:4577",
                "http://[fd12:3456::1]:4577",
                "http://[fd7a:115c:a1e0::5]:4577",
            ]
        );
        let only4 = urls(v4(0, 0, 0, 0), 4577, &found);
        assert_eq!(only4, ["http://192.168.1.4:4577"]);
    }

    #[test]
    fn nothing_to_list_gives_nothing() {
        assert!(urls(v4(0, 0, 0, 0), 4577, &[]).is_empty());
    }

    #[test]
    fn the_port_comes_from_the_bound_address() {
        let bind: SocketAddr = "0.0.0.0:0".parse().unwrap();
        assert_eq!(port("http://127.0.0.1:4581", bind), 4581);
        assert_eq!(port("http://127.0.0.1:4581/", bind), 4581);
        assert_eq!(port("", "0.0.0.0:4577".parse().unwrap()), 4577);
        assert_eq!(port("garbage", "0.0.0.0:4577".parse().unwrap()), 4577);
        assert_eq!(
            port("http://[::1]:0", "0.0.0.0:4577".parse().unwrap()),
            4577
        );
    }
}

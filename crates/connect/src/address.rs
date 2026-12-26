//! Who a request comes from, when proxies pass it on.

use anyhow::bail;
use axum::http::HeaderMap;
use ipnet::IpNet;
use std::net::{IpAddr, Ipv6Addr};

/// Proxies whose `X-Forwarded-For` is believed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxies(Vec<IpNet>);

impl Default for Proxies {
    /// Loopback and private addresses, where the proxy of a container is.
    fn default() -> Self {
        const NETWORKS: &str = "127.0.0.0/8, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, \
            169.254.0.0/16, ::1, fc00::/7, fe80::/10";
        Self::parse(NETWORKS).expect("the list above is well formed")
    }
}

impl Proxies {
    /// Addresses and networks, with commas between them.
    pub fn parse(list: &str) -> anyhow::Result<Self> {
        let mut networks = Vec::new();
        for entry in list.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let network = entry
                .parse::<IpNet>()
                .or_else(|_| entry.parse::<IpAddr>().map(IpNet::from));
            match network {
                Ok(network) => networks.push(network),
                Err(_) => bail!("\"{entry}\" is neither an address nor a network like 10.0.0.0/8"),
            }
        }
        Ok(Self(networks))
    }

    fn trusts(&self, address: IpAddr) -> bool {
        self.0.iter().any(|network| network.contains(&address))
    }

    /// Each proxy adds at the right the address it was reached from. The first one from the
    /// right that is not a proxy of ours is the visitor; what is further left may be invented.
    pub fn visitor(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let mut visitor = peer.to_canonical();
        let hops: Vec<&str> = headers
            .get_all("x-forwarded-for")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .collect();
        for hop in hops.into_iter().rev() {
            if !self.trusts(visitor) {
                break;
            }
            match parse_hop(hop.trim()) {
                Some(address) => visitor = address,
                None => break,
            }
        }
        visitor
    }
}

/// Some proxies add the port.
fn parse_hop(hop: &str) -> Option<IpAddr> {
    let address = hop
        .parse::<IpAddr>()
        .or_else(|_| hop.parse().map(|socket: std::net::SocketAddr| socket.ip()));
    address.ok().map(|address| address.to_canonical())
}

/// The part of an address that one visitor cannot change at will: a home gets 2^64 addresses
/// of IPv6.
pub fn household(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V4(_) => address,
        IpAddr::V6(ip) => Ipv6Addr::from_bits(ip.to_bits() & !u128::from(u64::MAX)).into(),
    }
}

/// The part of an address that one network cannot change: whoever rents a server or a line often
/// gets a /48 of IPv6, which has 65,536 households.
pub fn network(address: IpAddr) -> IpAddr {
    const REST: u32 = 128 - 48;
    match address {
        IpAddr::V4(_) => address,
        IpAddr::V6(ip) => Ipv6Addr::from_bits(ip.to_bits() >> REST << REST).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visitor(proxies: &Proxies, peer: &str, forwarded: &[&str]) -> String {
        let mut headers = HeaderMap::new();
        for value in forwarded {
            headers.append("x-forwarded-for", value.parse().unwrap());
        }
        let peer = peer.parse().unwrap();
        proxies.visitor(peer, &headers).to_string()
    }

    #[test]
    fn the_visitor_is_the_first_hop_that_is_not_a_proxy() {
        let proxies = Proxies::default();
        for (peer, forwarded, expected) in [
            ("172.18.0.2", &["203.0.113.7"][..], "203.0.113.7"),
            // What the visitor wrote itself is on the left.
            (
                "172.18.0.2",
                &["1.1.1.1, 203.0.113.7, 10.0.0.1"],
                "203.0.113.7",
            ),
            ("172.18.0.2", &["1.1.1.1", "203.0.113.7"], "203.0.113.7"),
            ("::ffff:172.18.0.2", &["::ffff:203.0.113.7"], "203.0.113.7"),
            ("::1", &["[2001:db8::1]:4431"], "2001:db8::1"),
            ("127.0.0.1", &["203.0.113.7:80"], "203.0.113.7"),
            // Nobody in front, so the header is the visitor's own.
            ("203.0.113.7", &["1.1.1.1"], "203.0.113.7"),
            // Someone of the same network.
            ("172.18.0.2", &["192.168.1.5"], "192.168.1.5"),
            ("172.18.0.2", &[], "172.18.0.2"),
            ("172.18.0.2", &[""], "172.18.0.2"),
            ("172.18.0.2", &["1.1.1.1, unknown, 10.0.0.1"], "10.0.0.1"),
        ] {
            assert_eq!(
                visitor(&proxies, peer, forwarded),
                expected,
                "{forwarded:?}"
            );
        }
    }

    #[test]
    fn a_list_replaces_the_default_proxies() {
        let proxies = Proxies::parse(" 198.51.100.4 , 2001:db8::/32,").unwrap();
        assert_eq!(visitor(&proxies, "198.51.100.4", &["1.1.1.1"]), "1.1.1.1");
        assert_eq!(visitor(&proxies, "2001:db8::9", &["1.1.1.1"]), "1.1.1.1");
        assert_eq!(visitor(&proxies, "10.0.0.1", &["1.1.1.1"]), "10.0.0.1");
        for wrong in ["proxy.example.com", "10.0.0.0/33", "10.0.0.1;10.0.0.2"] {
            assert!(Proxies::parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_home_counts_once() {
        let of = |text: &str| household(text.parse().unwrap()).to_string();
        assert_eq!(of("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::");
        assert_eq!(of("203.0.113.7"), "203.0.113.7");
        let of = |text: &str| network(text.parse().unwrap()).to_string();
        assert_eq!(of("2001:db8:1:2:3:4:5:6"), "2001:db8:1::");
        assert_eq!(of("203.0.113.7"), "203.0.113.7");
    }
}

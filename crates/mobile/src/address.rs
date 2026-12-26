//! Addresses of machines and the links that carry a pairing code.

use crate::error::CoreError;
use std::{
    fmt,
    net::{IpAddr, Ipv6Addr},
};
use url::{Host, Url};

/// Where RustyCrew listens unless told otherwise.
const DEFAULT_PORT: u16 = 4577;

/// Scheme, host and port of a machine. Always shown and stored as `http://host:port`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Address {
    pub tls: bool,
    pub host: Host<String>,
    pub port: u16,
}

impl Address {
    /// Reads what people type or what a link carries. Without a scheme it is plain HTTP on the
    /// usual port, since the session is encrypted by itself.
    pub fn parse(typed: &str) -> Result<Self, CoreError> {
        let typed = typed.trim();
        let bad = || CoreError::BadAddress(typed.chars().take(80).collect());
        let bare = !typed.contains("://");
        let url = if bare {
            Url::parse(&format!("http://{typed}"))
        } else {
            Url::parse(typed)
        }
        .map_err(|_| bad())?;
        let tls = match url.scheme() {
            "http" => false,
            "https" => true,
            _ => return Err(bad()),
        };
        let host = url.host().ok_or_else(bad)?.to_owned();
        let named = !url.username().is_empty() || url.password().is_some();
        if named || !matches!(url.path(), "" | "/") {
            return Err(bad());
        }
        let port = match url.port() {
            Some(port) => port,
            None if bare && !typed.trim_end_matches('/').ends_with(":80") => DEFAULT_PORT,
            None if tls => 443,
            None => 80,
        };
        Ok(Self { tls, host, port })
    }

    /// The machine's own direct route. See `docs/CONNECT.md`.
    pub fn peer_url(&self) -> String {
        let scheme = if self.tls { "wss" } else { "ws" };
        format!("{scheme}://{}:{}/peer", self.host, self.port)
    }

    pub fn is_loopback(&self) -> bool {
        match &self.host {
            Host::Domain(name) => name == "localhost",
            Host::Ipv4(ip) => ip.is_loopback(),
            Host::Ipv6(ip) => ip.is_loopback(),
        }
    }

    /// Tailscale's addresses are left out: Android does not count a VPN as the local network.
    fn is_local(&self) -> bool {
        match &self.host {
            Host::Domain(name) => !name.contains('.') || name.ends_with(".local"),
            Host::Ipv4(ip) => ip.is_private() || ip.is_link_local(),
            Host::Ipv6(ip) => is_local_v6(*ip),
        }
    }
}

fn is_local_v6(ip: Ipv6Addr) -> bool {
    const TAILSCALE: [u16; 3] = [0xfd7a, 0x115c, 0xa1e0];
    if let Some(ip) = ip.to_ipv4_mapped() {
        return ip.is_private() || ip.is_link_local();
    }
    let start = ip.segments();
    ip.is_unicast_link_local() || (ip.is_unique_local() && start[..3] != TAILSCALE)
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = if self.tls { "https" } else { "http" };
        write!(f, "{scheme}://{}:{}", self.host, self.port)
    }
}

/// Whether Android asks for access to the local network before this address can be reached.
#[uniffi::export]
pub fn is_local_network(address: &str) -> bool {
    Address::parse(address).is_ok_and(|address| address.is_local())
}

/// What a QR code or a link of `rustycrew pair` says.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct PairingLink {
    pub address: String,
    /// Never sent: the phone proves that it knows it.
    pub code: String,
}

impl fmt::Debug for PairingLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PairingLink({}, code hidden)", self.address)
    }
}

/// Reads `http://host:port/#pair=CODE`, as printed by `rustycrew pair`, or
/// `rustycrew://pair#address=…&code=…`, as the button "Open in the app" sends it.
#[uniffi::export]
pub fn read_pairing_link(text: &str) -> Result<PairingLink, CoreError> {
    let url = Url::parse(text.trim()).map_err(|_| CoreError::NotALink)?;
    let fragment = url.fragment().ok_or(CoreError::NotALink)?;
    let field = |name: &str| {
        url::form_urlencoded::parse(fragment.as_bytes())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
            .filter(|value| !value.trim().is_empty())
            .ok_or(CoreError::NotALink)
    };
    let (address, code) = if url.scheme() == "rustycrew" {
        (field("address")?, field("code")?)
    } else {
        let code = field("pair")?;
        let mut origin = url.clone();
        origin.set_fragment(None);
        (origin.to_string(), code)
    };
    Ok(PairingLink {
        address: Address::parse(&address)?.to_string(),
        code,
    })
}

/// The addresses that a machine gives for itself, without those that lead nowhere from a phone.
pub(crate) fn reachable(listed: &[String]) -> Vec<Address> {
    listed
        .iter()
        .filter_map(|address| Address::parse(address).ok())
        .filter(|address| !address.is_loopback() && !is_unspecified(address))
        .collect()
}

fn is_unspecified(address: &Address) -> bool {
    let ip: IpAddr = match &address.host {
        Host::Domain(_) => return false,
        Host::Ipv4(ip) => (*ip).into(),
        Host::Ipv6(ip) => (*ip).into(),
    };
    ip.is_unspecified()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(typed: &str) -> String {
        Address::parse(typed).unwrap().to_string()
    }

    #[test]
    fn addresses_are_read_as_people_type_them() {
        for (typed, expected) in [
            ("192.168.1.4", "http://192.168.1.4:4577"),
            (" desk.local ", "http://desk.local:4577"),
            ("desk:80", "http://desk:80"),
            ("desk:9000/", "http://desk:9000"),
            ("http://desk", "http://desk:80"),
            (
                "https://desk.example.ts.net/",
                "https://desk.example.ts.net:443",
            ),
            ("HTTP://Desk:4577", "http://desk:4577"),
            ("[fd00::1]:4577", "http://[fd00::1]:4577"),
        ] {
            assert_eq!(shown(typed), expected, "{typed}");
            assert_eq!(shown(expected), expected, "stored form");
        }
    }

    #[test]
    fn what_is_not_an_address_is_refused() {
        for typed in [
            "",
            " ",
            "ftp://desk",
            "http://user:secret@desk",
            "http://desk/some/page",
            "desk:99999",
            "a b",
            "http://",
        ] {
            assert!(
                matches!(Address::parse(typed), Err(CoreError::BadAddress(_))),
                "{typed}"
            );
        }
        // A long one is cut between characters.
        let long = "é ".repeat(100);
        assert!(Address::parse(&long).is_err());
    }

    #[test]
    fn local_addresses_need_the_permission_and_tailscale_ones_do_not() {
        for local in [
            "192.168.1.4",
            "10.0.2.2",
            "172.16.0.1",
            "169.254.1.1",
            "desk",
            "desk.local",
            "[fe80::1]",
            "[fd00::1]",
            "[::ffff:192.168.1.4]",
        ] {
            assert!(is_local_network(local), "{local}");
        }
        for other in [
            "100.101.102.103",
            "[fd7a:115c:a1e0::1]",
            "desk.example.ts.net",
            "8.8.8.8",
            "127.0.0.1",
            "172.32.0.1",
            "",
        ] {
            assert!(!is_local_network(other), "{other}");
        }
    }

    #[test]
    fn pairing_links_give_their_address_and_code() {
        let expected = PairingLink {
            address: "http://192.168.1.4:4577".into(),
            code: "7K2M-9QXD-0HTR".into(),
        };
        for text in [
            "http://192.168.1.4:4577/#pair=7K2M-9QXD-0HTR",
            " http://192.168.1.4:4577#pair=7K2M-9QXD-0HTR\n",
            "rustycrew://pair#address=http%3A%2F%2F192.168.1.4%3A4577&code=7K2M-9QXD-0HTR",
        ] {
            assert_eq!(read_pairing_link(text).unwrap(), expected, "{text}");
        }
        assert!(!format!("{expected:?}").contains("7K2M"));
    }

    #[test]
    fn other_codes_are_not_pairing_links() {
        for text in [
            "",
            "WIFI:S:home;;",
            "http://192.168.1.4:4577/",
            "http://192.168.1.4:4577/#pair=",
            "http://192.168.1.4:4577/#other=1",
            "rustycrew://pair#code=7K2M-9QXD-0HTR",
            "rustycrew://pair?address=desk&code=7K2M-9QXD-0HTR",
        ] {
            assert_eq!(read_pairing_link(text), Err(CoreError::NotALink), "{text}");
        }
        assert!(matches!(
            read_pairing_link("mailto:someone#pair=7K2M-9QXD-0HTR"),
            Err(CoreError::BadAddress(_))
        ));
    }

    #[test]
    fn a_machine_does_not_send_the_phone_to_itself() {
        let listed = [
            "http://127.0.0.1:4577",
            "http://0.0.0.0:4577",
            "http://[::1]:4577",
            "http://192.168.1.4:4577",
            "nonsense://",
        ]
        .map(String::from);
        let kept: Vec<String> = reachable(&listed).iter().map(Address::to_string).collect();
        assert_eq!(kept, ["http://192.168.1.4:4577"]);
    }
}

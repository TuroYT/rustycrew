//! The address of a Connect server.

use url::{Host, Url};

const EXAMPLE: &str = "write it like https://connect.example.com";

/// The address as browsers write it in `Origin`, or what is wrong with it. Browsers keep the
/// session cookie on HTTPS only, and on the computer itself.
pub fn origin(address: &str) -> Result<String, String> {
    let url = Url::parse(address.trim())
        .map_err(|error| format!("\"{address}\" is not an address ({error}): {EXAMPLE}"))?;
    let local = match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => return Err(format!("\"{address}\" has no host name: {EXAMPLE}")),
    };
    match url.scheme() {
        "https" => {}
        "http" if local => {}
        _ => return Err(format!("the address must start with https://: {EXAMPLE}")),
    }
    let bare = url.path() == "/" && url.query().is_none() && url.fragment().is_none();
    if !bare || !url.username().is_empty() || url.password().is_some() {
        return Err(format!(
            "Connect needs a host name of its own, without a path or anything else: {EXAMPLE}"
        ));
    }
    Ok(url.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_become_origins() {
        for (address, expected) in [
            ("https://connect.example.com", "https://connect.example.com"),
            (
                " https://Connect.Example.com/ ",
                "https://connect.example.com",
            ),
            (
                "https://connect.example.com:443",
                "https://connect.example.com",
            ),
            ("https://10.0.0.5:8443", "https://10.0.0.5:8443"),
            ("http://localhost:8080", "http://localhost:8080"),
            ("http://[::1]:8080", "http://[::1]:8080"),
        ] {
            assert_eq!(origin(address).unwrap(), expected);
        }
    }

    #[test]
    fn addresses_that_cannot_work_are_refused() {
        for address in [
            "",
            "connect.example.com",
            "http://connect.example.com",
            "ftp://connect.example.com",
            "https://example.com/connect",
            "https://example.com/?a=1",
            "https://user@example.com",
            "data:text/plain,a",
        ] {
            assert!(origin(address).is_err(), "{address}");
        }
    }
}

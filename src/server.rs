//! Which server a sign-in talks to.
//!
//! Proton's own API is the default and is never an Axion server: an address
//! on one of Proton's domains parses to `None`, so an Axion build of an app
//! treats it exactly as the Proton build would.

use std::fmt;

use proton_sdk::config::is_proton_url;

use crate::{Error, Result};

/// A server's API base URL, checked and written the way the SDK joins paths
/// onto it: `http` or `https`, a host, an optional path, one trailing slash.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Server(String);

impl Server {
    /// Read a server address as a person types it.
    ///
    /// Empty, `proton` and any address on Proton's domains mean Proton and
    /// give `None`. Anything else must be an `http://` or `https://` URL with
    /// a host and no query, fragment or credentials.
    pub fn parse(input: &str) -> Result<Option<Self>> {
        let input = input.trim();
        if input.is_empty() || input.eq_ignore_ascii_case("proton") {
            return Ok(None);
        }
        let invalid = |why: &str| Error::InvalidServer(format!("{why}: {input}"));
        let lower = input.to_ascii_lowercase();
        let rest_at = if lower.starts_with("https://") {
            "https://".len()
        } else if lower.starts_with("http://") {
            "http://".len()
        } else {
            return Err(invalid("it must start with https:// or http://"));
        };
        let rest = &input[rest_at..];
        if rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(invalid("it contains spaces"));
        }
        if rest.contains(['?', '#']) {
            return Err(invalid("it has a query or fragment"));
        }
        let host = rest.split('/').next().unwrap_or_default();
        if host.contains('@') {
            return Err(invalid("it has credentials in it"));
        }
        if host.is_empty() || host.starts_with(':') {
            return Err(invalid("it has no host"));
        }
        let url = format!("{}{}/", &lower[..rest_at], rest.trim_end_matches('/'));
        if is_proton_url(&url) {
            return Ok(None);
        }
        Ok(Some(Self(url)))
    }

    /// The server a public share link was made on, or `None` for Proton's
    /// links (and anything that is not an http(s) URL). Its API is assumed
    /// at the link's origin, which is where Axion serves both.
    pub fn of_share_link(link: &str) -> Option<Self> {
        let link = link.trim();
        let lower = link.to_ascii_lowercase();
        let rest_at = ["https://", "http://"]
            .iter()
            .find(|scheme| lower.starts_with(*scheme))?
            .len();
        let authority = link[rest_at..].split(['/', '?', '#']).next()?;
        Self::parse(&format!("{}{authority}", &lower[..rest_at])).ok()?
    }

    /// The base URL to hand the SDK.
    pub fn base_url(&self) -> &str {
        &self.0
    }

    /// `scheme://host[:port]`, without the API path.
    pub fn origin(&self) -> &str {
        let after_scheme = self.0.find("://").map_or(0, |i| i + 3);
        let end = self.0[after_scheme..]
            .find('/')
            .map_or(self.0.len(), |i| after_scheme + i);
        &self.0[..end]
    }

    /// The port requests go to: the one in the address, else 443 for
    /// `https://` and 80 for `http://`.
    pub fn port(&self) -> u16 {
        let authority = self.origin().split("://").nth(1).unwrap_or_default();
        let after_host = match authority.strip_prefix('[') {
            Some(v6) => v6.split_once(']').map_or("", |(_, rest)| rest),
            None => authority.split_once(':').map_or("", |(_, port)| port),
        };
        let port = after_host.strip_prefix(':').unwrap_or(after_host);
        port.parse().unwrap_or(if self.0.starts_with("http://") {
            80
        } else {
            443
        })
    }

    /// The host, without scheme, port or path.
    pub fn host(&self) -> &str {
        let authority = self.origin().split("://").nth(1).unwrap_or_default();
        match authority.strip_prefix('[') {
            Some(v6) => v6.split(']').next().unwrap_or_default(),
            None => authority.split(':').next().unwrap_or_default(),
        }
    }

    /// Whether requests to this server go unencrypted over the network: plain
    /// `http://` to anything but this machine. Drive content stays end-to-end
    /// encrypted either way, but the session's bearer tokens do not.
    pub fn is_plaintext(&self) -> bool {
        if !self.0.starts_with("http://") {
            return false;
        }
        let host = self.host();
        let loopback = host.eq_ignore_ascii_case("localhost")
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback());
        !loopback
    }
}

impl fmt::Display for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_come_from_the_address_or_the_scheme() {
        let port = |url: &str| Server::parse(url).unwrap().unwrap().port();
        assert_eq!(port("https://nas.example/"), 443);
        assert_eq!(port("http://nas.example/"), 80);
        assert_eq!(port("http://nas.example:8080/api"), 8080);
        assert_eq!(port("https://[::1]:9443/"), 9443);
        assert_eq!(port("http://[fd00::2]/"), 80);
    }

    fn parsed(input: &str) -> Option<String> {
        Server::parse(input)
            .unwrap()
            .map(|s| s.base_url().to_owned())
    }

    #[test]
    fn empty_proton_and_proton_hosts_mean_proton() {
        assert_eq!(parsed(""), None);
        assert_eq!(parsed("  Proton "), None);
        assert_eq!(parsed(proton_sdk::config::DEFAULT_BASE_URL), None);
        assert_eq!(parsed("https://drive-api.proton.me"), None);
        assert_eq!(parsed("https://mail.proton.me/api"), None);
    }

    #[test]
    fn addresses_get_one_trailing_slash_and_a_lowercase_scheme() {
        assert_eq!(
            parsed("HTTPS://drive.example.org").as_deref(),
            Some("https://drive.example.org/")
        );
        assert_eq!(
            parsed("http://127.0.0.1:8080//").as_deref(),
            Some("http://127.0.0.1:8080/")
        );
        assert_eq!(
            parsed("https://example.org/drive-api/").as_deref(),
            Some("https://example.org/drive-api/")
        );
    }

    #[test]
    fn malformed_addresses_are_refused() {
        for bad in [
            "drive.example.org",
            "ftp://example.org",
            "https://",
            "https://:8080",
            "https://user:pw@example.org",
            "https://example.org/?x=1",
            "https://example.org/#top",
            "https://exa mple.org",
        ] {
            assert!(Server::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_plain_http_off_this_machine_is_plaintext() {
        let server = |url: &str| Server::parse(url).unwrap().unwrap();
        assert!(server("http://192.168.1.5:8080").is_plaintext());
        assert!(server("http://nas.local").is_plaintext());
        assert!(!server("http://localhost:8080").is_plaintext());
        assert!(!server("http://127.0.0.1:8080").is_plaintext());
        assert!(!server("http://[::1]:8080").is_plaintext());
        assert!(!server("https://nas.local").is_plaintext());
    }

    #[test]
    fn origin_and_host_drop_the_path() {
        let server = Server::parse("https://nas.example:8443/drive/")
            .unwrap()
            .unwrap();
        assert_eq!(server.origin(), "https://nas.example:8443");
        assert_eq!(server.host(), "nas.example");
    }

    #[test]
    fn share_links_name_their_server_unless_proton() {
        assert_eq!(
            Server::of_share_link("https://nas.example:8443/urls/TOKEN#pw")
                .map(|s| s.base_url().to_owned())
                .as_deref(),
            Some("https://nas.example:8443/")
        );
        assert_eq!(
            Server::of_share_link("https://drive.proton.me/urls/TOKEN#pw"),
            None
        );
        assert_eq!(Server::of_share_link("not a link"), None);
    }
}

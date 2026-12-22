//! The address rule: `https`, a DNS name, port 443.

/// Why a base URL is not usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressError {
    /// The URL is longer than 2048 bytes.
    Length,
    /// The scheme is not `https`.
    NotHttps,
    /// The host is an IP literal, not a DNS name.
    IpLiteral,
    /// The port is not 443 (stated or implied).
    Port,
    /// The host is not a valid DNS name, or is `localhost`.
    BadName,
    /// The URL does not follow the syntax of directory section 9.3
    /// (user info, query, fragment, bad path, upper-case host, trailing
    /// slash and other violations end here).
    Malformed,
}

impl AddressError {
    /// A stable code for logs and messages.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Length => "address_length",
            Self::NotHttps => "not_https",
            Self::IpLiteral => "ip_literal",
            Self::Port => "port",
            Self::BadName => "bad_name",
            Self::Malformed => "malformed",
        }
    }
}

impl std::fmt::Display for AddressError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for AddressError {}

/// A checked base URL of a storage node: the syntax of directory section
/// 9.3, `https`, a DNS name, port 443. One node has one value of this
/// type, whether its URL states the port or not.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CheckedAddress {
    name: String,
    path: String,
}

impl CheckedAddress {
    /// The DNS name, in lower case.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The path prefix, without a trailing slash, possibly empty.
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// Checks a base URL. [`ws_protocol::check_base_url`] owns the syntax;
/// this adds what the hub's fetcher needs beyond it.
///
/// # Errors
///
/// The [`AddressError`] of the first rule the URL breaks.
pub fn check_address(url: &str) -> Result<CheckedAddress, AddressError> {
    ws_protocol::check_base_url(url.as_bytes()).map_err(|e| match e {
        ws_protocol::Error::OverLimit => AddressError::Length,
        _ => AddressError::Malformed,
    })?;
    let rest = url.strip_prefix("https://").ok_or(AddressError::NotHttps)?;
    let (authority, path) = rest
        .split_at_checked(rest.find('/').unwrap_or(rest.len()))
        .ok_or(AddressError::Malformed)?;
    if authority.starts_with('[') {
        return Err(AddressError::IpLiteral);
    }
    let (host, port) = authority.split_once(':').unwrap_or((authority, "443"));
    if port != "443" {
        return Err(AddressError::Port);
    }
    // The syntax takes a host whose last label starts with a digit only as
    // an IPv4 address.
    let last_label = host.rsplit('.').next().unwrap_or(host);
    if last_label.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(AddressError::IpLiteral);
    }
    // RFC 6761: these names always mean the machine itself.
    if host == "localhost" || host.ends_with(".localhost") {
        return Err(AddressError::BadName);
    }
    Ok(CheckedAddress {
        name: host.to_owned(),
        path: path.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dns_name_on_port_443_is_taken() {
        for (url, name, path) in [
            ("https://media.example.org", "media.example.org", ""),
            (
                "https://example.org/whitespace",
                "example.org",
                "/whitespace",
            ),
            ("https://example.org:443/api/v1", "example.org", "/api/v1"),
        ] {
            let address = check_address(url).unwrap_or_else(|e| panic!("{url}: {e}"));
            assert_eq!((address.name(), address.path()), (name, path), "{url}");
        }
        assert_eq!(
            check_address("https://node.example.com"),
            check_address("https://node.example.com:443")
        );
    }

    #[test]
    fn every_other_address_is_refused() {
        let long = format!("https://example.com/{}", "a".repeat(2048));
        for (url, expected) in [
            (long.as_str(), AddressError::Length),
            ("http://example.com", AddressError::NotHttps),
            ("https://example.com:8443", AddressError::Port),
            ("https://127.0.0.1", AddressError::IpLiteral),
            ("https://[::1]", AddressError::IpLiteral),
            ("https://localhost", AddressError::BadName),
            ("https://a.localhost", AddressError::BadName),
            // Spellings a URL library reads as an address, or as another
            // host than it seems to name.
            ("https://2130706433", AddressError::Malformed),
            ("https://0x7f000001", AddressError::Malformed),
            ("https://127.1", AddressError::Malformed),
            ("https://localhost.", AddressError::Malformed),
            ("https://user@example.com", AddressError::Malformed),
            ("https://example.com?x=1", AddressError::Malformed),
        ] {
            assert_eq!(check_address(url), Err(expected), "{url}");
        }
    }
}

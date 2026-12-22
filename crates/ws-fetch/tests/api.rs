//! Public-API tests for ws-fetch.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use ws_fetch::{AddressError, FetchError, check_address, deadline_for_size, is_global};

// ---- address check: accepted ----

#[test]
fn valid_addresses() {
    let cases = [
        ("https://media.example.org", "media.example.org", ""),
        (
            "https://example.org/whitespace",
            "example.org",
            "/whitespace",
        ),
        ("https://node.example.com:443", "node.example.com", ""),
        ("https://a.b.c.example.com", "a.b.c.example.com", ""),
        ("https://example.org:443/api/v1", "example.org", "/api/v1"),
    ];
    for (url, name, path) in cases {
        let addr = check_address(url).unwrap_or_else(|e| panic!("{url}: {e:?}"));
        assert_eq!(addr.name(), name, "{url}");
        assert_eq!(addr.path(), path, "{url}");
    }
}

// ---- address check: refused, by code ----

#[test]
fn refusals_by_code() {
    let cases: &[(&str, AddressError)] = &[
        // Scheme.
        ("http://example.com", AddressError::NotHttps),
        // Port.
        ("https://example.com:8443", AddressError::Port),
        // IP literals: dotted decimal passes the syntax, then refused.
        ("https://127.0.0.1", AddressError::IpLiteral),
        ("https://192.168.1.1", AddressError::IpLiteral),
        ("https://10.0.0.1", AddressError::IpLiteral),
        // Bracketed IPv6.
        ("https://[::1]", AddressError::IpLiteral),
        ("https://[2001:db8::1]", AddressError::IpLiteral),
        // Localhost.
        ("https://localhost", AddressError::BadName),
        ("https://a.localhost", AddressError::BadName),
        // Syntax violations (user info, query, fragment, upper-case
        // host, trailing slash, trailing dot, single-number IP, hex IP,
        // lowercase percent-encoding) end as malformed through
        // check_base_url.
        ("https://user@example.com", AddressError::Malformed),
        ("https://example.com?q=1", AddressError::Malformed),
        ("https://example.com#frag", AddressError::Malformed),
        ("https://EXAMPLE.COM", AddressError::Malformed),
        ("https://example.com/api/", AddressError::Malformed),
        ("https://example.com.", AddressError::Malformed),
        ("https://0x7f000001", AddressError::Malformed),
        ("https://2130706433", AddressError::Malformed),
        ("https://example.com/%2f", AddressError::Malformed),
        ("https://example.com//a", AddressError::Malformed),
    ];
    for (url, expected) in cases {
        let result = check_address(url);
        assert_eq!(result.unwrap_err(), *expected, "{url}");
    }
}

#[test]
fn canonical_uniqueness() {
    // With and without the explicit port 443 must yield equal addresses.
    let a = check_address("https://node.example.com").unwrap();
    let b = check_address("https://node.example.com:443").unwrap();
    assert_eq!(a, b);
}

// ---- range check tests ----

#[test]
fn range_table() {
    let cases: &[(&str, IpAddr, bool)] = &[
        // IPv4 "this network" 0.0.0.0/8
        (
            "inside this-network",
            IpAddr::V4(Ipv4Addr::new(0, 0, 0, 1)),
            false,
        ),
        (
            "just outside this-network",
            IpAddr::V4(Ipv4Addr::new(1, 0, 0, 0)),
            true,
        ),
        // IPv4 private 10.0.0.0/8
        ("inside 10/8", IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), false),
        (
            "just below 10/8",
            IpAddr::V4(Ipv4Addr::new(9, 255, 255, 255)),
            true,
        ),
        (
            "just above 10/8",
            IpAddr::V4(Ipv4Addr::new(11, 0, 0, 0)),
            true,
        ),
        // IPv4 carrier-grade NAT 100.64.0.0/10
        (
            "inside cgnat",
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
            false,
        ),
        (
            "just below cgnat",
            IpAddr::V4(Ipv4Addr::new(100, 63, 255, 255)),
            true,
        ),
        (
            "just above cgnat",
            IpAddr::V4(Ipv4Addr::new(100, 128, 0, 0)),
            true,
        ),
        // IPv4 loopback 127.0.0.0/8
        (
            "inside loopback",
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
            false,
        ),
        (
            "just below loopback",
            IpAddr::V4(Ipv4Addr::new(126, 255, 255, 255)),
            true,
        ),
        (
            "just above loopback",
            IpAddr::V4(Ipv4Addr::new(128, 0, 0, 0)),
            true,
        ),
        // IPv4 link-local 169.254.0.0/16
        (
            "inside link-local",
            IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1)),
            false,
        ),
        (
            "just below link-local",
            IpAddr::V4(Ipv4Addr::new(169, 253, 255, 255)),
            true,
        ),
        (
            "just above link-local",
            IpAddr::V4(Ipv4Addr::new(169, 255, 0, 0)),
            true,
        ),
        // IPv4 private 172.16.0.0/12
        (
            "inside 172.16/12",
            IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
            false,
        ),
        (
            "just below 172.16/12",
            IpAddr::V4(Ipv4Addr::new(172, 15, 255, 255)),
            true,
        ),
        (
            "just above 172.16/12",
            IpAddr::V4(Ipv4Addr::new(172, 32, 0, 0)),
            true,
        ),
        // IPv4 IETF protocol 192.0.0.0/24
        (
            "inside ietf",
            IpAddr::V4(Ipv4Addr::new(192, 0, 0, 1)),
            false,
        ),
        (
            "just above ietf",
            IpAddr::V4(Ipv4Addr::new(192, 0, 1, 0)),
            true,
        ),
        // IPv4 documentation 192.0.2.0/24
        (
            "inside doc 192.0.2",
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)),
            false,
        ),
        (
            "just above doc 192.0.2",
            IpAddr::V4(Ipv4Addr::new(192, 0, 3, 0)),
            true,
        ),
        // IPv4 6to4 relay 192.88.99.0/24
        (
            "inside 6to4 relay",
            IpAddr::V4(Ipv4Addr::new(192, 88, 99, 1)),
            false,
        ),
        (
            "just above 6to4 relay",
            IpAddr::V4(Ipv4Addr::new(192, 88, 100, 0)),
            true,
        ),
        // IPv4 private 192.168.0.0/16
        (
            "inside 192.168/16",
            IpAddr::V4(Ipv4Addr::new(192, 168, 0, 1)),
            false,
        ),
        (
            "just below 192.168/16",
            IpAddr::V4(Ipv4Addr::new(192, 167, 255, 255)),
            true,
        ),
        (
            "just above 192.168/16",
            IpAddr::V4(Ipv4Addr::new(192, 169, 0, 0)),
            true,
        ),
        // IPv4 benchmarking 198.18.0.0/15
        (
            "inside bench",
            IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1)),
            false,
        ),
        (
            "just below bench",
            IpAddr::V4(Ipv4Addr::new(198, 17, 255, 255)),
            true,
        ),
        (
            "just above bench",
            IpAddr::V4(Ipv4Addr::new(198, 20, 0, 0)),
            true,
        ),
        // IPv4 documentation 198.51.100.0/24
        (
            "inside doc 198.51.100",
            IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
            false,
        ),
        // IPv4 documentation 203.0.113.0/24
        (
            "inside doc 203.0.113",
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1)),
            false,
        ),
        // IPv4 multicast 224.0.0.0/4
        (
            "inside multicast",
            IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
            false,
        ),
        (
            "just below multicast",
            IpAddr::V4(Ipv4Addr::new(223, 255, 255, 255)),
            true,
        ),
        // IPv4 reserved 240.0.0.0/4
        (
            "inside reserved",
            IpAddr::V4(Ipv4Addr::new(240, 0, 0, 1)),
            false,
        ),
        // IPv4 broadcast
        (
            "broadcast",
            IpAddr::V4(Ipv4Addr::new(255, 255, 255, 255)),
            false,
        ),
        // A global IPv4
        ("global v4", IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), true),
        // IPv6 unspecified
        ("unspecified", IpAddr::V6(Ipv6Addr::UNSPECIFIED), false),
        // IPv6 loopback
        ("loopback v6", IpAddr::V6(Ipv6Addr::LOCALHOST), false),
        // IPv6 IPv4-mapped loopback
        (
            "ipv4-mapped loopback",
            IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0x7f00, 1)),
            false,
        ),
        // IPv6 IPv4-compatible
        (
            "ipv4-compat private",
            IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0x0a00, 1)),
            false,
        ),
        // IPv6 IPv4-translated
        (
            "ipv4-translated private",
            IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0xffff, 0, 0x0a00, 1)),
            false,
        ),
        // IPv6 NAT64
        (
            "nat64 well-known",
            IpAddr::V6(Ipv6Addr::new(0x0064, 0xff9b, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        // IPv6 NAT64 local
        (
            "nat64 local",
            IpAddr::V6(Ipv6Addr::new(0x0064, 0xff9b, 1, 0, 0, 0, 0, 1)),
            false,
        ),
        // IPv6 discard-only 100::/64
        (
            "discard",
            IpAddr::V6(Ipv6Addr::new(0x0100, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        // IPv6 dummy 100:0:0:1::/64 (RFC 9780)
        (
            "dummy",
            IpAddr::V6(Ipv6Addr::new(0x0100, 0, 0, 1, 0, 0, 0, 1)),
            false,
        ),
        (
            "just above dummy",
            IpAddr::V6(Ipv6Addr::new(0x0100, 0, 0, 2, 0, 0, 0, 0)),
            true,
        ),
        // IPv6 IETF protocol 2001::/23
        (
            "ietf v6",
            IpAddr::V6(Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        (
            "teredo",
            IpAddr::V6(Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 2)),
            false,
        ),
        (
            "just above ietf v6",
            IpAddr::V6(Ipv6Addr::new(0x2001, 0x0200, 0, 0, 0, 0, 0, 0)),
            true,
        ),
        // IPv6 documentation 2001:db8::/32
        (
            "doc v6",
            IpAddr::V6(Ipv6Addr::new(0x2001, 0x0db8, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        // IPv6 6to4 2002::/16
        (
            "6to4 v6",
            IpAddr::V6(Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        (
            "just above 6to4",
            IpAddr::V6(Ipv6Addr::new(0x2003, 0, 0, 0, 0, 0, 0, 0)),
            true,
        ),
        // IPv6 documentation 3fff::/20
        (
            "doc 3fff",
            IpAddr::V6(Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        (
            "just above doc 3fff",
            IpAddr::V6(Ipv6Addr::new(0x3fff, 0x1000, 0, 0, 0, 0, 0, 0)),
            true,
        ),
        // IPv6 segment routing 5f00::/16
        (
            "segment routing",
            IpAddr::V6(Ipv6Addr::new(0x5f00, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        (
            "just above seg routing",
            IpAddr::V6(Ipv6Addr::new(0x6000, 0, 0, 0, 0, 0, 0, 0)),
            true,
        ),
        // IPv6 unique local fc00::/7
        (
            "unique local",
            IpAddr::V6(Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        (
            "unique local fd",
            IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        (
            "just above unique local",
            IpAddr::V6(Ipv6Addr::new(0xfe00, 0, 0, 0, 0, 0, 0, 0)),
            true,
        ),
        // IPv6 link-local fe80::/10
        (
            "link-local v6",
            IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        // IPv6 site-local fec0::/10
        (
            "site-local v6",
            IpAddr::V6(Ipv6Addr::new(0xfec0, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        // IPv6 multicast ff00::/8
        (
            "multicast v6",
            IpAddr::V6(Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 1)),
            false,
        ),
        (
            "just below multicast v6",
            IpAddr::V6(Ipv6Addr::new(
                0xfeff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff,
            )),
            false,
        ),
        // A global IPv6
        (
            "global v6",
            IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0, 0, 0, 1)),
            true,
        ),
    ];
    for &(label, addr, expected) in cases {
        assert_eq!(is_global(addr), expected, "{label}: {addr}");
    }
}

// ---- deadline helper tests ----

#[test]
fn deadline_for_64_mib_matches_decision() {
    let d = deadline_for_size(64 * 1024 * 1024).unwrap();
    assert_eq!(d, Duration::from_secs(557));
}

#[test]
fn deadline_for_zero() {
    let d = deadline_for_size(0).unwrap();
    assert_eq!(d, Duration::from_secs(20));
}

#[test]
fn deadline_overflow() {
    assert!(deadline_for_size(u64::MAX).is_none());
}

// ---- error code tests ----

#[test]
fn every_error_has_a_distinct_code() {
    let errors = [
        FetchError::InvalidRequest,
        FetchError::NameNotResolved,
        FetchError::AddressNotGlobal,
        FetchError::ConnectTimeout,
        FetchError::Tls,
        FetchError::HeadTimeout,
        FetchError::IdleTimeout,
        FetchError::Deadline,
        FetchError::Encoded,
        FetchError::TooLarge,
        FetchError::NoSlot,
        FetchError::NoRoots,
        FetchError::TlsSetup,
        FetchError::Unavailable,
        FetchError::TooManyAddresses,
    ];
    let mut codes: Vec<&str> = errors.iter().map(|e| e.code()).collect();
    let len = codes.len();
    codes.sort();
    codes.dedup();
    assert_eq!(codes.len(), len, "duplicate error codes");
}

#[test]
fn address_error_has_distinct_codes() {
    let errors = [
        AddressError::Length,
        AddressError::NotHttps,
        AddressError::IpLiteral,
        AddressError::Port,
        AddressError::BadName,
        AddressError::Malformed,
    ];
    let mut codes: Vec<&str> = errors.iter().map(|e| e.code()).collect();
    let len = codes.len();
    codes.sort();
    codes.dedup();
    assert_eq!(codes.len(), len, "duplicate address error codes");
}

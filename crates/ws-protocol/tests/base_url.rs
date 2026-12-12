//! The base URL grammar of section 9.3 of `docs/protocol/directory.md`,
//! which provider entries and the HTTP binding share.

use ws_protocol::{Error, check_base_url};

#[test]
fn accepted_addresses() {
    let longest = {
        let mut a = b"https://a.example/".to_vec();
        a.resize(2048, b'p');
        a
    };
    let longest_label = format!("https://{}.example", "a".repeat(63));
    let longest_name = format!(
        "https://{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(61)
    );
    for good in [
        "https://media.example.org",
        "https://example.org/whitespace",
        "http://127.0.0.1:8080",
        "https://h",
        "https://localhost:1",
        "https://a.example:65535",
        "https://xn--bcher-kva.example",
        "https://a-b.example/x/y_z~1.2-3",
        "https://a.example/%20space",
        "https://a.example/%C3%BC",
        "https://a.example/!$&'()*+,;=:",
        "https://0.0.0.0",
        "https://255.255.255.255",
        "https://[::1]",
        "https://[2001:db8::1]:8443/media",
        "https://9a.example",
    ] {
        assert_eq!(check_base_url(good.as_bytes()), Ok(()), "{good}");
    }
    assert_eq!(check_base_url(&longest), Ok(()));
    assert_eq!(check_base_url(longest_label.as_bytes()), Ok(()));
    assert_eq!(longest_name.len() - "https://".len(), 253);
    assert_eq!(check_base_url(longest_name.as_bytes()), Ok(()));
}

#[test]
fn refused_addresses() {
    let too_long = {
        let mut a = b"https://a.example/".to_vec();
        a.resize(2049, b'p');
        a
    };
    assert_eq!(check_base_url(&too_long), Err(Error::OverLimit));
    assert_eq!(check_base_url(b""), Err(Error::Malformed));
    let long_label = format!("https://{}.example", "a".repeat(64));
    let long_name = format!(
        "https://{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(62)
    );
    for bad in [
        // Scheme.
        "ftp://example.org",
        "HTTPS://example.org",
        "Https://example.org",
        "https:/example.org",
        "https:example.org",
        // Authority.
        "https://",
        "https://:",
        "https://:443",
        "https:///path",
        "https://user@example.org",
        concat!("https://user", ":", "pass@example.org"),
        "https://example.org:abc",
        "https://example.org:",
        "https://example.org:0",
        "https://example.org:08080",
        "https://example.org:65536",
        "https://example.org:123456",
        "https://example.org:+80",
        "https://example.org:80:80",
        "https://example.org\\@evil.example",
        "https://example.org\\path",
        // Host names.
        "https://Example.org",
        "https://EXAMPLE.ORG",
        "https://a.Example",
        "https://example.org.",
        "https://.example.org",
        "https://example..org",
        "https://-a.example",
        "https://a-.example",
        "https://a_b.example",
        "https://exa mple.org",
        "https://example.123",
        "https://example.0x1",
        "https://1.2.3",
        "https://1.2.3.4.5",
        "https://256.1.1.1",
        "https://01.1.1.1",
        "https://1.1.1.1.",
        "https://0x7f.0.0.1",
        // IPv6.
        "https://[::1",
        "https://::1",
        "https://[0:0:0:0:0:0:0:1]",
        "https://[2001:DB8::1]",
        "https://[::ffff:1.2.3.4]",
        "https://[fe80::1%25eth0]",
        "https://[::1]x",
        "https://[::1]:",
        // Path.
        "https://example.org/",
        "https://example.org/a/",
        "https://example.org//a",
        "https://example.org/a//b",
        "https://example.org/./a",
        "https://example.org/a/..",
        "https://example.org/a b",
        "https://example.org/a\\b",
        "https://example.org/a@b",
        "https://example.org/ü",
        "https://example.org/a\"b",
        "https://example.org/a<b",
        // Percent escapes.
        "https://example.org/%",
        "https://example.org/%2",
        "https://example.org/%zz",
        "https://example.org/%c3%bc",
        "https://example.org/%41",
        "https://example.org/%2E",
        "https://example.org/%2F",
        "https://example.org/%5C",
        // Query and fragment.
        "https://example.org?x",
        "https://example.org/a?x=1",
        "https://example.org#x",
        "https://example.org/a#x",
    ] {
        assert_eq!(
            check_base_url(bad.as_bytes()),
            Err(Error::Malformed),
            "{bad}"
        );
    }
    assert_eq!(check_base_url(long_label.as_bytes()), Err(Error::Malformed));
    assert_eq!(check_base_url(long_name.as_bytes()), Err(Error::Malformed));
}

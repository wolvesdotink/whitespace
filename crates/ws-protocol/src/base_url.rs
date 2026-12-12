//! The strict syntax of a provider's base URL: section 9.3 of
//! `docs/protocol/directory.md`, which section 3.1 of the HTTP binding
//! refers to.
//!
//! The grammar admits exactly one spelling of each address, so two
//! verifiers agree on every byte string, and a URL library reads an
//! accepted address the same way as this parser.

use crate::{Error, limits::MAX_PROVIDER_ADDRESS_LEN};

/// Longest DNS name in a base URL, in bytes.
const MAX_DNS_NAME_LEN: usize = 253;

/// Longest label of a DNS name, in bytes.
const MAX_LABEL_LEN: usize = 63;

/// Checks that `address` is a base URL by section 9.3 of
/// `docs/protocol/directory.md`: `https://` or `http://`, a host (a lower
/// case DNS name, an IPv4 address in dotted decimal, or an IPv6 address in
/// brackets in the form of RFC 5952), an optional port from 1 to 65535
/// without leading zeros, and an optional path of nonempty segments. No
/// user information, query, fragment or backslash, and no `/` at the end.
///
/// # Errors
///
/// [`Error::Malformed`] for an empty address or one that breaks the
/// grammar, and [`Error::OverLimit`] for one longer than
/// [`MAX_PROVIDER_ADDRESS_LEN`] bytes.
pub fn check_base_url(address: &[u8]) -> Result<(), Error> {
    if address.is_empty() {
        return Err(Error::Malformed);
    }
    if address.len() > MAX_PROVIDER_ADDRESS_LEN {
        return Err(Error::OverLimit);
    }
    let rest = address
        .strip_prefix(b"https://")
        .or_else(|| address.strip_prefix(b"http://"))
        .ok_or(Error::Malformed)?;
    let split = rest.iter().position(|&b| b == b'/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(split);
    if check_authority(authority) && check_path(path) {
        Ok(())
    } else {
        Err(Error::Malformed)
    }
}

fn check_authority(authority: &[u8]) -> bool {
    let (host_ok, after) = if let Some(inner) = authority.strip_prefix(b"[") {
        match inner.iter().position(|&b| b == b']') {
            Some(end) => (check_ipv6(&inner[..end]), &inner[end + 1..]),
            None => return false,
        }
    } else {
        let end = authority
            .iter()
            .position(|&b| b == b':')
            .unwrap_or(authority.len());
        (check_host_name(&authority[..end]), &authority[end..])
    };
    host_ok
        && match after {
            [] => true,
            [b':', port @ ..] => check_port(port),
            _ => false,
        }
}

fn check_port(port: &[u8]) -> bool {
    if port.is_empty() || port.len() > 5 || port[0] == b'0' {
        return false;
    }
    if !port.iter().all(u8::is_ascii_digit) {
        return false;
    }
    let value = port.iter().fold(0u32, |v, &d| v * 10 + u32::from(d - b'0'));
    (1..=65_535).contains(&value)
}

/// A DNS name or an IPv4 address. A host whose last label starts with a
/// digit is an IPv4 address and nothing else, so that no host reads as a
/// DNS name here and as an address in a URL library.
fn check_host_name(host: &[u8]) -> bool {
    if host.is_empty() || host.len() > MAX_DNS_NAME_LEN {
        return false;
    }
    let last = host.rsplit(|&b| b == b'.').next().unwrap_or_default();
    match last.first() {
        Some(b) if b.is_ascii_digit() => check_ipv4(host),
        _ => {
            host.split(|&b| b == b'.').all(check_label)
                && last.first().is_some_and(u8::is_ascii_lowercase)
        }
    }
}

fn check_label(label: &[u8]) -> bool {
    !label.is_empty()
        && label.len() <= MAX_LABEL_LEN
        && label
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && label[0] != b'-'
        && label[label.len() - 1] != b'-'
}

/// Four decimal numbers from 0 to 255, without leading zeros.
fn check_ipv4(host: &[u8]) -> bool {
    let parts: Vec<&[u8]> = host.split(|&b| b == b'.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.iter().all(u8::is_ascii_digit)
                && (p.len() == 1 || p[0] != b'0')
                && p.iter().fold(0u32, |v, &d| v * 10 + u32::from(d - b'0')) <= 255
        })
}

/// An IPv6 address exactly in the text form of RFC 5952, section 4:
/// lower case hex, no leading zeros in a group, the longest run of two or
/// more zero groups shortened to `::` (the first of equal runs), and no
/// embedded IPv4 part or zone.
fn check_ipv6(text: &[u8]) -> bool {
    match parse_ipv6(text) {
        Some(groups) => canonical_ipv6(&groups).as_bytes() == text,
        None => false,
    }
}

fn parse_ipv6(text: &[u8]) -> Option<[u16; 8]> {
    if !text
        .iter()
        .all(|&b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b':')
    {
        return None;
    }
    let text = core::str::from_utf8(text).ok()?;
    let groups = |part: &str| -> Option<Vec<u16>> {
        if part.is_empty() {
            return Some(Vec::new());
        }
        part.split(':')
            .map(|g| {
                if g.is_empty() || g.len() > 4 {
                    None
                } else {
                    u16::from_str_radix(g, 16).ok()
                }
            })
            .collect()
    };
    let mut out = [0u16; 8];
    match text.split_once("::") {
        None => {
            let all = groups(text)?;
            if all.len() != 8 {
                return None;
            }
            out.copy_from_slice(&all);
        }
        Some((head, tail)) => {
            let head = groups(head)?;
            let tail = groups(tail)?;
            if head.len() + tail.len() > 7 {
                return None;
            }
            out[..head.len()].copy_from_slice(&head);
            out[8 - tail.len()..].copy_from_slice(&tail);
        }
    }
    Some(out)
}

fn canonical_ipv6(groups: &[u16; 8]) -> String {
    // The longest run of zero groups, the first of equal runs.
    let (mut best_start, mut best_len) = (0, 0);
    let mut i = 0;
    while i < 8 {
        if groups[i] == 0 {
            let start = i;
            while i < 8 && groups[i] == 0 {
                i += 1;
            }
            if i - start > best_len {
                (best_start, best_len) = (start, i - start);
            }
        } else {
            i += 1;
        }
    }
    let hex = |gs: &[u16]| {
        gs.iter()
            .map(|g| format!("{g:x}"))
            .collect::<Vec<_>>()
            .join(":")
    };
    if best_len < 2 {
        hex(groups)
    } else {
        format!(
            "{}::{}",
            hex(&groups[..best_start]),
            hex(&groups[best_start + best_len..])
        )
    }
}

/// Empty, or `/` and a segment, any number of times. A segment is not
/// empty, not `.` or `..`, and holds only unreserved characters, the
/// sub-delimiters of RFC 3986, `:` and percent escapes.
fn check_path(path: &[u8]) -> bool {
    if path.is_empty() {
        return true;
    }
    let Some(segments) = path.strip_prefix(b"/") else {
        return false;
    };
    segments.split(|&b| b == b'/').all(check_segment)
}

fn is_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

fn check_segment(segment: &[u8]) -> bool {
    if segment.is_empty() || segment == b"." || segment == b".." {
        return false;
    }
    let mut i = 0;
    while i < segment.len() {
        let b = segment[i];
        if b == b'%' {
            let (Some(hi), Some(lo)) = (
                segment.get(i + 1).copied().and_then(upper_hex),
                segment.get(i + 2).copied().and_then(upper_hex),
            ) else {
                return false;
            };
            let decoded = hi * 16 + lo;
            if is_unreserved(decoded) || decoded == b'/' || decoded == b'\\' {
                return false;
            }
            i += 3;
        } else if is_unreserved(b)
            || matches!(
                b,
                b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' | b':'
            )
        {
            i += 1;
        } else {
            return false;
        }
    }
    true
}

fn upper_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_ipv6_forms() {
        for good in [
            "::1",
            "::",
            "2001:db8::1",
            "2001:db8:0:1:1:1:1:1",
            "2001:db8::1:0:0:1",
            "fe80::",
            "1:2:3:4:5:6:7:8",
        ] {
            assert!(check_ipv6(good.as_bytes()), "{good}");
        }
        for bad in [
            "",
            "0:0:0:0:0:0:0:1",
            "2001:DB8::1",
            "2001:0db8::1",
            "2001:db8::0:1",
            "2001:db8:0:0:1:0:0:1",
            "2001:db8::1::2",
            "1:2:3:4:5:6:7:8:9",
            "1:2:3:4:5:6:7",
            "::ffff:1.2.3.4",
            "fe80::1%eth0",
            "1:2:3:4:5:6:7::",
            ":1::2",
        ] {
            assert!(!check_ipv6(bad.as_bytes()), "{bad}");
        }
    }
}

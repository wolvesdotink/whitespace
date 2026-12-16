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
        let Some((host, [b']', after @ ..])) = inner
            .iter()
            .position(|&b| b == b']')
            .and_then(|end| inner.split_at_checked(end))
        else {
            return false;
        };
        (check_ipv6(host), after)
    } else {
        let end = authority
            .iter()
            .position(|&b| b == b':')
            .unwrap_or(authority.len());
        let Some((host, after)) = authority.split_at_checked(end) else {
            return false;
        };
        (check_host_name(host), after)
    };
    host_ok
        && match after {
            [] => true,
            [b':', port @ ..] => check_port(port),
            _ => false,
        }
}

fn check_port(port: &[u8]) -> bool {
    if port.is_empty() || port.len() > 5 || port.first() == Some(&b'0') {
        return false;
    }
    decimal(port).is_some_and(|value| (1..=65_535).contains(&value))
}

/// The value of one or more decimal digits, `None` for anything else or a
/// value past `u32`.
fn decimal(digits: &[u8]) -> Option<u32> {
    if digits.is_empty() {
        return None;
    }
    digits.iter().try_fold(0u32, |value, &digit| {
        value
            .checked_mul(10)?
            .checked_add(char::from(digit).to_digit(10)?)
    })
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
        && label.first() != Some(&b'-')
        && label.last() != Some(&b'-')
}

/// Four decimal numbers from 0 to 255, without leading zeros.
fn check_ipv4(host: &[u8]) -> bool {
    let parts: Vec<&[u8]> = host.split(|&b| b == b'.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            p.len() <= 3
                && (p.len() == 1 || p.first() != Some(&b'0'))
                && decimal(p).is_some_and(|value| value <= 255)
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
    let all = match text.split_once("::") {
        None => groups(text)?,
        Some((head, tail)) => {
            let head = groups(head)?;
            let tail = groups(tail)?;
            // `::` stands for at least one zero group.
            let zeros = 8usize.checked_sub(head.len())?.checked_sub(tail.len())?;
            if zeros == 0 {
                return None;
            }
            head.into_iter()
                .chain(core::iter::repeat_n(0, zeros))
                .chain(tail)
                .collect()
        }
    };
    all.try_into().ok()
}

fn canonical_ipv6(groups: &[u16; 8]) -> String {
    // The longest run of zero groups, the first of equal runs.
    let (mut best_start, mut best_len) = (0, 0);
    let mut run = None;
    // A group that is not zero after the last one ends a run at the end.
    for (i, &group) in groups.iter().chain([1].iter()).enumerate() {
        match (group, run) {
            (0, None) => run = Some(i),
            (0, Some(_)) => {}
            (_, Some(start)) => {
                let len = i.saturating_sub(start);
                if len > best_len {
                    (best_start, best_len) = (start, len);
                }
                run = None;
            }
            (_, None) => {}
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
            hex(groups.get(..best_start).unwrap_or_default()),
            hex(groups
                .get(best_start.saturating_add(best_len)..)
                .unwrap_or_default())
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
    let mut rest = segment;
    loop {
        rest = match rest {
            [] => return true,
            [b'%', hi, lo, tail @ ..] => {
                let (Some(hi), Some(lo)) = (upper_hex(*hi), upper_hex(*lo)) else {
                    return false;
                };
                let decoded = (hi << 4) | lo;
                if is_unreserved(decoded) || decoded == b'/' || decoded == b'\\' {
                    return false;
                }
                tail
            }
            [b, tail @ ..]
                if is_unreserved(*b)
                    || matches!(
                        b,
                        b'!' | b'$'
                            | b'&'
                            | b'\''
                            | b'('
                            | b')'
                            | b'*'
                            | b'+'
                            | b','
                            | b';'
                            | b'='
                            | b':'
                    ) =>
            {
                tail
            }
            _ => return false,
        };
    }
}

fn upper_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' | b'A'..=b'F' => char::from(b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok()),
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

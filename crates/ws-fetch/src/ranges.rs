//! The range rule: only global unicast addresses, by exclusion of every
//! special-purpose range of the IANA registries (RFC 6890 and updates).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Refused IPv4 ranges, with their IANA names.
const REFUSED_V4: &[(&str, Ipv4Addr, u32)] = &[
    ("this network", Ipv4Addr::new(0, 0, 0, 0), 8),
    ("private", Ipv4Addr::new(10, 0, 0, 0), 8),
    ("carrier-grade NAT", Ipv4Addr::new(100, 64, 0, 0), 10),
    ("loopback", Ipv4Addr::new(127, 0, 0, 0), 8),
    ("link-local", Ipv4Addr::new(169, 254, 0, 0), 16),
    ("private", Ipv4Addr::new(172, 16, 0, 0), 12),
    ("IETF protocol", Ipv4Addr::new(192, 0, 0, 0), 24),
    ("documentation", Ipv4Addr::new(192, 0, 2, 0), 24),
    ("6to4 relay anycast", Ipv4Addr::new(192, 88, 99, 0), 24),
    ("private", Ipv4Addr::new(192, 168, 0, 0), 16),
    ("benchmarking", Ipv4Addr::new(198, 18, 0, 0), 15),
    ("documentation", Ipv4Addr::new(198, 51, 100, 0), 24),
    ("documentation", Ipv4Addr::new(203, 0, 113, 0), 24),
    ("multicast", Ipv4Addr::new(224, 0, 0, 0), 4),
    // Holds the broadcast address.
    ("reserved", Ipv4Addr::new(240, 0, 0, 0), 4),
];

/// The only block IANA assigns global unicast addresses from. Everything
/// outside it is refused: loopback, unique local, link-local, multicast,
/// NAT64, the forms that embed an IPv4 address, and what is unassigned.
const GLOBAL_V6: (Ipv6Addr, u32) = (Ipv6Addr::new(0x2000, 0, 0, 0, 0, 0, 0, 0), 3);

/// Refused ranges inside [`GLOBAL_V6`], with their IANA names.
const REFUSED_V6: &[(&str, Ipv6Addr, u32)] = &[
    // Holds Teredo, 2001::/32.
    (
        "IETF protocol",
        Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0),
        23,
    ),
    (
        "documentation",
        Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0),
        32,
    ),
    ("6to4", Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16),
    (
        "documentation",
        Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 0),
        20,
    ),
];

/// Whether `addr` is a global unicast address.
pub(crate) fn is_global(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(addr) => !REFUSED_V4
            .iter()
            .any(|&(_, prefix, len)| in_v4(addr, prefix, len)),
        IpAddr::V6(addr) => {
            in_v6(addr, GLOBAL_V6.0, GLOBAL_V6.1)
                && !REFUSED_V6
                    .iter()
                    .any(|&(_, prefix, len)| in_v6(addr, prefix, len))
        }
    }
}

/// Whether `addr` shares its first `len` bits with `prefix`.
fn in_v4(addr: Ipv4Addr, prefix: Ipv4Addr, len: u32) -> bool {
    (u32::from(addr) ^ u32::from(prefix)).leading_zeros() >= len
}

fn in_v6(addr: Ipv6Addr, prefix: Ipv6Addr, len: u32) -> bool {
    (u128::from(addr) ^ u128::from(prefix)).leading_zeros() >= len
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first and the last address of each refused range.
    const REFUSED: &str = "
        0.0.0.0 0.255.255.255  10.0.0.0 10.255.255.255  100.64.0.0 100.127.255.255
        127.0.0.0 127.255.255.255  169.254.0.0 169.254.255.255  172.16.0.0 172.31.255.255
        192.0.0.0 192.0.0.255  192.0.2.0 192.0.2.255  192.88.99.0 192.88.99.255
        192.168.0.0 192.168.255.255  198.18.0.0 198.19.255.255  198.51.100.0 198.51.100.255
        203.0.113.0 203.0.113.255  224.0.0.0 255.255.255.255
        :: ::1  ::a00:1  ::ffff:127.0.0.1  ::ffff:0:a00:1  64:ff9b::a00:1  64:ff9b:1::1
        100::1  100:0:0:1::1  1fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff
        2001:: 2001:1ff:ffff:ffff:ffff:ffff:ffff:ffff
        2001:db8:: 2001:db8:ffff:ffff:ffff:ffff:ffff:ffff
        2002:: 2002:ffff:ffff:ffff:ffff:ffff:ffff:ffff
        3fff:: 3fff:fff:ffff:ffff:ffff:ffff:ffff:ffff
        4000::  5f00::1  fc00::1  fd00::1  fe00::  fe80::1  fec0::1  ff02::1";

    /// The addresses right outside the ranges, where those are global.
    const GLOBAL: &str = "
        1.0.0.0  9.255.255.255 11.0.0.0  100.63.255.255 100.128.0.0  126.255.255.255 128.0.0.0
        169.253.255.255 169.255.0.0  172.15.255.255 172.32.0.0  191.255.255.255 192.0.1.255
        192.0.3.0  192.88.98.255 192.88.100.0  192.167.255.255 192.169.0.0
        198.17.255.255 198.20.0.0  198.51.99.255 198.51.101.0  203.0.112.255 203.0.114.0
        223.255.255.255
        2000::  2001:200::  2001:db7:ffff:ffff:ffff:ffff:ffff:ffff 2001:db9::
        2001:ffff:ffff:ffff:ffff:ffff:ffff:ffff 2003::  2606:4700::1
        3ffe:ffff:ffff:ffff:ffff:ffff:ffff:ffff 3fff:1000::
        3fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff";

    #[test]
    fn the_ranges_end_where_the_registries_say() {
        for (text, global) in [(REFUSED, false), (GLOBAL, true)] {
            for addr in text.split_whitespace() {
                assert_eq!(is_global(addr.parse().unwrap()), global, "{addr}");
            }
        }
    }
}

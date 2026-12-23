//! Whether this process is locked in as its unit asks.

use std::fs;
use std::net::UdpSocket;
use std::os::unix::net::UnixDatagram;

/// Whether this process, and so each one it starts, reaches no other job and
/// opens no connection.
///
/// systemd goes on without a namespace it may not set up or the kernel does
/// not have, so the program looks itself:
///
/// - It is process 1 of the namespace that `/proc` shows. All jobs have one
///   user, who could open the files of another job through its descriptors in
///   `/proc`.
/// - It has no interface but the loopback, and no socket of any family. The
///   second alone is a filter of system calls, which `io_uring` goes past.
pub fn stand() -> bool {
    let apart = fs::read_link("/proc/self").is_ok_and(|own| own.as_os_str() == "1");
    let alone = fs::read_to_string("/proc/self/net/dev").is_ok_and(|table| {
        // Two lines of headings, then one for each interface.
        let mut names = table
            .lines()
            .skip(2)
            .filter_map(|line| line.split_once(':'));
        names.all(|(name, _)| name.trim() == "lo")
    });
    apart
        && alone
        && UdpSocket::bind("0.0.0.0:0").is_err()
        && UdpSocket::bind("[::]:0").is_err()
        && UnixDatagram::unbound().is_err()
}

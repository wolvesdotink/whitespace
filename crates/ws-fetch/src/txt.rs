//! Whether a TXT record of a name holds a value, asked of the resolver that
//! the system names.
//!
//! The question goes over TCP alone: every resolver takes it (RFC 7766), no
//! answer is cut short, and nobody off the path can forge one.

use std::io::{Error, ErrorKind, Result as IoResult};
use std::net::{IpAddr, SocketAddr};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::request::Network;

/// Where the system names its resolver.
const RESOLV_CONF: &str = "/etc/resolv.conf";

/// The most characters of a name (RFC 1035, 2.3.4), without a final dot.
const MAX_NAME: usize = 253;

const TYPE_TXT: u16 = 16;
const NO_SUCH_NAME: u16 = 3;

/// The first resolver of the system. The others are not tried.
pub(crate) fn system_resolver() -> Option<SocketAddr> {
    let conf = std::fs::read_to_string(RESOLV_CONF).ok()?;
    let mut servers = conf.lines().filter_map(|line| {
        let address = line.strip_prefix("nameserver")?.trim();
        address.parse::<IpAddr>().ok()
    });
    Some(SocketAddr::new(servers.next()?, 53))
}

/// The question for the TXT records of `name`, with its length before it, or
/// `None` if no record can have that name.
fn question(name: &str) -> Option<Vec<u8>> {
    // An id of 0, since the connection carries one question, and the flag
    // that asks the resolver to look further.
    let mut message = vec![0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        let len = u8::try_from(label.len()).ok()?;
        if !(1..=63).contains(&len) {
            return None;
        }
        message.push(len);
        message.extend_from_slice(label.as_bytes());
    }
    message.extend_from_slice(&[0, 0, 16, 0, 1]);
    let len = u16::try_from(message.len()).ok()?;
    (name.len() <= MAX_NAME).then(|| [&len.to_be_bytes()[..], &message].concat())
}

fn take<'a>(rest: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (taken, left) = rest.split_at_checked(len)?;
    *rest = left;
    Some(taken)
}

fn number(rest: &mut &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes(take(rest, 2)?.try_into().ok()?))
}

fn skip_name(rest: &mut &[u8]) -> Option<()> {
    loop {
        match *take(rest, 1)?.first()? {
            0 => return Some(()),
            // A pointer to the rest of the name.
            0xC0.. => return take(rest, 1).map(|_| ()),
            len => take(rest, len.into())?,
        };
    }
}

/// Whether a TXT record in `answer` is `value`, spaces around it aside. The
/// parts of one record count as one text. `None` if the resolver found no
/// answer or sent none that can be read.
fn holds(answer: &[u8], value: &[u8]) -> Option<bool> {
    let rest = &mut &*answer;
    take(rest, 2)?;
    match number(rest)? & 0x0F {
        0 => {}
        NO_SUCH_NAME => return Some(false),
        _ => return None,
    }
    let (questions, records) = (number(rest)?, number(rest)?);
    take(rest, 4)?;
    for _ in 0..questions {
        skip_name(rest)?;
        take(rest, 4)?;
    }
    for _ in 0..records {
        skip_name(rest)?;
        let kind = number(rest)?;
        // The class and how long the record may be kept.
        take(rest, 6)?;
        let len = number(rest)?;
        let mut parts = take(rest, len.into())?;
        // An alias stands before the records it leads to.
        if kind != TYPE_TXT {
            continue;
        }
        let mut text = Vec::new();
        while let Some(&len) = parts.first() {
            take(&mut parts, 1)?;
            text.extend_from_slice(take(&mut parts, len.into())?);
        }
        if text.trim_ascii() == value {
            return Some(true);
        }
    }
    Some(false)
}

/// Asks the resolver of `network` whether a TXT record of `name` is `value`.
pub(crate) async fn ask(network: &dyn Network, name: &str, value: &str) -> IoResult<bool> {
    let Some(question) = question(name) else {
        return Ok(false);
    };
    let resolver = network
        .resolver()
        .ok_or_else(|| Error::other("the system names no resolver"))?;
    let mut stream = network.connect(resolver).await?;
    stream.write_all(&question).await?;
    let len = stream.read_u16().await?;
    let mut answer = Vec::new();
    stream.take(len.into()).read_to_end(&mut answer).await?;
    holds(&answer, value.as_bytes()).ok_or_else(|| ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::serve_with;
    use crate::request::{Connection, Direct, IoFuture, build_tls_connector};
    use crate::{Egress, Fetcher, Slots, check_address};

    /// A resolver that sends `answer` to whoever asks for `NAME`.
    struct Resolver(Vec<u8>);

    const NAME: &str = "_code.example.org";

    /// The question for [`NAME`], by RFC 1035.
    const QUESTION: &[u8] =
        b"\0\0\x01\0\0\x01\0\0\0\0\0\0\x05_code\x07example\x03org\0\0\x10\0\x01";

    impl Network for Resolver {
        fn resolver(&self) -> Option<SocketAddr> {
            Some(([127, 0, 0, 53], 53).into())
        }

        fn resolve<'a>(&'a self, _name: &'a str) -> IoFuture<'a, Vec<IpAddr>> {
            unreachable!()
        }

        fn connect(&self, addr: SocketAddr) -> IoFuture<'_, Box<dyn Connection>> {
            assert_eq!(Some(addr), self.resolver());
            let answer = self.0.clone();
            let (hub, mut resolver) = tokio::io::duplex(1024);
            tokio::spawn(async move {
                let mut asked = vec![0; resolver.read_u16().await.unwrap().into()];
                resolver.read_exact(&mut asked).await.unwrap();
                assert_eq!(asked, QUESTION);
                let len = answer.len().try_into().unwrap();
                resolver.write_u16(len).await.unwrap();
                resolver.write_all(&answer).await.unwrap();
            });
            Box::pin(async { Ok(Box::new(hub) as Box<_>) })
        }
    }

    /// An answer with `code` and `records`, each a type and its data.
    fn answer(code: u8, records: &[(u8, &[u8])]) -> Vec<u8> {
        let count = u8::try_from(records.len()).unwrap();
        let mut bytes = vec![0, 0, 0x81, 0x80 | code, 0, 1, 0, count, 0, 0, 0, 0];
        bytes.extend_from_slice(&QUESTION[12..]);
        for (kind, data) in records {
            let len = u8::try_from(data.len()).unwrap();
            // The name is a pointer to that of the question.
            bytes.extend_from_slice(&[0xC0, 12, 0, *kind, 0, 1, 0, 0, 0, 60, 0, len]);
            bytes.extend_from_slice(data);
        }
        bytes
    }

    #[tokio::test]
    async fn a_whole_txt_record_has_to_be_the_value() {
        let good = answer(
            0,
            &[(5, b"\x01a\0"), (16, b"\x05other"), (16, b"\x03c0d\x02e ")],
        );
        let cut = good[..good.len() - 1].to_vec();
        for (label, answer, expected) in [
            ("behind an alias, in two parts", good.clone(), Some(true)),
            (
                "more than it",
                answer(0, &[(16, b"\x05c0dex")]),
                Some(false),
            ),
            (
                "of another type",
                answer(0, &[(99, b"\x04c0de")]),
                Some(false),
            ),
            ("no record", answer(0, &[]), Some(false)),
            ("no such name", answer(3, &[]), Some(false)),
            ("the resolver failed", answer(2, &[]), None),
            ("cut short", cut, None),
            (
                "a part longer than its record",
                answer(0, &[(16, b"\x09c0de")]),
                None,
            ),
            ("nothing", Vec::new(), None),
        ] {
            let resolver = Resolver(answer);
            assert_eq!(ask(&resolver, NAME, "c0de").await.ok(), expected, "{label}");
        }

        let socket = std::env::temp_dir().join(format!("ws-fetch-txt-{}", std::process::id()));
        let process = tokio::net::UnixListener::bind(&socket).unwrap();
        tokio::spawn(async move {
            let (hub, _) = process.accept().await.unwrap();
            let direct = || Ok(Direct::on(Box::new(Resolver(good)), build_tls_connector()?));
            serve_with(hub, direct).await.unwrap();
        });
        let one = std::num::NonZeroU32::MIN;
        let egress = Egress::Process(socket.clone());
        let fetcher = Fetcher::new(Slots::new(one, one), &egress).unwrap();
        let site = check_address("https://example.org").unwrap();
        let found = fetcher.has_txt(&site, "_code", "c0de").await;
        std::fs::remove_file(socket).unwrap();
        assert_eq!(found, Ok(true), "through the process");
    }
}

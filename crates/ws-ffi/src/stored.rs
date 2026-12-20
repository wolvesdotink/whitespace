//! The local storage form of secret keys.
//!
//! This is not a protocol structure: it never leaves the device, and only
//! this crate reads it. It exists so that a key always comes back as the
//! kind of key it was stored as. A root key seed, a device key seed and a
//! staff key seed are all 32 bytes, so raw seeds could be swapped by
//! mistake, and an ML-DSA-87 seed loaded as ML-DSA-65 gives a valid key of
//! the wrong kind. The tag byte makes that a
//! [`WrongKeyKind`](crate::ErrorCode::WrongKeyKind) error instead.
//!
//! | Bytes | Field |
//! |-------|-------|
//! | 4 | magic, ASCII `wsks` |
//! | 1 | version, 1 |
//! | 1 | kind: `0x01` account root key, `0x02` session, `0x03` staff key |
//! | 16 | only for a session: the account id |
//! | 32 | only for a session: the audience, the key id of the hub root key |
//! | 32 | the FIPS 204 seed of the key |

use zeroize::Zeroizing;

use crate::error::{ErrorCode, Result};

const MAGIC: [u8; 4] = *b"wsks";
const VERSION: u8 = 1;

/// What a stored key is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// An account root key, ML-DSA-87.
    Root,
    /// A session: a device key, ML-DSA-65, with its account and hub.
    Session,
    /// A staff key, ML-DSA-65, bound to no account and no hub.
    Staff,
}

impl Kind {
    const fn code(self) -> u8 {
        match self {
            Self::Root => 0x01,
            Self::Session => 0x02,
            Self::Staff => 0x03,
        }
    }

    const fn prefix_len(self) -> usize {
        match self {
            Self::Root | Self::Staff => 0,
            Self::Session => 16 + 32,
        }
    }
}

const HEADER_LEN: usize = 6;
const SEED_LEN: usize = ws_crypto::SIGNING_SEED_LEN;

/// Writes the stored form. The buffer is wiped when the caller drops it.
pub(crate) fn write(kind: Kind, prefix: &[u8], seed: &[u8; SEED_LEN]) -> Zeroizing<Vec<u8>> {
    debug_assert_eq!(prefix.len(), kind.prefix_len());
    let mut out = Zeroizing::new(Vec::with_capacity(
        HEADER_LEN + kind.prefix_len() + SEED_LEN,
    ));
    out.extend_from_slice(&MAGIC);
    out.push(VERSION);
    out.push(kind.code());
    out.extend_from_slice(prefix);
    out.extend_from_slice(seed);
    out
}

/// Reads the stored form of a key of `kind`: the prefix and the seed.
///
/// # Errors
///
/// [`ErrorCode::StateCorrupt`] for a wrong magic, an unknown version or a
/// wrong length, and [`ErrorCode::WrongKeyKind`] for another kind.
pub(crate) fn read(kind: Kind, bytes: &[u8]) -> Result<(&[u8], Zeroizing<[u8; SEED_LEN]>)> {
    if bytes.len() < HEADER_LEN || bytes[..4] != MAGIC || bytes[4] != VERSION {
        return Err(ErrorCode::StateCorrupt.into());
    }
    if bytes[5] != kind.code() {
        return Err(ErrorCode::WrongKeyKind.into());
    }
    let rest = &bytes[HEADER_LEN..];
    if rest.len() != kind.prefix_len() + SEED_LEN {
        return Err(ErrorCode::StateCorrupt.into());
    }
    let (prefix, seed) = rest.split_at(kind.prefix_len());
    let mut out = Zeroizing::new([0u8; SEED_LEN]);
    out.copy_from_slice(seed);
    Ok((prefix, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_kind_check() {
        let stored = write(Kind::Root, &[], &[7; 32]);
        assert_eq!(stored.len(), 38);
        let (prefix, seed) = read(Kind::Root, &stored).unwrap();
        assert!(prefix.is_empty());
        assert_eq!(*seed, [7; 32]);
        assert_eq!(
            read(Kind::Session, &stored)
                .map(|_| ())
                .map_err(|e| e.code()),
            Err(ErrorCode::WrongKeyKind)
        );
        let session = write(Kind::Session, &[1; 48], &[9; 32]);
        assert_eq!(session.len(), 86);
        let (prefix, seed) = read(Kind::Session, &session).unwrap();
        assert_eq!(prefix, &[1; 48]);
        assert_eq!(*seed, [9; 32]);
    }

    #[test]
    fn broken_forms_are_refused() {
        let good = write(Kind::Root, &[], &[7; 32]);
        for bad in [
            &good[..37],
            &good[..5],
            &[&good[..], &[0]].concat()[..],
            &[b"wskx".as_slice(), &good[4..]].concat()[..],
            &[&good[..4], &[2], &good[5..]].concat()[..],
        ] {
            assert_eq!(
                read(Kind::Root, bad).map(|_| ()).map_err(|e| e.code()),
                Err(ErrorCode::StateCorrupt)
            );
        }
    }
}

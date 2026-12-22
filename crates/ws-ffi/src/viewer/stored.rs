//! The stored form of a viewer's state. Local storage, not a protocol
//! structure:
//!
//! | Bytes | Field |
//! |-------|-------|
//! | 4 | magic, ASCII `wsvs` |
//! | 1 | version, 2 |
//! | 32 | key id of the hub root key |
//! | 8 | the floor, big-endian seconds |
//! | 4 + ... | the hub key certificates: a count, then each as a length and its bytes |
//! | 4 + ... | the pins: a count, then each as 16 account bytes, a length and the root key, and the root key changes, oldest first: a count, then each as a length and its bytes |
//! | 4 + ... | the revocation evidence records of `DirectoryState::revocation_evidence` |
//! | 32 | BLAKE3 of everything before it |
//!
//! Counts and lengths are big-endian `u32`.
//!
//! Version 1 has no root key changes in its pins. It is read, so that an
//! update of the app keeps what a device knows, and never written.

use ws_crypto::ContentHash;

use crate::encoding;
use crate::error::{ErrorCode, Result};

pub(super) const MAGIC: [u8; 4] = *b"wsvs";
pub(super) const VERSION: u8 = 2;
const VERSION_WITHOUT_CHANGES: u8 = 1;

pub(super) fn put_len(out: &mut Vec<u8>, len: usize) {
    // Every list and item is far below 4 GiB: envelopes are at most
    // `MAX_ENVELOPE_LEN`, and lists grow by one per verified item.
    let len = u32::try_from(len).unwrap_or(u32::MAX);
    out.extend_from_slice(&len.to_be_bytes());
}

pub(super) fn write_list<'a>(out: &mut Vec<u8>, items: impl ExactSizeIterator<Item = &'a [u8]>) {
    put_len(out, items.len());
    for item in items {
        put_len(out, item.len());
        out.extend_from_slice(item);
    }
}

/// One pin: the account, its root key, and the root key changes that lead
/// there, oldest first.
pub(super) struct StoredPin<'a> {
    pub(super) account: &'a [u8],
    pub(super) root_key: &'a [u8],
    pub(super) changes: Vec<&'a [u8]>,
}

pub(super) struct Stored<'a> {
    pub(super) hub: [u8; 32],
    pub(super) floor: u64,
    pub(super) certificates: Vec<&'a [u8]>,
    pub(super) pins: Vec<StoredPin<'a>>,
    pub(super) evidence: Vec<&'a [u8]>,
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.rest.len() < n {
            return Err(ErrorCode::StateCorrupt.into());
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Ok(head)
    }

    fn len(&mut self) -> Result<usize> {
        let bytes: [u8; 4] = encoding::array(self.take(4)?)?;
        usize::try_from(u32::from_be_bytes(bytes)).map_err(|_| ErrorCode::StateCorrupt.into())
    }

    fn list(&mut self) -> Result<Vec<&'a [u8]>> {
        let count = self.len()?;
        // Each item takes at least its 4 length bytes, which bounds the
        // count by what is left before memory is spent on it.
        if count > self.rest.len() / 4 {
            return Err(ErrorCode::StateCorrupt.into());
        }
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            let len = self.len()?;
            items.push(self.take(len)?);
        }
        Ok(items)
    }
}

impl<'a> Stored<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Result<Self> {
        let corrupt = || ErrorCode::StateCorrupt.into();
        let body_len = bytes.len().checked_sub(32).ok_or_else(corrupt)?;
        let (body, checksum) = bytes.split_at(body_len);
        if ContentHash::of(body).as_bytes().as_slice() != checksum {
            return Err(corrupt());
        }
        let mut r = Reader { rest: body };
        if r.take(4)? != MAGIC {
            return Err(corrupt());
        }
        let with_changes = match r.take(1)? {
            [VERSION] => true,
            [VERSION_WITHOUT_CHANGES] => false,
            _ => return Err(corrupt()),
        };
        let hub = encoding::array(r.take(32)?)?;
        let floor = u64::from_be_bytes(encoding::array(r.take(8)?)?);
        let certificates = r.list()?;
        let pin_count = r.len()?;
        if pin_count > r.rest.len() / 20 {
            return Err(corrupt());
        }
        let mut pins = Vec::with_capacity(pin_count);
        for _ in 0..pin_count {
            let account = r.take(16)?;
            let len = r.len()?;
            let root_key = r.take(len)?;
            let changes = if with_changes { r.list()? } else { Vec::new() };
            pins.push(StoredPin {
                account,
                root_key,
                changes,
            });
        }
        let evidence = r.list()?;
        if !r.rest.is_empty() {
            return Err(corrupt());
        }
        Ok(Self {
            hub,
            floor,
            certificates,
            pins,
            evidence,
        })
    }
}

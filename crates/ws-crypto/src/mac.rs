//! Checking a MAC made with [`keyed_hash`].

use subtle::ConstantTimeEq;

use crate::{SymmetricKey, keyed_hash};

/// Whether `tag` is the [`keyed_hash`] of `data` under `key`. Compares in
/// constant time, so the time of a refusal does not help to guess a tag.
pub fn keyed_hash_matches(key: &SymmetricKey, data: &[u8], tag: &[u8; 32]) -> bool {
    keyed_hash(key, data).ct_eq(tag).into()
}

//! The operating system random source.
//!
//! Every random value in this crate comes from here. There is no user-space
//! generator to seed or reseed, and callers cannot plug in their own.

use zeroize::Zeroizing;

use crate::Error;

/// Returns `N` random bytes from the operating system.
///
/// The bytes are wiped when the returned value is dropped.
pub(crate) fn random_array<const N: usize>() -> Result<Zeroizing<[u8; N]>, Error> {
    let mut out = Zeroizing::new([0u8; N]);
    getrandom::fill(out.as_mut_slice()).map_err(|_| Error::Randomness)?;
    Ok(out)
}

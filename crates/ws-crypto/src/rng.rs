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

/// Returns `N` bytes from the operating system random source, for values
/// that must be unpredictable but are not secret keys, such as the nonce of
/// a signed request.
///
/// The bytes are not wiped on drop. Use a key type of this crate for
/// anything secret.
///
/// # Errors
///
/// [`Error::Randomness`] if the random source fails.
pub fn random_bytes<const N: usize>() -> Result<[u8; N], Error> {
    Ok(*random_array::<N>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_bytes_differ_between_calls() {
        let a = random_bytes::<16>().unwrap();
        let b = random_bytes::<16>().unwrap();
        assert_ne!(a, b);
        assert_ne!(a, [0; 16]);
    }
}

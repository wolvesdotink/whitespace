//! Signing the terms of a collaboration.

use ws_protocol::UnixTime;
use ws_protocol::terms::{Terms, TermsSignature};

use super::Session;
use crate::error::Result;
use crate::terms::side as side_of;

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Session {
    /// Signs `terms`, the exact bytes the app shows, for `side`, and returns
    /// the envelope. `signed_at` is the device's clock.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](crate::ErrorCode::SignedOut),
    /// [`InvalidInput`](crate::ErrorCode::InvalidInput) for a side other than
    /// 1 and 2, the errors of [`read_terms`](crate::read_terms), the codes of
    /// section 6 for terms nobody may sign, and the signing errors.
    pub fn sign_terms(&self, terms: &[u8], side: u8, signed_at: u64) -> Result<Vec<u8>> {
        let side = side_of(side)?;
        let terms = Terms::from_bytes(terms)?;
        terms.check_agreeable()?;
        let signature =
            TermsSignature::new(self.account, side, UnixTime::from_secs(signed_at), terms);
        let signed = self.with_key(|key| Ok(signature.sign(key)?))?;
        Ok(signed.as_bytes().to_vec())
    }
}

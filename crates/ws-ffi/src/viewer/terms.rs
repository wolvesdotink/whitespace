//! Verifying a signature under the terms of a collaboration.

use ws_protocol::{ContentId, UnixTime};

use super::ViewerState;
use crate::encoding;
use crate::error::Result;
use crate::terms::{VerifiedTermsSignature, side as side_of};

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ViewerState {
    /// Verifies the signature of `side` under `terms`, the exact bytes the
    /// app shows. `account` is the person who signed, 16 bytes: the side
    /// itself if it is a person, otherwise the member the hub names.
    /// `received_at` is the hub's unsigned word. Pin the root key of
    /// `account` first.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](crate::ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes or a side other than 1 and 2, then the errors of section 8.
    #[expect(clippy::too_many_arguments, reason = "the inputs of section 8")]
    pub fn verify_terms(
        &self,
        signature: &[u8],
        standings: Vec<Vec<u8>>,
        account: &[u8],
        terms: &[u8],
        side: u8,
        received_at: u64,
        system_time: u64,
    ) -> Result<VerifiedTermsSignature> {
        let account = encoding::account(account)?;
        let side = side_of(side)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let verified = inner.state.verify_terms(
            signature,
            standings.iter().map(Vec::as_slice),
            &account,
            (&ContentId::of(terms), side),
            UnixTime::from_secs(received_at),
            now,
        )?;
        Ok(VerifiedTermsSignature {
            signed_at: verified.contents().signed_at().as_secs(),
            for_itself: verified.contents().signs_for_itself(),
        })
    }
}

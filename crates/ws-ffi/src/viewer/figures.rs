//! Verifying the likes and views of a part of a collaboration.

use ws_protocol::ContentId;

use super::ViewerState;
use crate::encoding;
use crate::error::{ErrorCode, Result};

/// The likes and views of a part, as the hub signed them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VerifiedFigures {
    /// How many accounts liked it.
    pub likes: u64,
    /// How often it was viewed.
    pub views: u64,
    /// When the hub took both numbers, by its clock.
    pub taken_at: u64,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ViewerState {
    /// Verifies the figures of `draft`, 33 bytes, the id of the draft that went
    /// live, of `account`, 16 bytes, the side that delivered the part. The hub
    /// signs them, so no root key is pinned for it.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an id of the wrong length,
    /// then the errors of collaborations section 11.1.
    pub fn verify_figures(
        &self,
        record: &[u8],
        draft: &[u8],
        account: &[u8],
        system_time: u64,
    ) -> Result<VerifiedFigures> {
        let draft = ContentId::from_bytes(draft).map_err(|_| ErrorCode::InvalidInput)?;
        let account = encoding::account(account)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let verified = inner.state.verify_figures(record, &draft, &account, now)?;
        let figures = verified.contents();
        Ok(VerifiedFigures {
            likes: figures.likes(),
            views: figures.views(),
            taken_at: figures.taken_at().as_secs(),
        })
    }
}

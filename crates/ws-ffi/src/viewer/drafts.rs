//! Verifying the draft of a part of a collaboration.

use ws_protocol::{ContentId, UnixTime};

use super::{VerifiedPost, ViewerState, post_view};
use crate::encoding;
use crate::error::{ErrorCode, Result};

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ViewerState {
    /// Verifies the draft `requested_post`, 33 bytes, of `account`, 16 bytes,
    /// the side that delivers the part. `received_at` and `manifest_received_at`
    /// are the hub's unsigned word: no record stands beside a post that nobody
    /// published, and the returned post says it was published when the hub
    /// received it. Pin the root key of `account` first.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an id of the wrong length,
    /// or a manifest without its time or a time without its manifest, then the
    /// errors of collaborations section 10.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of collaborations section 10"
    )]
    pub fn verify_draft(
        &self,
        post: &[u8],
        manifest: Option<Vec<u8>>,
        manifest_received_at: Option<u64>,
        standings: Vec<Vec<u8>>,
        requested_post: &[u8],
        account: &[u8],
        received_at: u64,
        system_time: u64,
    ) -> Result<VerifiedPost> {
        let requested =
            ContentId::from_bytes(requested_post).map_err(|_| ErrorCode::InvalidInput)?;
        let account = encoding::account(account)?;
        let received_at = UnixTime::from_secs(received_at);
        let manifest = match (&manifest, manifest_received_at) {
            (Some(bytes), Some(at)) => Some((bytes.as_slice(), UnixTime::from_secs(at))),
            (None, None) => None,
            _ => return Err(ErrorCode::InvalidInput.into()),
        };
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let (post, manifest) = inner.state.verify_draft(
            post,
            manifest,
            standings.iter().map(Vec::as_slice),
            &requested,
            &account,
            received_at,
            now,
        )?;
        let manifest = manifest.as_ref().map(|manifest| manifest.contents());
        Ok(post_view(&post, manifest, [received_at; 2]))
    }
}

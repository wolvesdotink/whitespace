//! Verifying the draft of a part of a collaboration.

use ws_protocol::{AccountId, ContentId, UnixTime};

use super::{VerifiedPost, VerifiedStory, ViewerState, post_view, story_view};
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
        let given = Given::read(
            manifest.as_deref(),
            manifest_received_at,
            requested_post,
            account,
        )?;
        let received_at = UnixTime::from_secs(received_at);
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let (post, manifest) = inner.state.verify_draft(
            post,
            given.manifest,
            standings.iter().map(Vec::as_slice),
            &given.requested,
            &given.account,
            received_at,
            now,
        )?;
        let manifest = manifest.as_ref().map(|manifest| manifest.contents());
        Ok(post_view(&post, manifest, [received_at; 2]))
    }

    /// As [`verify_draft`](Self::verify_draft) for a part that is a story, with
    /// the opening of its `mention`, if it has one. The returned story says that
    /// it ended when the hub received it, because nobody published it.
    ///
    /// # Errors
    ///
    /// As [`verify_draft`](Self::verify_draft).
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of collaborations section 10"
    )]
    pub fn verify_story_draft(
        &self,
        story: &[u8],
        manifest: Option<Vec<u8>>,
        manifest_received_at: Option<u64>,
        standings: Vec<Vec<u8>>,
        requested_story: &[u8],
        account: &[u8],
        mention: Option<Vec<u8>>,
        received_at: u64,
        system_time: u64,
    ) -> Result<VerifiedStory> {
        let given = Given::read(
            manifest.as_deref(),
            manifest_received_at,
            requested_story,
            account,
        )?;
        let received_at = UnixTime::from_secs(received_at);
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let (story, manifest) = inner.state.verify_story_draft(
            story,
            given.manifest,
            standings.iter().map(Vec::as_slice),
            &given.requested,
            &given.account,
            received_at,
            now,
        )?;
        let manifest = manifest.as_ref().map(|manifest| manifest.contents());
        let shown = (given.requested, story.contents());
        story_view(shown, manifest, [received_at; 3], mention.as_deref())
    }
}

/// What the two checks read of their input.
struct Given<'a> {
    manifest: Option<(&'a [u8], UnixTime)>,
    requested: ContentId,
    account: AccountId,
}

impl<'a> Given<'a> {
    fn read(
        manifest: Option<&'a [u8]>,
        manifest_received_at: Option<u64>,
        requested: &[u8],
        account: &[u8],
    ) -> Result<Self> {
        let manifest = match (manifest, manifest_received_at) {
            (Some(bytes), Some(at)) => Some((bytes, UnixTime::from_secs(at))),
            (None, None) => None,
            _ => return Err(ErrorCode::InvalidInput.into()),
        };
        Ok(Self {
            manifest,
            requested: ContentId::from_bytes(requested).map_err(|_| ErrorCode::InvalidInput)?,
            account: encoding::account(account)?,
        })
    }
}

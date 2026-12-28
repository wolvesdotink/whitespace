//! Verifying the draft of a part of a collaboration.

use ws_protocol::story::StoryContent;
use ws_protocol::{AccountId, ContentId, MediaType, UnixTime};

use super::{
    DerivedObject, VerifiedPost, VerifiedStory, ViewerState, post_view, segments_of, story_view,
};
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

    /// Verifies the `derivation` that the hub signed for `original`, 33 bytes, a
    /// video or a recording of the draft `requested`, and returns what a player
    /// may load for it (storage section 9.2). It verifies the draft again, as
    /// [`verify_draft`](Self::verify_draft) does, or with `is_story` as
    /// [`verify_story_draft`](Self::verify_story_draft).
    ///
    /// # Errors
    ///
    /// Those of these two, then those of
    /// [`verify_derivation`](Self::verify_derivation) after its post.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of collaborations section 10 and of storage section 9.2"
    )]
    pub fn verify_draft_derivation(
        &self,
        draft: &[u8],
        is_story: bool,
        manifest: &[u8],
        manifest_received_at: u64,
        standings: Vec<Vec<u8>>,
        requested: &[u8],
        account: &[u8],
        received_at: u64,
        original: &[u8],
        derivation: &[u8],
        system_time: u64,
    ) -> Result<Vec<DerivedObject>> {
        let manifest_at = Some(manifest_received_at);
        let given = Given::read(Some(manifest), manifest_at, requested, account)?;
        let original = ContentId::from_bytes(original).map_err(|_| ErrorCode::InvalidInput)?;
        let received_at = UnixTime::from_secs(received_at);
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let answers = standings.iter().map(Vec::as_slice);
        let (id, account) = (&given.requested, &given.account);
        let (state, manifest) = (&mut inner.state, given.manifest);
        let (segments, manifest) = if is_story {
            let (story, manifest) = state.verify_story_draft(
                draft,
                manifest,
                answers,
                id,
                account,
                received_at,
                now,
            )?;
            let segments = match story.contents().content() {
                StoryContent::Video { video, .. } if video.original() == original => {
                    Some(MediaType::Mp4)
                }
                StoryContent::Video { .. } | StoryContent::Image { .. } | StoryContent::Text(_) => {
                    None
                }
            };
            (segments, manifest)
        } else {
            let (post, manifest) =
                state.verify_draft(draft, manifest, answers, id, account, received_at, now)?;
            (segments_of(post.contents().blocks(), original), manifest)
        };
        let (Some(segments), Some(manifest)) = (segments, manifest) else {
            return Err(ErrorCode::UnknownSource.into());
        };
        inner.playable(derivation, &manifest, (original, segments), now, now)
    }

    /// Verifies the `derivation` that the hub signed for `original`, 33 bytes, the
    /// video, or with `is_sound` the recording, of a draft that the members of the
    /// organisation `account`, 16 bytes, share, and returns what a player may load
    /// for it (storage section 9.2). Nobody signed the draft, so it verifies its upload
    /// list, `manifest`, alone. Pin the root key of `account` first.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an id of the wrong length,
    /// then the errors of posts section 10.3 for the list, then those of
    /// [`verify_derivation`](Self::verify_derivation) after its post.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of storage section 9.2"
    )]
    pub fn verify_shared_derivation(
        &self,
        manifest: &[u8],
        manifest_received_at: u64,
        standings: Vec<Vec<u8>>,
        account: &[u8],
        original: &[u8],
        is_sound: bool,
        derivation: &[u8],
        system_time: u64,
    ) -> Result<Vec<DerivedObject>> {
        let account = encoding::account(account)?;
        let original = ContentId::from_bytes(original).map_err(|_| ErrorCode::InvalidInput)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let manifest = inner.state.verify_upload_list(
            manifest,
            UnixTime::from_secs(manifest_received_at),
            standings.iter().map(Vec::as_slice),
            &account,
            (original, is_sound),
            now,
        )?;
        let segments = if is_sound {
            MediaType::AudioMp4
        } else {
            MediaType::Mp4
        };
        inner.playable(derivation, &manifest, (original, segments), now, now)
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

//! Signing stories (stories protocol, section 7).

use ws_protocol::post::{AspectRatio, ImageBlock, LanguageTag, TextBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{ContentId, Manifest, ObjectEntry, ProviderId, UnixTime};

use super::Session;
use crate::encoding::{self, base64url};
use crate::error::{ErrorCode, Result};
use crate::media::{self, DraftImage, DraftVideo};
use crate::{SignedManifest, SignedStory};

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Session {
    /// Builds and signs a text story (stories protocol, section 7) and
    /// returns the envelope, the story id and the JSON body of
    /// `PUT /stories/{story_id}`. `created_at` is the device's clock: the
    /// hub publishes the story only while its clock is less than 300
    /// seconds past it, so sign a story when it is sent and sign it anew
    /// after the hub refuses it with `expired`.
    ///
    /// The hub's publish rule (stories section 10, step 3) runs first, so
    /// a text the hub would refuse is not signed.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut),
    /// [`Malformed`](ErrorCode::Malformed) for an empty text, a text that
    /// breaks the format rule or a language tag that is not well-formed,
    /// [`OverLimit`](ErrorCode::OverLimit), the publish codes
    /// ([`TooLong`](ErrorCode::TooLong) for more than 5000 grapheme
    /// clusters), and the signing errors.
    pub fn sign_story(
        &self,
        text: &str,
        language: Option<String>,
        paid_partnership: bool,
        created_at: u64,
    ) -> Result<SignedStory> {
        let language = language.as_deref().map(LanguageTag::parse).transpose()?;
        let content = StoryContent::Text(TextBlock::new(text)?);
        let story = Story::new(self.account, UnixTime::from_secs(created_at), content)?
            .with_language(language)
            .with_paid_partnership(paid_partnership);
        self.signed_story(&story)
    }

    /// Signs the media manifest of one original for an image story at the
    /// provider `provider`, 32 bytes: the hub's hosted provider, from the
    /// grant. The manifest expires at `created_at` plus 86400 seconds
    /// (stories section 7.3), so the story's media end with the story.
    ///
    /// `image` names the one original. Sign once per story attempt, keep
    /// the envelope, and pass it to
    /// [`sign_image_story`](Self::sign_image_story). After an `expired`
    /// refusal, sign a new manifest and a new story.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut),
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a content id that is
    /// not 33 bytes, a provider id that is not 32 bytes, or a `created_at`
    /// at which the expiry overflows,
    /// [`Malformed`](ErrorCode::Malformed) for an aspect ratio other than
    /// 9:16, and the signing errors.
    pub fn sign_story_manifest(
        &self,
        image: &DraftImage,
        provider: &[u8],
        created_at: u64,
    ) -> Result<SignedManifest> {
        let (entry, block) = media::image_entry(image)?;
        require_story_ratio(&block)?;
        self.story_manifest(vec![entry], provider, created_at)
    }

    /// Signs the media manifest of a video and its poster for a video story,
    /// as [`sign_story_manifest`](Self::sign_story_manifest) does for an
    /// image. Pass it to [`sign_video_story`](Self::sign_video_story).
    ///
    /// # Errors
    ///
    /// Those of [`sign_story_manifest`](Self::sign_story_manifest), with
    /// [`AspectMismatch`](ErrorCode::AspectMismatch) for a video that no post
    /// may show either.
    pub fn sign_video_story_manifest(
        &self,
        video: &DraftVideo,
        provider: &[u8],
        created_at: u64,
    ) -> Result<SignedManifest> {
        let (entries, _) = media::video_entries(video)?;
        self.story_manifest(entries.to_vec(), provider, created_at)
    }

    /// Builds and signs an image story (stories protocol, section 7) and
    /// returns the envelope, the story id and the JSON body of
    /// `PUT /stories/{story_id}`.
    ///
    /// `manifest` is the envelope that
    /// [`sign_story_manifest`](Self::sign_story_manifest) of this session
    /// returned for the same original. It must have an expiry time and
    /// list exactly one original whose content id matches `image`.
    /// `created_at` is the device's clock.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut),
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an image whose
    /// content id is not 33 bytes, the envelope and verification errors
    /// of the manifest,
    /// [`ManifestMismatch`](ErrorCode::ManifestMismatch) for a manifest
    /// that does not list the image's original,
    /// [`LastingManifest`](ErrorCode::LastingManifest) for a manifest
    /// without an expiry time,
    /// [`Expired`](ErrorCode::Expired) for a manifest too old at
    /// `created_at`,
    /// [`Malformed`](ErrorCode::Malformed) for an aspect ratio other than
    /// 9:16, and the signing errors.
    pub fn sign_image_story(
        &self,
        image: &DraftImage,
        manifest: &[u8],
        language: Option<String>,
        paid_partnership: bool,
        created_at: u64,
    ) -> Result<SignedStory> {
        let (entry, image) = media::image_entry(image)?;
        require_story_ratio(&image)?;
        let of = |manifest| StoryContent::Image { manifest, image };
        self.media_story(
            &[entry],
            of,
            manifest,
            language,
            paid_partnership,
            created_at,
        )
    }

    /// Builds and signs a video story (stories protocol, section 7.4), as
    /// [`sign_image_story`](Self::sign_image_story) does for an image.
    /// `manifest` is the envelope
    /// [`sign_video_story_manifest`](Self::sign_video_story_manifest)
    /// returned for the same video.
    ///
    /// # Errors
    ///
    /// Those of [`sign_image_story`](Self::sign_image_story), with
    /// [`AspectMismatch`](ErrorCode::AspectMismatch) for a video that no post
    /// may show either.
    pub fn sign_video_story(
        &self,
        video: &DraftVideo,
        manifest: &[u8],
        language: Option<String>,
        paid_partnership: bool,
        created_at: u64,
    ) -> Result<SignedStory> {
        let (entries, video) = media::video_entries(video)?;
        let of = |manifest| StoryContent::Video { manifest, video };
        self.media_story(
            &entries,
            of,
            manifest,
            language,
            paid_partnership,
            created_at,
        )
    }
}

// Not for bindings: UniFFI exports every method of a block it is on.
impl Session {
    /// The manifest of `originals` at `provider`, which ends with the story.
    fn story_manifest(
        &self,
        originals: Vec<ObjectEntry>,
        provider: &[u8],
        created_at: u64,
    ) -> Result<SignedManifest> {
        let provider = ProviderId::from_bytes(encoding::array(provider)?);
        let expires_at = created_at
            .checked_add(ws_protocol::limits::STORY_LIFETIME_SECS)
            .filter(|&s| s < UnixTime::NEVER.as_secs())
            .ok_or(ErrorCode::InvalidInput)?;
        let manifest = Manifest::new(
            self.account,
            UnixTime::from_secs(created_at),
            media::at_provider(originals, provider)?,
        )?
        .with_expiry(UnixTime::from_secs(expires_at))?;
        self.signed_manifest(&manifest)
    }

    /// The story of what `content` makes of the id of `manifest`, which must
    /// list exactly `originals`.
    fn media_story(
        &self,
        originals: &[ObjectEntry],
        content: impl FnOnce(ContentId) -> StoryContent,
        manifest: &[u8],
        language: Option<String>,
        paid_partnership: bool,
        created_at: u64,
    ) -> Result<SignedStory> {
        let created_at = UnixTime::from_secs(created_at);
        let verified = self.own_manifest(manifest, created_at)?;
        if verified.contents().expires_at().is_none() {
            return Err(ErrorCode::LastingManifest.into());
        }
        if !media::lists_exactly(verified.contents(), originals) {
            return Err(ErrorCode::ManifestMismatch.into());
        }
        verified.contents().check_publishable(created_at)?;
        let language = language.as_deref().map(LanguageTag::parse).transpose()?;
        let story = Story::new(self.account, created_at, content(verified.id()))?
            .with_language(language)
            .with_paid_partnership(paid_partnership);
        self.signed_story(&story)
    }

    /// Signs `story` once it passes the hub's publish rule.
    fn signed_story(&self, story: &Story) -> Result<SignedStory> {
        story.check_publishable()?;
        let signed = self.with_key(|key| Ok(story.sign(key)?))?;
        let envelope = signed.as_bytes().to_vec();
        let id = signed.content_id();
        Ok(SignedStory {
            story_id: id.to_bytes().to_vec(),
            story_id_text: id.to_text(),
            body: format!("{{\"story\":\"{}\"}}", base64url(&envelope)),
            envelope,
        })
    }
}

/// Stories require a 9:16 image (stories section 7.2).
fn require_story_ratio(block: &ImageBlock) -> Result<()> {
    if block.aspect_ratio() != AspectRatio::Portrait9x16 {
        return Err(ErrorCode::Malformed.into());
    }
    Ok(())
}

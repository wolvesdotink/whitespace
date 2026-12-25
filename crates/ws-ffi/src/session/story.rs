//! Signing stories (stories protocol, section 7).

use ws_crypto::SymmetricKey;
use ws_protocol::post::{AspectRatio, ImageBlock, LanguageTag, TextBlock};
use ws_protocol::story::{self, MentionOpening, Story, StoryContent, WordsPlace};
use ws_protocol::{ContentId, Manifest, ObjectEntry, ProviderId, UnixTime};

use super::Session;
use crate::encoding::{self, base64url};
use crate::error::{ErrorCode, Result};
use crate::media::{self, DraftImage, DraftVideo};
use crate::{SignedManifest, SignedStory, StoryWords};

/// What a person adds to a story beside its content.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StoryDraft {
    /// A BCP 47 tag in lowercase, or `None`.
    pub language: Option<String>,
    /// Whether the story carries the paid-partnership label.
    pub paid_partnership: bool,
    /// Words on the picture. A text story takes none.
    pub words: Option<StoryWords>,
    /// The id of the account it mentions, 16 bytes.
    pub mention: Option<Vec<u8>>,
    /// Whether it is the draft of a part of a collaboration, which the other
    /// side approves (collaborations protocol, section 10). Then its manifest
    /// is one of [`Session::sign_manifest`], which lasts, and no hub publishes
    /// the story.
    pub for_approval: bool,
}

/// Why no story can carry `words`, or `None` if one can: what
/// [`Session::sign_image_story`] would refuse about them, for before anything
/// is uploaded.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn story_words_fault(words: &StoryWords) -> Option<ErrorCode> {
    let check = || -> Result<()> { Ok(protocol_words(words)?.check_publishable()?) };
    check().err().map(|error| error.code())
}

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
    /// breaks the format rule, a language tag that is not well-formed or a
    /// draft with words, [`InvalidInput`](ErrorCode::InvalidInput) for a
    /// mentioned account of the wrong length,
    /// [`OverLimit`](ErrorCode::OverLimit), the publish codes
    /// ([`TooLong`](ErrorCode::TooLong) for more than 5000 grapheme
    /// clusters), and the signing errors.
    pub fn sign_story(
        &self,
        text: &str,
        draft: &StoryDraft,
        created_at: u64,
    ) -> Result<SignedStory> {
        let content = StoryContent::Text(TextBlock::new(text)?);
        self.signed_story(content, draft, UnixTime::from_secs(created_at))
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
    /// without an expiry time, or
    /// [`ExpiringManifest`](ErrorCode::ExpiringManifest) for one with it if
    /// `draft` is for approval,
    /// [`Expired`](ErrorCode::Expired) for a manifest too old at
    /// `created_at`,
    /// [`Malformed`](ErrorCode::Malformed) for an aspect ratio other than
    /// 9:16, what [`story_words_fault`] finds, `InvalidInput` for a mentioned
    /// account of the wrong length, and the signing errors.
    pub fn sign_image_story(
        &self,
        image: &DraftImage,
        manifest: &[u8],
        draft: &StoryDraft,
        created_at: u64,
    ) -> Result<SignedStory> {
        let (entry, image) = media::image_entry(image)?;
        require_story_ratio(&image)?;
        let of = |manifest| StoryContent::Image { manifest, image };
        self.media_story(&[entry], of, manifest, draft, created_at)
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
        draft: &StoryDraft,
        created_at: u64,
    ) -> Result<SignedStory> {
        let (entries, video) = media::video_entries(video)?;
        let of = |manifest| StoryContent::Video { manifest, video };
        self.media_story(&entries, of, manifest, draft, created_at)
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
        draft: &StoryDraft,
        created_at: u64,
    ) -> Result<SignedStory> {
        let created_at = UnixTime::from_secs(created_at);
        let verified = self.own_manifest(manifest, created_at)?;
        match (verified.contents().expires_at(), draft.for_approval) {
            (None, false) => return Err(ErrorCode::LastingManifest.into()),
            (Some(_), true) => return Err(ErrorCode::ExpiringManifest.into()),
            _ => {}
        }
        if !media::lists_exactly(verified.contents(), originals) {
            return Err(ErrorCode::ManifestMismatch.into());
        }
        verified.contents().check_publishable(created_at)?;
        self.signed_story(content(verified.id()), draft, created_at)
    }

    /// Signs the story of `content` and `draft` once it passes the hub's
    /// publish rule. A mention takes a fresh opening key.
    fn signed_story(
        &self,
        content: StoryContent,
        draft: &StoryDraft,
        created_at: UnixTime,
    ) -> Result<SignedStory> {
        let language = draft.language.as_deref().map(LanguageTag::parse);
        let words = draft.words.as_ref().map(protocol_words).transpose()?;
        let mention = match &draft.mention {
            Some(account) => {
                let account = encoding::account(account)?;
                Some(MentionOpening::new(account, SymmetricKey::generate()?))
            }
            None => None,
        };
        let story = Story::new(self.account, created_at, content)?
            .with_language(language.transpose()?)
            .with_paid_partnership(draft.paid_partnership)
            .with_words(words)?
            .with_mention(mention.as_ref());
        story.check_publishable()?;
        let signed = self.with_key(|key| Ok(story.sign(key)?))?;
        let envelope = signed.as_bytes().to_vec();
        let id = signed.content_id();
        let opening = mention.map_or_else(String::new, |opening| {
            format!(",\"mention\":\"{}\"", base64url(&opening.to_bytes()))
        });
        Ok(SignedStory {
            story_id: id.to_bytes().to_vec(),
            story_id_text: id.to_text(),
            body: format!("{{\"story\":\"{}\"{opening}}}", base64url(&envelope)),
            envelope,
        })
    }
}

fn protocol_words(words: &StoryWords) -> Result<story::StoryWords> {
    let place = WordsPlace::from_code(words.place)?;
    Ok(story::StoryWords::new(place, &words.text)?)
}

/// Stories require a 9:16 image (stories section 7.2).
fn require_story_ratio(block: &ImageBlock) -> Result<()> {
    if block.aspect_ratio() != AspectRatio::Portrait9x16 {
        return Err(ErrorCode::Malformed.into());
    }
    Ok(())
}

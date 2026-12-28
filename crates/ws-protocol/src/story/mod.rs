//! The signed story format of Whitespace.
//!
//! This module is the reference implementation of
//! `docs/protocol/stories.md`. A story is one image or one video in the
//! 9:16 frame, or one text card, signed by one device key of the creator,
//! that a viewer shows for 24 hours from the time the hub published it. It
//! reuses the pieces of posts: the block layout, the text rules, the media
//! manifest an image or a video names, and the hub's [`Publication`] record,
//! whose post id field names the story id.
//!
//! The lifetime is [`STORY_LIFETIME_SECS`], counted from the publication
//! time the hub signed in the record, not from anything the creator's
//! device claims. The creator's created at only bounds how late the hub
//! may publish the story. A viewer stops showing a story the clock skew before
//! its end, so a viewer whose clock is behind by up to the skew never
//! shows it past its end.
//!
//! A viewer verifies the bytes it received with
//! [`DirectoryState::verify_published_story`](crate::directory::DirectoryState::verify_published_story),
//! the one entry point for a viewer, which follows section 9 of the
//! specification step by step with [`PublishedStory::verify_bytes`]. No
//! other call verifies a story for a viewer, so no viewer can run part of
//! the checks. The moderator of a case about a story reads it after its end
//! with
//! [`DirectoryState::verify_story_for_case`](crate::directory::DirectoryState::verify_story_for_case).
//! The hub verifies a story before it publishes it with
//! [`Signed::verify_for_publication`](crate::envelope::Signed), which runs
//! the same steps against the record it is about to sign.
//!
//! ```
//! use ws_crypto::{SignatureAlgorithm, SigningKey};
//! use ws_protocol::post::{DirectoryAnswers, KeyStatus, Publication, Receipts, TextBlock};
//! use ws_protocol::story::{PublishedStory, Story, StoryContent};
//! use ws_protocol::{AccountId, Error, UnixTime};
//!
//! let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let hub_media_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let account = AccountId::from_bytes([1; 16]);
//! let now = UnixTime::from_secs(1_800_000_000);
//!
//! // The composer signs a text story.
//! let content = StoryContent::Text(TextBlock::new("Off to the lake.")?);
//! let story = Story::new(account, now, content)?.sign(&device_key)?;
//!
//! // The hub publishes it and signs the record.
//! let record = Publication::new(story.content_id(), account, Receipts::new(now, None), now)?
//!     .sign(&hub_media_key)?;
//!
//! // The hub's own records of each key. A viewer uses
//! // `DirectoryState::verify_published_story` instead.
//! let directory = DirectoryAnswers::from_hub_records()
//!     .with_device_key(device_key.verifying_key(), account, KeyStatus::Active)
//!     .with_hub_media_key(hub_media_key.verifying_key(), KeyStatus::Active);
//! let verify = |at| {
//!     PublishedStory::verify_bytes(
//!         record.as_bytes(),
//!         story.as_bytes(),
//!         None,
//!         &directory,
//!         None,
//!         Some(&account),
//!         at,
//!     )
//! };
//! let shown = verify(now)?;
//! assert_eq!(shown.expires_at(), now.saturating_add(86_400));
//!
//! // A day later the same bytes no longer verify.
//! assert_eq!(verify(shown.expires_at()).err(), Some(Error::Expired));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What callers must still do
//!
//! - Show a story only with a verified record, and check
//!   [`PublishedStory::check_live`] again before each time they show a
//!   story they kept.
//! - Withhold a story when they hold two verified records for its id that
//!   conflict ([`VerifiedPublication::conflicts_with`]).
//! - Show only the originals the image or the video names, under the display and
//!   delisting rules of the storage protocol.
//! - On the hub, check the publish rules of section 10 of the
//!   specification ([`Story::check_publishable`] among them), and sign a
//!   record only for a story its account asked to publish in a signed
//!   request.

mod mention;
mod words;

use ws_crypto::SigningKey;

pub use mention::{MENTION_OPENING_LEN, MentionOpening};
pub use words::{StoryWords, WordsPlace};

use crate::{
    AccountId, ContentId, Error, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{
        MAX_ALT_TEXT_CLUSTERS, MAX_CLOCK_SKEW_SECS, MAX_POST_TEXT_CLUSTERS,
        MAX_STORY_PUBLISH_DELAY_SECS, STORY_LIFETIME_SECS,
    },
    manifest::VerifiedManifest,
    object::{Extension, read_extensions_beside, write_extensions},
    post::{
        AspectRatio, Block, DirectoryAnswers, ImageBlock, LanguageTag, Publication, PublishCode,
        Receipts, SignedPublication, TextBlock, VerifiedPublication, VideoBlock,
        payload::{check_media, read_language, write_language},
        text::check_publishable,
    },
};

/// The story payload version this crate reads and writes.
pub const STORY_VERSION: u8 = 1;

/// The critical extension type of [`StoryWords`].
const WORDS: u16 = 4;

/// The optional extension type of a mention's commitment.
const MENTION: u16 = 5;

/// What a story shows: one text card, or one image or one video in the 9:16
/// frame together with the manifest that lists it.
///
/// Every other block refuses the story with [`Error::UnsupportedBlock`]
/// when it is read, so a story never shows in part.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StoryContent {
    /// A text card.
    Text(TextBlock),
    /// One image, an original of the manifest with this manifest id.
    Image {
        /// The manifest id of the story's media manifest.
        manifest: ContentId,
        /// The image, in [`AspectRatio::Portrait9x16`].
        image: ImageBlock,
    },
    /// One video, which this manifest lists as an original, its poster too.
    Video {
        /// The manifest id of the story's media manifest.
        manifest: ContentId,
        /// The video, whose size matches [`AspectRatio::Portrait9x16`].
        video: VideoBlock,
    },
}

impl StoryContent {
    /// The manifest id of the story's media manifest, if it shows an image
    /// or a video.
    pub fn manifest(&self) -> Option<ContentId> {
        match self {
            Self::Text(_) => None,
            Self::Image { manifest, .. } | Self::Video { manifest, .. } => Some(*manifest),
        }
    }

    /// Whether what it shows fills the frame of a story.
    fn fits_frame(&self) -> bool {
        match self {
            Self::Text(_) => true,
            Self::Image { image, .. } => image.aspect_ratio() == AspectRatio::Portrait9x16,
            Self::Video { video, .. } => {
                let [width, height] = video.size().map(|side| u32::from(side.get()));
                AspectRatio::Portrait9x16.matches(width, height)
            }
        }
    }

    /// The block it is in the payload.
    pub fn block(&self) -> Block {
        match self {
            Self::Text(text) => Block::Text(text.clone()),
            Self::Image { image, .. } => Block::Image(image.clone()),
            Self::Video { video, .. } => Block::Video(video.clone()),
        }
    }
}

/// A story, signed by one device key of the creator. Section 7 of the
/// specification.
///
/// What a valid story says: the holder of that device key chose exactly
/// this content, for this account, in this language, with or without the
/// paid-partnership label, and claims to have done so at the creation
/// time by its own clock. When it ends is not the creator's to say: it
/// follows from the hub's publication record.
///
/// A story carries no counts, no styling and nothing that asks for
/// engagement.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Story {
    account: AccountId,
    created_at: UnixTime,
    language: Option<LanguageTag>,
    paid_partnership: bool,
    content: StoryContent,
    words: Option<StoryWords>,
    mention: Option<[u8; 32]>,
    extensions: Vec<Extension>,
}

/// A story envelope that has not been verified.
pub type SignedStory = Signed<Story>;

/// A story whose signature and payload verified.
pub type VerifiedStory = Verified<Story>;

/// A story a viewer may show until [`PublishedStory::expires_at`] less
/// the clock skew: its verified publication record, the verified story,
/// and its verified manifest, if it shows an image or a video.
#[derive(Debug, Clone)]
pub struct PublishedStory {
    publication: VerifiedPublication,
    story: VerifiedStory,
    manifest: Option<VerifiedManifest>,
}

impl Story {
    /// Builds a story with no language, no paid-partnership label and no
    /// extensions.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `content` is an image or a video in another
    /// aspect ratio than 9:16.
    pub fn new(
        account: AccountId,
        created_at: UnixTime,
        content: StoryContent,
    ) -> Result<Self, Error> {
        if !content.fits_frame() {
            return Err(Error::Malformed);
        }
        Ok(Self {
            account,
            created_at,
            language: None,
            paid_partnership: false,
            content,
            words: None,
            mention: None,
            extensions: Vec::new(),
        })
    }

    /// Sets the language of the text or the alt text.
    #[must_use]
    pub fn with_language(mut self, language: Option<LanguageTag>) -> Self {
        self.language = language;
        self
    }

    /// Sets or clears the paid-partnership label.
    #[must_use]
    pub fn with_paid_partnership(mut self, paid_partnership: bool) -> Self {
        self.paid_partnership = paid_partnership;
        self
    }

    /// Puts `words` on the picture.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a text card, which has no picture.
    pub fn with_words(mut self, words: Option<StoryWords>) -> Result<Self, Error> {
        if words.is_some() && matches!(self.content, StoryContent::Text(_)) {
            return Err(Error::Malformed);
        }
        self.words = words;
        Ok(self)
    }

    /// Commits to the mention that `opening` opens. The opening goes to the
    /// hub beside the story, which does not hold it.
    #[must_use]
    pub fn with_mention(mut self, opening: Option<&MentionOpening>) -> Self {
        self.mention = opening.map(MentionOpening::commitment);
        self
    }

    /// The account that publishes the story.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// When the creator's device signed the story, by its own clock. It
    /// decides nothing about when the story ends.
    pub fn created_at(&self) -> UnixTime {
        self.created_at
    }

    /// The language of the text or the alt text, if the creator's app set
    /// one.
    pub fn language(&self) -> Option<&LanguageTag> {
        self.language.as_ref()
    }

    /// Whether the story carries the paid-partnership label.
    pub fn paid_partnership(&self) -> bool {
        self.paid_partnership
    }

    /// What the story shows.
    pub fn content(&self) -> &StoryContent {
        &self.content
    }

    /// The words on the picture, if there are any.
    pub fn words(&self) -> Option<&StoryWords> {
        self.words.as_ref()
    }

    /// Everything the story says in words: its text or the description of its
    /// image or video, then the words on the picture.
    pub fn said(&self) -> Vec<String> {
        let words = self.words.iter().map(|words| words.text().to_owned());
        self.content.block().said().chain(words).collect()
    }

    /// Whether this story shows what `draft` shows: the same account, block,
    /// words, language and label, and both or neither with a mention. Whom each
    /// mentions only its opening says. The times, the manifests and the
    /// extensions that this version does not know may differ.
    pub fn shows_the_same(&self, draft: &Self) -> bool {
        let shown = |story: &Self| {
            (
                story.account,
                story.content.block(),
                story.words.clone(),
                story.language.clone(),
                story.paid_partnership,
                story.has_mention(),
            )
        };
        shown(self) == shown(draft)
    }

    /// Whether the story mentions an account. A viewer that has no opening for
    /// it says nothing of the mention.
    pub fn has_mention(&self) -> bool {
        self.mention.is_some()
    }

    /// The account the story mentions, if `opening`, as the hub gave it beside
    /// the story, opens its commitment. `None` for any other opening, which is
    /// no error: a hub can always leave the opening out.
    pub fn mentioned(&self, opening: &[u8]) -> Option<AccountId> {
        let opening = MentionOpening::from_bytes(opening).ok()?;
        // Both sides of the comparison are public to whoever can time it.
        (self.mention == Some(opening.commitment())).then(|| opening.account())
    }

    /// The manifest id of the story's media manifest, as
    /// [`StoryContent::manifest`] gives it.
    pub fn manifest(&self) -> Option<ContentId> {
        self.content.manifest()
    }

    /// The extensions of types this version does not know, sorted by type. Every
    /// one is optional: a reader
    /// refuses a story with a critical extension it does not know.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// The unsigned payload bytes, as they appear inside the envelope.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] if the payload is longer than
    /// [`MAX_PAYLOAD_LEN`](crate::limits::MAX_PAYLOAD_LEN).
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }

    /// Checks step 3 of section 10 of the specification, which the hub
    /// runs on a story that verified: the publish rule of the posts
    /// specification (section 9.1) on the text or the alt text, then
    /// [`PublishCode::TooLong`] for a text of more than
    /// [`MAX_POST_TEXT_CLUSTERS`] or an alt text of more than
    /// [`MAX_ALT_TEXT_CLUSTERS`] grapheme clusters (posts section 9.5). Then
    /// [`StoryWords::check_publishable`].
    ///
    /// A viewer never calls it: the rule depends on the Unicode version,
    /// and a viewer shows every story that verifies.
    ///
    /// # Errors
    ///
    /// The first rule that fails.
    pub fn check_publishable(&self) -> Result<(), PublishCode> {
        let (text, limit) = match &self.content {
            StoryContent::Text(text) => (Some(text.text()), MAX_POST_TEXT_CLUSTERS),
            StoryContent::Image { image, .. } => (image.alt_text(), MAX_ALT_TEXT_CLUSTERS),
            StoryContent::Video { video, .. } => (video.alt_text(), MAX_ALT_TEXT_CLUSTERS),
        };
        if text
            .map(check_publishable)
            .transpose()?
            .is_some_and(|clusters| clusters > limit)
        {
            return Err(PublishCode::TooLong);
        }
        self.words().map_or(Ok(()), StoryWords::check_publishable)
    }

    /// Signs the story with a creator device key.
    ///
    /// # Errors
    ///
    /// As for [`Post::sign`](crate::post::Post::sign).
    pub fn sign(&self, key: &SigningKey) -> Result<SignedStory, Error> {
        envelope::sign(self, key)
    }
}

impl Sealed for Story {}

impl Codec for Story {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(STORY_VERSION);
        w.bytes(self.account.as_bytes());
        w.u64(self.created_at.as_secs());
        write_language(self.language.as_ref(), w)?;
        w.u8(u8::from(self.paid_partnership));
        match self.manifest() {
            None => w.u8(0),
            Some(manifest) => {
                w.u8(1);
                manifest.write(w);
            }
        }
        self.content.block().write(w)?;
        let mut extensions = self.extensions.clone();
        if let Some(words) = &self.words {
            extensions.push(Extension::of_known_type(WORDS, &words.to_value()));
        }
        if let Some(commitment) = &self.mention {
            extensions.push(Extension::of_known_type(MENTION, commitment));
        }
        extensions.sort_by_key(Extension::kind);
        write_extensions(&extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != STORY_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let created_at = UnixTime::from_secs(r.u64()?);
        let language = read_language(&mut r)?;
        let paid_partnership = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Malformed),
        };
        let manifest = match r.u8()? {
            0 => None,
            1 => Some(ContentId::read(&mut r)?),
            _ => return Err(Error::Malformed),
        };
        let content = match (Block::read(&mut r)?, manifest) {
            (Block::Unsupported(_) | Block::Audio(_), _) => return Err(Error::UnsupportedBlock),
            (Block::Text(text), None) => StoryContent::Text(text),
            (Block::Image(image), Some(manifest)) => StoryContent::Image { manifest, image },
            (Block::Video(video), Some(manifest)) => StoryContent::Video { manifest, video },
            (Block::Text(_), Some(_)) | (Block::Image(_) | Block::Video(_), None) => {
                return Err(Error::Malformed);
            }
        };
        if !content.fits_frame() {
            return Err(Error::Malformed);
        }
        let mut story = Self {
            account,
            created_at,
            language,
            paid_partnership,
            content,
            words: None,
            mention: None,
            extensions: Vec::new(),
        };
        for extension in read_extensions_beside(&mut r, &[WORDS])? {
            let value = extension.value();
            match extension.kind() {
                WORDS => story = story.with_words(Some(StoryWords::read(value)?))?,
                MENTION => {
                    let commitment = value.try_into().map_err(|_| Error::Malformed)?;
                    story.mention = Some(commitment);
                }
                _ => story.extensions.push(extension),
            }
        }
        r.finish()?;
        Ok(story)
    }
}

impl Structure for Story {
    const STRUCTURE_TYPE: StructureType = StructureType::Story;
}

impl PublishedStory {
    /// The hub's publication record of the story.
    pub fn publication(&self) -> &VerifiedPublication {
        &self.publication
    }

    /// The story.
    pub fn story(&self) -> &Story {
        self.story.contents()
    }

    /// The story id: the content id of the story envelope.
    pub fn id(&self) -> ContentId {
        self.story.content_id()
    }

    /// The story's manifest, verified at the time given, if it shows an
    /// image or a video.
    pub fn manifest(&self) -> Option<&VerifiedManifest> {
        self.manifest.as_ref()
    }

    /// When the story ends: the publication time of its record plus
    /// [`STORY_LIFETIME_SECS`]. For a story whose manifest expires so
    /// early that it stops verifying while the story would still show, it
    /// is the clock skew after the moment the manifest stops verifying, so
    /// that the rule of [`check_live`](Self::check_live) stops at that
    /// moment too.
    pub fn expires_at(&self) -> UnixTime {
        let end = expires_at(self.publication.contents());
        let media = self.manifest.as_ref();
        match media.and_then(|manifest| manifest.contents().expires_at()) {
            Some(at) => end.min(at.saturating_add(2 * MAX_CLOCK_SKEW_SECS)),
            None => end,
        }
    }

    /// Checks that the story may still be shown at `now`, one reading of
    /// the viewer's directory time floor: `now` plus the clock skew is
    /// before [`expires_at`](Self::expires_at). Section 8 of the
    /// specification.
    ///
    /// # Errors
    ///
    /// [`Error::Expired`] otherwise.
    pub fn check_live(&self, now: UnixTime) -> Result<(), Error> {
        check_live(self.expires_at(), now)
    }

    /// Verifies a story for a viewer from the bytes it received: the
    /// publication record, the story envelope and, for an image or a video, the
    /// manifest envelope. All of section 9 of the specification, in its
    /// order, and the only way to verify a story that is to be shown as
    /// live.
    ///
    /// `requested_story` and `requested_account` are what the viewer asked
    /// the hub for: a story id, the stories of an account, both or
    /// neither.
    ///
    /// # What the caller must have checked
    ///
    /// `directory` comes from the trusted path
    /// [`DirectoryAnswers::from_hub_records`], and every answer in it holds
    /// at `now`. A viewer calls
    /// [`DirectoryState::verify_published_story`](crate::directory::DirectoryState::verify_published_story)
    /// instead, which resolves the answers from signed directory answers at
    /// the same `now`. For a viewer, `now` is one reading of its directory
    /// time floor.
    ///
    /// # Errors
    ///
    /// The first check of section 9 that fails, in this order:
    ///
    /// 1. The record: as for [`SignedPublication::verify`].
    /// 2. [`Error::Expired`] if the story ended by `now`, as
    ///    [`check_live`](Self::check_live) says.
    /// 3. What the viewer asked for: as for
    ///    [`VerifiedPublication::check_requested`].
    /// 4. [`Error::PublicationMismatch`] if the content id of the story
    ///    bytes is not the record's post id, then the envelope parse
    ///    errors of [`Signed::from_bytes`].
    /// 5. [`Error::WrongSigner`] if `directory` lists no device key for the
    ///    envelope's signer key id, the key acts for another account than
    ///    the record's, or the hub recorded its revocation at or before the
    ///    record's receipt time.
    /// 6. The envelope errors ([`Error::WrongStructureType`],
    ///    [`Error::UnsupportedAlgorithm`], [`Error::BadSignature`]) and the
    ///    payload errors of section 7, among them
    ///    [`Error::UnsupportedBlock`].
    /// 7. [`Error::WrongAccount`] if the story names another account than
    ///    the record.
    /// 8. [`Error::PublicationMismatch`] if the record names another
    ///    manifest than the story, or names one for a text story, or none
    ///    for an image or a video.
    /// 9. [`Error::NotYetValid`] if created at is more than the clock skew
    ///    after `now`.
    /// 10. [`Error::Expired`] if the record's publication time is
    ///     [`MAX_STORY_PUBLISH_DELAY_SECS`] or more after created at.
    /// 11. The media checks of section 10.3 of the posts specification,
    ///     with [`Error::LastingManifest`] for a manifest without an
    ///     expiry time.
    pub fn verify_bytes(
        record: &[u8],
        story: &[u8],
        manifest: Option<&[u8]>,
        directory: &DirectoryAnswers<'_>,
        requested_story: Option<&ContentId>,
        requested_account: Option<&AccountId>,
        now: UnixTime,
    ) -> Result<Self, Error> {
        let requested = (requested_story, requested_account);
        Self::verify(record, story, manifest, directory, requested, now, |_| now)
    }

    /// As [`verify_bytes`](Self::verify_bytes), for the moderator of a case
    /// about the story, who reads it after its end too (section 3.2 of
    /// `docs/protocol/moderation.md`): the story's end and the manifest's
    /// times are checked at the record's publication time, every other
    /// time at `now`. What it answers may have ended, so it never goes to
    /// a reader.
    ///
    /// # Errors
    ///
    /// As [`verify_bytes`](Self::verify_bytes), but never
    /// [`Error::Expired`] for a story that ended after its publication.
    pub fn verify_bytes_for_case(
        record: &[u8],
        story: &[u8],
        manifest: Option<&[u8]>,
        directory: &DirectoryAnswers<'_>,
        requested_story: Option<&ContentId>,
        requested_account: Option<&AccountId>,
        now: UnixTime,
    ) -> Result<Self, Error> {
        let requested = (requested_story, requested_account);
        Self::verify(
            record,
            story,
            manifest,
            directory,
            requested,
            now,
            Publication::published_at,
        )
    }

    /// Section 9 of the specification at `now`, with the story's end and
    /// its manifest checked at the time `live_at` gives for the verified
    /// record.
    fn verify(
        record: &[u8],
        story: &[u8],
        manifest: Option<&[u8]>,
        directory: &DirectoryAnswers<'_>,
        requested: (Option<&ContentId>, Option<&AccountId>),
        now: UnixTime,
        live_at: impl FnOnce(&Publication) -> UnixTime,
    ) -> Result<Self, Error> {
        let publication = SignedPublication::from_bytes(record)?.verify(directory, now)?;
        let fields = publication.contents();
        let live_at = live_at(fields);
        check_live(expires_at(fields), live_at)?;
        publication.check_requested(requested.0, requested.1)?;
        if ContentId::of(story) != fields.post() {
            return Err(Error::PublicationMismatch);
        }
        let (story, manifest) = verify_story(
            &SignedStory::from_bytes(story)?,
            fields,
            directory,
            manifest,
            true,
            now,
            live_at,
        )?;
        Ok(Self {
            story,
            publication,
            manifest,
        })
    }
}

impl Signed<Story> {
    /// What the story's payload shows, read without checking the signature
    /// or the signer.
    ///
    /// For a hub that looks up the manifest the story names before it
    /// verifies, or reads a story it verified and stored. Nothing else may
    /// rest on this answer.
    ///
    /// # Errors
    ///
    /// [`Error::WrongStructureType`], [`Error::UnsupportedAlgorithm`] and
    /// the payload errors of section 7.
    pub fn unverified_content(&self) -> Result<StoryContent, Error> {
        Ok(envelope::read_unverified(self)?.content)
    }

    /// The account the story names, read without checking the signature or
    /// the signer: a hub asks with it whether the caller may publish for that
    /// account, then verifies against it. Nothing else may rest on it.
    ///
    /// # Errors
    ///
    /// Those of [`unverified_content`](Self::unverified_content).
    pub fn unverified_account(&self) -> Result<AccountId, Error> {
        Ok(envelope::read_unverified(self)?.account)
    }

    /// Step 1 of section 10 of the specification, for the hub before it
    /// publishes the story: steps 5 to 12 of section 9, with the
    /// publication request's `account` in place of the record's, the
    /// receipt times the hub records for the story and its manifest in
    /// `receipts`, the publication time `published_at` it is about to
    /// sign, `directory` from
    /// [`DirectoryAnswers::from_hub_records`] with its own record of each
    /// signing key, and its own clock as `now`.
    ///
    /// The hub then runs the rest of section 10, among them
    /// [`Story::check_publishable`], and signs the record.
    ///
    /// # Errors
    ///
    /// As steps 5 to 11 of [`PublishedStory::verify_bytes`].
    pub fn verify_for_publication(
        &self,
        directory: &DirectoryAnswers<'_>,
        account: AccountId,
        receipts: Receipts,
        published_at: UnixTime,
        manifest: Option<&[u8]>,
        now: UnixTime,
    ) -> Result<(VerifiedStory, Option<VerifiedManifest>), Error> {
        let fields = Publication::new(self.content_id(), account, receipts, published_at)?;
        verify_story(self, &fields, directory, manifest, true, now, now)
    }

    /// Verifies a story that is a draft: the draft of a part of a collaboration,
    /// section 10 of `docs/protocol/collaborations.md`. It names a manifest
    /// without an expiry time, so that its media outlive the days the other side
    /// has to answer, and no hub publishes it.
    ///
    /// # Errors
    ///
    /// As steps 5 to 11 of [`PublishedStory::verify_bytes`], with the receipt
    /// time in place of the publication time, and
    /// [`Error::ExpiringManifest`] in place of [`Error::LastingManifest`].
    pub fn verify_draft(
        &self,
        directory: &DirectoryAnswers<'_>,
        account: AccountId,
        receipts: Receipts,
        manifest: Option<&[u8]>,
        now: UnixTime,
    ) -> Result<(VerifiedStory, Option<VerifiedManifest>), Error> {
        let received_at = receipts.post();
        let fields = Publication::new(self.content_id(), account, receipts, received_at)?;
        verify_story(self, &fields, directory, manifest, false, now, now)
    }
}

/// Steps 5 to 12 of section 9 on `signed`, against the record `fields`, at
/// `now`, with the manifest verified at `media_at`, which `expires` or lasts.
fn verify_story(
    signed: &SignedStory,
    fields: &Publication,
    directory: &DirectoryAnswers<'_>,
    manifest: Option<&[u8]>,
    expires: bool,
    now: UnixTime,
    media_at: UnixTime,
) -> Result<(VerifiedStory, Option<VerifiedManifest>), Error> {
    let signer = directory
        .device_key(&signed.signer_key_id())
        .ok_or(Error::WrongSigner)?;
    if signer.account() != fields.account() {
        return Err(Error::WrongSigner);
    }
    signer.check_received(fields.received_at())?;
    let contents = envelope::open_with(signed, Ok(signer.key()))?;
    if contents.account != fields.account() {
        return Err(Error::WrongAccount);
    }
    let received_manifest = fields.manifest();
    if received_manifest.map(|(id, _)| id) != contents.manifest() {
        return Err(Error::PublicationMismatch);
    }
    check_not_future(contents.created_at, now)?;
    // The hub publishes a story only while it is fresh, so a record
    // signed again with a later publication time cannot keep it live.
    if fields.published_at()
        >= contents
            .created_at
            .saturating_add(MAX_STORY_PUBLISH_DELAY_SECS)
    {
        return Err(Error::Expired);
    }
    let manifest = check_media(
        contents.manifest(),
        contents.account,
        contents.content.block().originals(),
        expires,
        directory,
        manifest,
        received_manifest.map(|(_, at)| at),
        media_at,
    )?;
    Ok((Verified::new(signed.clone(), contents), manifest))
}

fn expires_at(record: &Publication) -> UnixTime {
    record.published_at().saturating_add(STORY_LIFETIME_SECS)
}

fn check_live(end: UnixTime, now: UnixTime) -> Result<(), Error> {
    if now.saturating_add(MAX_CLOCK_SKEW_SECS) >= end {
        return Err(Error::Expired);
    }
    Ok(())
}

impl Signed<Story> {
    /// The story, read from an envelope without checking its signature. Only for
    /// a hub that verified these exact bytes when it accepted the story and reads
    /// them back from its own storage.
    ///
    /// # Errors
    ///
    /// Those of [`unverified_content`](Self::unverified_content).
    pub fn read_stored(&self) -> Result<Story, Error> {
        envelope::read_unverified(self)
    }
}

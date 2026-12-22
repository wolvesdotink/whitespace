//! Posts with images: the draft a device signs from, the checks it runs
//! before anything leaves the device, and the check of downloaded bytes.
//!
//! A [`PostDraft`] is the one input of both signatures a post with images
//! needs: [`Session::sign_manifest`](crate::Session::sign_manifest) signs
//! the media manifest of its originals, and
//! [`Session::sign_post`](crate::Session::sign_post) signs the post that
//! names that manifest. [`check_post_draft`] runs the same checks without
//! a key, so an app learns every fault it can know before it uploads a
//! byte.

use std::sync::{Mutex, PoisonError};

use ws_protocol::post::{AspectRatio, Block, ImageBlock, LanguageTag, Post, TextBlock};
use ws_protocol::{
    AccountId, ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, ObjectVerifier, ProviderId,
    UnixTime,
};

use crate::error::{ClientError, ErrorCode, Result};

/// The image media types the hub's scan reads: JPEG, PNG and WebP, by
/// their codes of storage section 6.3. The hub refuses a manifest with any
/// other original with `media_type_not_supported`. A test in `ws-api`
/// holds this list to the media module's.
pub const HUB_IMAGE_TYPES: [u16; 3] = [1, 2, 3];

/// The most bytes of an original the hub's scan reads: 64 MiB. The scan
/// refuses a larger one with `image_over_limit` after its upload, so the
/// draft check refuses it before. A test in `ws-api` holds this and
/// [`HUB_IMAGE_MAX_PIXELS`] to the scanner's limits.
pub const HUB_IMAGE_MAX_BYTES: u64 = 64 << 20;

/// The most pixels of an original, width times height, the hub's scan
/// reads: 2^26. The scan also refuses a side longer than 16384 pixels, but
/// within the ratios of posts section 7.3 this limit binds first: the
/// longest side within 2^26 pixels is 10922, at 16:9.
pub const HUB_IMAGE_MAX_PIXELS: u64 = 1 << 26;

/// Whether the hub accepts an original of the media type `code`.
pub fn hub_accepts_media_type(code: u16) -> bool {
    HUB_IMAGE_TYPES.contains(&code)
}

/// The media type code of storage section 6.3 for the MIME type `mime`,
/// such as 1 for `image/jpeg`, or `None` for one the protocol does not
/// name.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn media_type_code(mime: &str) -> Option<u16> {
    (1..=u16::from(u8::MAX)).find(|code| media_type_mime(*code).as_deref() == Some(mime))
}

/// The MIME type of the media type `code`, or `None` for a code this
/// version does not know.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn media_type_mime(code: u16) -> Option<String> {
    MediaType::from_code(code)
        .ok()
        .and_then(MediaType::mime)
        .map(str::to_owned)
}

/// One image of a draft: the original's bytes described, its pixel size
/// and how the post shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DraftImage {
    /// The content id of the original, 33 bytes.
    pub content_id: Vec<u8>,
    /// The original's size in bytes.
    pub size: u64,
    /// The media type code of storage section 6.3.
    pub media_type: u16,
    /// The width in pixels as the image is shown, after its orientation.
    pub width: u32,
    /// The height in pixels as the image is shown, after its orientation.
    pub height: u32,
    /// The aspect ratio code of posts section 7.3 the block shows the
    /// image in. It must match `width` and `height` by posts section 10.5.
    pub aspect_ratio: u8,
    /// The alt text, empty for none.
    pub alt_text: String,
}

/// One block of a draft.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DraftBlock {
    /// A text block. The text must already be what the user means to
    /// publish, in NFC and trimmed.
    Text {
        /// The text.
        text: String,
    },
    /// An image block.
    Image {
        /// The image.
        image: DraftImage,
    },
}

/// What a person means to publish: blocks in order, the language of the
/// text and the label.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PostDraft {
    /// The blocks, 1 to 32.
    pub blocks: Vec<DraftBlock>,
    /// A BCP 47 tag in lowercase, or `None`.
    pub language: Option<String>,
    /// Whether the post carries the paid-partnership label (posts section 13).
    pub paid_partnership: bool,
}

impl PostDraft {
    /// A draft of one text block, without the label.
    pub fn text(text: &str, language: Option<String>) -> Self {
        Self {
            blocks: vec![DraftBlock::Text { text: text.into() }],
            language,
            paid_partnership: false,
        }
    }
}

/// Why a draft cannot be published: the code, and the block at fault if
/// one is, counted from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DraftFault {
    /// The code.
    pub code: ErrorCode,
    /// The index of the block at fault, or `None` for the post as a whole.
    pub block: Option<u32>,
}

impl DraftFault {
    fn at(block: usize) -> impl Fn(ClientError) -> Self {
        move |error| Self {
            code: error.code(),
            block: u32::try_from(block).ok(),
        }
    }

    fn whole(error: impl Into<ClientError>) -> Self {
        Self {
            code: error.into().code(),
            block: None,
        }
    }
}

impl From<DraftFault> for ClientError {
    fn from(fault: DraftFault) -> Self {
        Self::new(fault.code)
    }
}

/// Checks a draft the way signing it would, without a key: every fault a
/// device can know before it uploads, in block order. `None` if the draft
/// can be signed.
///
/// The checks, in this order:
///
/// 1. The block count: [`Malformed`](ErrorCode::Malformed) for none,
///    [`OverLimit`](ErrorCode::OverLimit) for more than 32. Then the
///    language tag.
/// 2. Each block in order. A text block: the text construction rules. An
///    image block: [`InvalidInput`](ErrorCode::InvalidInput) for a content
///    id that is not 33 bytes, an unknown aspect ratio code or a pixel size
///    of 0; [`Malformed`](ErrorCode::Malformed) for media type 0 or an
///    original an earlier block shows,
///    [`UnknownMediaType`](ErrorCode::UnknownMediaType) for one this
///    version does not know and [`MediaMismatch`](ErrorCode::MediaMismatch)
///    for one that is not an image; [`MediaTypeNotSupported`](ErrorCode::MediaTypeNotSupported)
///    for one the hub does not scan ([`HUB_IMAGE_TYPES`]);
///    [`AspectMismatch`](ErrorCode::AspectMismatch) if the pixel size does
///    not match the ratio (posts section 10.5); the size rules of storage
///    section 6.2; [`OverLimit`](ErrorCode::OverLimit) for an original the
///    hub's scan would refuse as too large ([`HUB_IMAGE_MAX_BYTES`],
///    [`HUB_IMAGE_MAX_PIXELS`]); the alt text construction rules.
/// 3. The publish rules of posts section 12, with the block at fault:
///    the text rules of each block, [`TooLong`](ErrorCode::TooLong) for an
///    alt text of more than 1500 grapheme clusters or all text together of
///    more than 5000.
///
/// With at most 32 blocks, each showing its own original, the manifest
/// stays below its limit of 64 objects.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn check_post_draft(draft: &PostDraft) -> Option<DraftFault> {
    build(
        draft,
        AccountId::from_bytes([0; 16]),
        UnixTime::from_secs(0),
        None,
    )
    .err()
}

/// A draft turned into protocol values: the originals a manifest lists,
/// the blocks and the language.
pub(crate) struct Built {
    pub(crate) originals: Vec<ObjectEntry>,
    pub(crate) post: Post,
}

/// Builds the post of `draft` for `account`, naming `manifest` if the
/// draft has images. Without a manifest id it names a stand-in, for the
/// checks alone.
pub(crate) fn build(
    draft: &PostDraft,
    account: AccountId,
    created_at: UnixTime,
    manifest: Option<(ContentId, &Manifest)>,
) -> core::result::Result<Built, DraftFault> {
    match draft.blocks.len() {
        0 => return Err(DraftFault::whole(ErrorCode::Malformed)),
        n if n > ws_protocol::limits::MAX_POST_BLOCKS => {
            return Err(DraftFault::whole(ErrorCode::OverLimit));
        }
        _ => {}
    }
    let language = draft
        .language
        .as_deref()
        .map(LanguageTag::parse)
        .transpose()
        .map_err(DraftFault::whole)?;
    let mut originals: Vec<ObjectEntry> = Vec::new();
    let mut blocks = Vec::with_capacity(draft.blocks.len());
    for (i, block) in draft.blocks.iter().enumerate() {
        let block = match block {
            DraftBlock::Text { text } => {
                Block::Text(TextBlock::new(text).map_err(|e| DraftFault::at(i)(e.into()))?)
            }
            DraftBlock::Image { image } => {
                let (entry, block) = image_entry(image).map_err(DraftFault::at(i))?;
                // Posts section 7.3: each original shows in one block.
                if originals.iter().any(|o| o.id() == entry.id()) {
                    return Err(DraftFault::at(i)(ErrorCode::Malformed.into()));
                }
                originals.push(entry);
                Block::Image(block)
            }
        };
        blocks.push(block);
    }
    let stand_in;
    let manifest = match manifest {
        Some(given) => Some(given),
        None if originals.is_empty() => None,
        None => {
            stand_in =
                Manifest::new(account, created_at, originals.clone()).map_err(DraftFault::whole)?;
            Some((ContentId::of(&[]), &stand_in))
        }
    };
    let post = Post::new(account, created_at, manifest.map(|(id, _)| id), blocks)
        .map_err(DraftFault::whole)?
        .with_language(language)
        .with_paid_partnership(draft.paid_partnership);
    post.check_publishable(manifest.map(|(_, m)| m))
        .map_err(|e| DraftFault {
            code: ClientError::from(e).code(),
            block: e.block().and_then(|b| u32::try_from(b).ok()),
        })?;
    Ok(Built { originals, post })
}

/// One original of `image`: the manifest entry and the block.
pub(crate) fn image_entry(image: &DraftImage) -> Result<(ObjectEntry, ImageBlock)> {
    let id = ContentId::from_bytes(&image.content_id).map_err(|_| ErrorCode::InvalidInput)?;
    let media_type = MediaType::from_code(image.media_type)?;
    if !media_type.is_known() {
        return Err(ErrorCode::UnknownMediaType.into());
    }
    if !media_type.is_image() {
        return Err(ErrorCode::MediaMismatch.into());
    }
    if !hub_accepts_media_type(image.media_type) {
        return Err(ErrorCode::MediaTypeNotSupported.into());
    }
    let ratio = AspectRatio::from_code(image.aspect_ratio)
        .ok()
        .flatten()
        .ok_or(ErrorCode::InvalidInput)?;
    if image.width == 0 || image.height == 0 {
        return Err(ErrorCode::InvalidInput.into());
    }
    if !ratio.matches(image.width, image.height) {
        return Err(ErrorCode::AspectMismatch.into());
    }
    let entry = ObjectEntry::new(id, image.size, media_type, ObjectRole::Original, Vec::new())?;
    if image.size > HUB_IMAGE_MAX_BYTES
        || u64::from(image.width).saturating_mul(u64::from(image.height)) > HUB_IMAGE_MAX_PIXELS
    {
        return Err(ErrorCode::OverLimit.into());
    }
    let block = ImageBlock::new(id, ratio, &image.alt_text)?;
    Ok((entry, block))
}

/// The originals of `built` with `provider` as their one location, for a
/// manifest.
pub(crate) fn at_provider(
    originals: Vec<ObjectEntry>,
    provider: ProviderId,
) -> Result<Vec<ObjectEntry>> {
    originals
        .into_iter()
        .map(|o| {
            Ok(ObjectEntry::new(
                o.id(),
                o.size(),
                o.media_type(),
                o.role(),
                vec![provider],
            )?)
        })
        .collect()
}

/// Whether `manifest` lists exactly the originals of `originals`, in any
/// order and at any location.
pub(crate) fn lists_exactly(manifest: &Manifest, originals: &[ObjectEntry]) -> bool {
    manifest.objects().len() == originals.len()
        && originals.iter().all(|o| {
            manifest.object(&o.id()).is_some_and(|m| {
                m.size() == o.size() && m.media_type() == o.media_type() && m.role() == o.role()
            })
        })
}

/// Checks downloaded bytes against the content id and size a verified
/// manifest names, piece by piece (storage section 8.6).
///
/// Feed the bytes in order with [`update`](Self::update), then call
/// [`finish`](Self::finish). Nothing of the bytes may be shown, stored as
/// final or passed on before `finish` succeeds. `update` fails as soon as
/// more bytes arrive than declared, so a download can stop there.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ObjectCheck {
    // A lock, not `&mut self`: binding generators hand out shared handles.
    // `None` once finished.
    verifier: Mutex<Option<ObjectVerifier>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ObjectCheck {
    /// A check for the object `content_id` (33 bytes) of exactly `size`
    /// bytes.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a content id that is
    /// not 33 bytes of a known hash algorithm.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new(content_id: &[u8], size: u64) -> Result<Self> {
        let id = ContentId::from_bytes(content_id).map_err(|_| ErrorCode::InvalidInput)?;
        Ok(Self {
            verifier: Mutex::new(Some(ObjectVerifier::new(id, size))),
        })
    }

    /// Adds the next piece.
    ///
    /// # Errors
    ///
    /// [`SizeMismatch`](ErrorCode::SizeMismatch) once more bytes arrived
    /// than declared, and every call after it.
    /// [`InvalidInput`](ErrorCode::InvalidInput) after
    /// [`finish`](Self::finish).
    pub fn update(&self, data: &[u8]) -> Result<()> {
        let mut guard = self.verifier.lock().unwrap_or_else(PoisonError::into_inner);
        let verifier = guard.as_mut().ok_or(ErrorCode::InvalidInput)?;
        Ok(verifier.update(data)?)
    }

    /// Bytes accepted so far.
    pub fn received(&self) -> u64 {
        self.verifier
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, ObjectVerifier::received)
    }

    /// Checks the size and the hash of everything fed. Call it once.
    ///
    /// # Errors
    ///
    /// [`SizeMismatch`](ErrorCode::SizeMismatch) for another size,
    /// [`HashMismatch`](ErrorCode::HashMismatch) for another hash, and
    /// [`InvalidInput`](ErrorCode::InvalidInput) on a second call.
    pub fn finish(&self) -> Result<()> {
        let verifier = self
            .verifier
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or(ErrorCode::InvalidInput)?;
        Ok(verifier.finish()?)
    }
}

impl core::fmt::Debug for ObjectCheck {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ObjectCheck")
            .field("received", &self.received())
            .finish_non_exhaustive()
    }
}

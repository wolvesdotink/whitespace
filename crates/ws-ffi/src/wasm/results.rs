//! What signing and verifying return.

use wasm_bindgen::prelude::*;

use super::{JsResult, byte_number, number};
use crate::{BlockKind, StoryImage, VerifiedStoryContent};

/// An envelope and the JSON body that carries it.
#[wasm_bindgen]
pub struct SignedStatement(pub(super) crate::SignedStatement);

impl From<crate::SignedStatement> for SignedStatement {
    fn from(value: crate::SignedStatement) -> Self {
        Self(value)
    }
}

#[wasm_bindgen]
impl SignedStatement {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// The backup key of an account.
#[wasm_bindgen]
pub struct HeldBackupKey(pub(super) crate::HeldBackupKey);

#[wasm_bindgen]
impl HeldBackupKey {
    /// The encoded key.
    #[wasm_bindgen(getter)]
    pub fn key(&self) -> Vec<u8> {
        self.0.key.clone()
    }

    /// The number of its statement.
    #[wasm_bindgen(getter)]
    pub fn number(&self) -> u32 {
        self.0.number
    }
}

/// A signed media manifest.
#[wasm_bindgen]
pub struct SignedManifest(pub(super) crate::SignedManifest);

#[wasm_bindgen]
impl SignedManifest {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The manifest id, 33 bytes.
    #[wasm_bindgen(getter, js_name = manifestId)]
    pub fn manifest_id(&self) -> Vec<u8> {
        self.0.manifest_id.clone()
    }

    /// The manifest id in hex.
    #[wasm_bindgen(getter, js_name = manifestIdText)]
    pub fn manifest_id_text(&self) -> String {
        self.0.manifest_id_text.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// A signed post.
#[wasm_bindgen]
pub struct SignedPost(pub(super) crate::SignedPost);

impl From<crate::SignedPost> for SignedPost {
    fn from(value: crate::SignedPost) -> Self {
        Self(value)
    }
}

#[wasm_bindgen]
impl SignedPost {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The post id, 33 bytes.
    #[wasm_bindgen(getter, js_name = postId)]
    pub fn post_id(&self) -> Vec<u8> {
        self.0.post_id.clone()
    }

    /// The post id in hex.
    #[wasm_bindgen(getter, js_name = postIdText)]
    pub fn post_id_text(&self) -> String {
        self.0.post_id_text.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// A verified post, with its times checked by [`number`].
#[wasm_bindgen]
pub struct VerifiedPost {
    post: crate::VerifiedPost,
    created_at: f64,
    received_at: f64,
    published_at: f64,
}

impl VerifiedPost {
    /// Each time can be up to the clock skew past the viewer's reading,
    /// and the creation time is the author's claim.
    pub(super) fn new(post: crate::VerifiedPost) -> JsResult<Self> {
        Ok(Self {
            created_at: number(post.created_at)?,
            received_at: number(post.received_at)?,
            published_at: number(post.published_at)?,
            post,
        })
    }
}

#[wasm_bindgen]
impl VerifiedPost {
    /// The post id, 33 bytes.
    #[wasm_bindgen(getter, js_name = postId)]
    pub fn post_id(&self) -> Vec<u8> {
        self.post.post_id.clone()
    }

    /// The post id in hex.
    #[wasm_bindgen(getter, js_name = postIdText)]
    pub fn post_id_text(&self) -> String {
        self.post.post_id_text.clone()
    }

    /// The creator's account id.
    #[wasm_bindgen(getter)]
    pub fn account(&self) -> Vec<u8> {
        self.post.account.clone()
    }

    /// The creator's account id in hex.
    #[wasm_bindgen(getter, js_name = accountText)]
    pub fn account_text(&self) -> String {
        self.post.account_text.clone()
    }

    /// The key id of the signing device key.
    #[wasm_bindgen(getter, js_name = signerKeyId)]
    pub fn signer_key_id(&self) -> Vec<u8> {
        self.post.signer_key_id.clone()
    }

    /// When the creator's device says it made the post.
    #[wasm_bindgen(getter, js_name = createdAt)]
    pub fn created_at(&self) -> f64 {
        self.created_at
    }

    /// When the hub first received the post.
    #[wasm_bindgen(getter, js_name = receivedAt)]
    pub fn received_at(&self) -> f64 {
        self.received_at
    }

    /// When the hub published the post.
    #[wasm_bindgen(getter, js_name = publishedAt)]
    pub fn published_at(&self) -> f64 {
        self.published_at
    }

    /// The language tag, if any.
    #[wasm_bindgen(getter)]
    pub fn language(&self) -> Option<String> {
        self.post.language.clone()
    }

    /// Whether the post carries the paid-partnership label.
    #[wasm_bindgen(getter, js_name = paidPartnership)]
    pub fn paid_partnership(&self) -> bool {
        self.post.paid_partnership
    }

    /// The manifest id of a post with media, in hex.
    #[wasm_bindgen(getter, js_name = manifestIdText)]
    pub fn manifest_id_text(&self) -> Option<String> {
        self.post.manifest_id_text.clone()
    }

    /// The blocks, in order.
    #[wasm_bindgen(getter)]
    pub fn blocks(&self) -> Vec<PostBlock> {
        self.post.blocks.iter().cloned().map(PostBlock).collect()
    }
}

/// One block of a verified post.
#[wasm_bindgen]
pub struct PostBlock(pub(super) crate::PostBlock);

#[wasm_bindgen]
impl PostBlock {
    /// `"text"`, `"image"`, `"video"`, `"audio"` or `"unsupported"`.
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> String {
        match self.0.kind {
            BlockKind::Text => "text",
            BlockKind::Image => "image",
            BlockKind::Video => "video",
            BlockKind::Audio => "audio",
            BlockKind::Unsupported => "unsupported",
        }
        .to_owned()
    }

    /// The block type code.
    #[wasm_bindgen(getter, js_name = typeCode)]
    pub fn type_code(&self) -> u16 {
        self.0.type_code
    }

    /// The text of a text block.
    #[wasm_bindgen(getter)]
    pub fn text(&self) -> Option<String> {
        self.0.text.clone()
    }

    /// The content id of an image's original.
    #[wasm_bindgen(getter, js_name = imageOriginal)]
    pub fn image_original(&self) -> Option<String> {
        self.0.image_original.clone()
    }

    /// The aspect ratio code of an image.
    #[wasm_bindgen(getter, js_name = aspectRatio)]
    pub fn aspect_ratio(&self) -> Option<u8> {
        self.0.aspect_ratio
    }

    /// The alt text of an image.
    #[wasm_bindgen(getter, js_name = altText)]
    pub fn alt_text(&self) -> Option<String> {
        self.0.alt_text.clone()
    }

    /// The size in bytes of an image's original.
    #[wasm_bindgen(getter, js_name = imageSize)]
    pub fn image_size(&self) -> Option<f64> {
        self.0.image_size.map(byte_number)
    }

    /// The media type code of an image's original.
    #[wasm_bindgen(getter, js_name = imageMediaType)]
    pub fn image_media_type(&self) -> Option<u16> {
        self.0.image_media_type
    }

    /// The provider ids of an image's original, in hex.
    #[wasm_bindgen(getter, js_name = imageLocations)]
    pub fn image_locations(&self) -> Vec<String> {
        self.0.image_locations.clone()
    }

    /// The content id of the original of a video or a recording.
    #[wasm_bindgen(getter, js_name = recordingOriginal)]
    pub fn recording_original(&self) -> Option<String> {
        self.0.recording_original.clone()
    }

    /// The size in bytes of the original of a video or a recording.
    #[wasm_bindgen(getter, js_name = recordingSize)]
    pub fn recording_size(&self) -> Option<f64> {
        self.0.recording_size.map(byte_number)
    }

    /// How long a video or a recording plays, in milliseconds.
    #[wasm_bindgen(getter, js_name = durationMs)]
    pub fn duration_ms(&self) -> Option<u32> {
        self.0.duration_ms
    }

    /// The width a video is shown at.
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> Option<u16> {
        self.0.width
    }

    /// The height a video is shown at.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> Option<u16> {
        self.0.height
    }

    /// The title of a recording.
    #[wasm_bindgen(getter)]
    pub fn title(&self) -> Option<String> {
        self.0.title.clone()
    }
}

/// An object a player may load.
#[wasm_bindgen]
pub struct DerivedObject(pub(super) crate::DerivedObject);

#[wasm_bindgen]
impl DerivedObject {
    /// The content id in hex.
    #[wasm_bindgen(getter, js_name = contentId)]
    pub fn content_id(&self) -> String {
        self.0.content_id.clone()
    }

    /// The size in bytes.
    #[wasm_bindgen(getter)]
    pub fn size(&self) -> f64 {
        byte_number(self.0.size)
    }

    /// Whether it is a playlist, and no segment.
    #[wasm_bindgen(getter)]
    pub fn playlist(&self) -> bool {
        self.0.playlist
    }

    /// The provider ids, in hex.
    #[wasm_bindgen(getter)]
    pub fn locations(&self) -> Vec<String> {
        self.0.locations.clone()
    }
}

/// A smaller version of an image.
#[wasm_bindgen]
pub struct ImageVersion(pub(super) crate::ImageVersion);

#[wasm_bindgen]
impl ImageVersion {
    /// The content id of the original in hex.
    #[wasm_bindgen(getter)]
    pub fn original(&self) -> String {
        self.0.original.clone()
    }

    /// The content id in hex.
    #[wasm_bindgen(getter, js_name = contentId)]
    pub fn content_id(&self) -> String {
        self.0.content_id.clone()
    }

    /// The size in bytes.
    #[wasm_bindgen(getter)]
    pub fn size(&self) -> f64 {
        byte_number(self.0.size)
    }

    /// The media type code.
    #[wasm_bindgen(getter, js_name = mediaType)]
    pub fn media_type(&self) -> u16 {
        self.0.media_type
    }

    /// The width in pixels.
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u16 {
        self.0.width
    }

    /// The height in pixels.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u16 {
        self.0.height
    }

    /// The provider ids, in hex.
    #[wasm_bindgen(getter)]
    pub fn locations(&self) -> Vec<String> {
        self.0.locations.clone()
    }
}

/// A signed comment.
#[wasm_bindgen]
pub struct SignedComment(pub(super) crate::SignedComment);

#[wasm_bindgen]
impl SignedComment {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The comment id, 33 bytes.
    #[wasm_bindgen(getter, js_name = commentId)]
    pub fn comment_id(&self) -> Vec<u8> {
        self.0.comment_id.clone()
    }

    /// The comment id in hex.
    #[wasm_bindgen(getter, js_name = commentIdText)]
    pub fn comment_id_text(&self) -> String {
        self.0.comment_id_text.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// A verified comment, with its times checked by [`number`].
#[wasm_bindgen]
pub struct VerifiedComment {
    comment: crate::VerifiedComment,
    created_at: f64,
    received_at: Option<f64>,
}

impl VerifiedComment {
    pub(super) fn new(comment: crate::VerifiedComment) -> JsResult<Self> {
        Ok(Self {
            created_at: number(comment.created_at)?,
            received_at: comment.received_at.map(number).transpose()?,
            comment,
        })
    }
}

#[wasm_bindgen]
impl VerifiedComment {
    /// The comment id in hex.
    #[wasm_bindgen(getter, js_name = commentIdText)]
    pub fn comment_id_text(&self) -> String {
        self.comment.comment_id_text.clone()
    }

    /// The post id in hex.
    #[wasm_bindgen(getter, js_name = postIdText)]
    pub fn post_id_text(&self) -> String {
        self.comment.post_id_text.clone()
    }

    /// The writer's account id in hex.
    #[wasm_bindgen(getter, js_name = accountText)]
    pub fn account_text(&self) -> String {
        self.comment.account_text.clone()
    }

    /// The key id of the signing device key.
    #[wasm_bindgen(getter, js_name = signerKeyId)]
    pub fn signer_key_id(&self) -> Vec<u8> {
        self.comment.signer_key_id.clone()
    }

    /// When the writer's device says it made the comment.
    #[wasm_bindgen(getter, js_name = createdAt)]
    pub fn created_at(&self) -> f64 {
        self.created_at
    }

    /// When the hub first received the comment, from its record.
    #[wasm_bindgen(getter, js_name = receivedAt)]
    pub fn received_at(&self) -> Option<f64> {
        self.received_at
    }

    /// The language tag, if any.
    #[wasm_bindgen(getter)]
    pub fn language(&self) -> Option<String> {
        self.comment.language.clone()
    }

    /// The text.
    #[wasm_bindgen(getter)]
    pub fn text(&self) -> String {
        self.comment.text.clone()
    }
}

/// A signed story.
#[wasm_bindgen]
pub struct SignedStory(pub(super) crate::SignedStory);

#[wasm_bindgen]
impl SignedStory {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The story id, 33 bytes.
    #[wasm_bindgen(getter, js_name = storyId)]
    pub fn story_id(&self) -> Vec<u8> {
        self.0.story_id.clone()
    }

    /// The story id in hex.
    #[wasm_bindgen(getter, js_name = storyIdText)]
    pub fn story_id_text(&self) -> String {
        self.0.story_id_text.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// A verified story, with its times checked by [`number`].
#[wasm_bindgen]
pub struct VerifiedStory {
    story: crate::VerifiedStory,
    created_at: f64,
    received_at: f64,
    published_at: f64,
    expires_at: f64,
}

impl VerifiedStory {
    pub(super) fn new(story: crate::VerifiedStory) -> JsResult<Self> {
        Ok(Self {
            created_at: number(story.created_at)?,
            received_at: number(story.received_at)?,
            published_at: number(story.published_at)?,
            expires_at: number(story.expires_at)?,
            story,
        })
    }

    fn image(&self) -> Option<&StoryImage> {
        match &self.story.content {
            VerifiedStoryContent::Text { .. } | VerifiedStoryContent::Video(_) => None,
            VerifiedStoryContent::Image(image) => Some(image),
        }
    }
}

#[wasm_bindgen]
impl VerifiedStory {
    /// The story id in hex.
    #[wasm_bindgen(getter, js_name = storyIdText)]
    pub fn story_id_text(&self) -> String {
        self.story.story_id_text.clone()
    }

    /// The creator's account id in hex.
    #[wasm_bindgen(getter, js_name = accountText)]
    pub fn account_text(&self) -> String {
        self.story.account_text.clone()
    }

    /// When the creator's device says it made the story.
    #[wasm_bindgen(getter, js_name = createdAt)]
    pub fn created_at(&self) -> f64 {
        self.created_at
    }

    /// When the hub received the story, from its record.
    #[wasm_bindgen(getter, js_name = receivedAt)]
    pub fn received_at(&self) -> f64 {
        self.received_at
    }

    /// When the hub published the story, from its record.
    #[wasm_bindgen(getter, js_name = publishedAt)]
    pub fn published_at(&self) -> f64 {
        self.published_at
    }

    /// When the story ends.
    #[wasm_bindgen(getter, js_name = expiresAt)]
    pub fn expires_at(&self) -> f64 {
        self.expires_at
    }

    /// The language tag, if any.
    #[wasm_bindgen(getter)]
    pub fn language(&self) -> Option<String> {
        self.story.language.clone()
    }

    /// Whether the story carries the paid-partnership label.
    #[wasm_bindgen(getter, js_name = paidPartnership)]
    pub fn paid_partnership(&self) -> bool {
        self.story.paid_partnership
    }

    /// `"text"`, `"image"` or `"video"`.
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> String {
        match self.story.content {
            VerifiedStoryContent::Text { .. } => "text".to_owned(),
            VerifiedStoryContent::Image(_) => "image".to_owned(),
            VerifiedStoryContent::Video(_) => "video".to_owned(),
        }
    }

    /// The video of a video story, as a block of a post.
    #[wasm_bindgen(getter)]
    pub fn video(&self) -> Option<PostBlock> {
        match &self.story.content {
            VerifiedStoryContent::Text { .. } | VerifiedStoryContent::Image(_) => None,
            VerifiedStoryContent::Video(block) => Some(PostBlock(block.clone())),
        }
    }

    /// The text of a text story, empty for another.
    #[wasm_bindgen(getter)]
    pub fn text(&self) -> String {
        match &self.story.content {
            VerifiedStoryContent::Text { text } => text.clone(),
            VerifiedStoryContent::Image(_) | VerifiedStoryContent::Video(_) => String::new(),
        }
    }

    /// The place of the words on the picture, if there are any.
    #[wasm_bindgen(getter, js_name = wordsPlace)]
    pub fn words_place(&self) -> Option<u8> {
        self.story.words.as_ref().map(|words| words.place)
    }

    /// The words on the picture, if there are any.
    #[wasm_bindgen(getter, js_name = wordsText)]
    pub fn words_text(&self) -> Option<String> {
        self.story.words.as_ref().map(|words| words.text.clone())
    }

    /// The account the story mentions, hex, if the opening opened it.
    #[wasm_bindgen(getter, js_name = mentionedText)]
    pub fn mentioned_text(&self) -> Option<String> {
        self.story.mentioned_text.clone()
    }

    /// Whether the story was signed with a mention.
    #[wasm_bindgen(getter, js_name = hasMention)]
    pub fn has_mention(&self) -> bool {
        self.story.has_mention
    }

    /// The manifest id of an image story, hex.
    #[wasm_bindgen(getter, js_name = manifestIdText)]
    pub fn manifest_id_text(&self) -> Option<String> {
        self.image().map(|image| image.manifest_id_text.clone())
    }

    /// The content id of an image story's original, hex.
    #[wasm_bindgen(getter, js_name = imageOriginal)]
    pub fn image_original(&self) -> Option<String> {
        self.image().map(|image| image.image_original.clone())
    }

    /// The aspect ratio code of an image story.
    #[wasm_bindgen(getter, js_name = aspectRatio)]
    pub fn aspect_ratio(&self) -> Option<u8> {
        self.image().map(|image| image.aspect_ratio)
    }

    /// The alt text of an image story.
    #[wasm_bindgen(getter, js_name = altText)]
    pub fn alt_text(&self) -> Option<String> {
        self.image().and_then(|image| image.alt_text.clone())
    }

    /// The size in bytes of an image story's original.
    #[wasm_bindgen(getter, js_name = imageSize)]
    pub fn image_size(&self) -> Option<f64> {
        self.image().map(|image| byte_number(image.image_size))
    }

    /// The media type code of an image story's original.
    #[wasm_bindgen(getter, js_name = imageMediaType)]
    pub fn image_media_type(&self) -> Option<u16> {
        self.image().map(|image| image.image_media_type)
    }

    /// The provider ids of an image story's original, hex.
    #[wasm_bindgen(getter, js_name = imageLocations)]
    pub fn image_locations(&self) -> Vec<String> {
        self.image()
            .map(|image| image.image_locations.clone())
            .unwrap_or_default()
    }
}

/// A clean copy.
#[wasm_bindgen]
pub struct CleanFile(pub(super) crate::CleanFile);

#[wasm_bindgen]
impl CleanFile {
    /// The content id of the copy in hex.
    #[wasm_bindgen(getter, js_name = contentIdText)]
    pub fn content_id_text(&self) -> String {
        self.0.content_id_text.clone()
    }

    /// Its size in bytes.
    #[wasm_bindgen(getter)]
    pub fn size(&self) -> f64 {
        byte_number(self.0.size)
    }

    /// How long it plays, in milliseconds.
    #[wasm_bindgen(getter, js_name = durationMillis)]
    pub fn duration_millis(&self) -> f64 {
        byte_number(self.0.duration_millis)
    }
}

/// The clean copy of a video.
#[wasm_bindgen]
pub struct CleanVideo(pub(super) crate::CleanVideo);

#[wasm_bindgen]
impl CleanVideo {
    /// The file.
    #[wasm_bindgen(getter)]
    pub fn file(&self) -> CleanFile {
        CleanFile(self.0.file.clone())
    }

    /// The width of the picture after its rotation.
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.0.width
    }

    /// The height of the picture after its rotation.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.0.height
    }

    /// Whether it has sound.
    #[wasm_bindgen(getter, js_name = hasSound)]
    pub fn has_sound(&self) -> bool {
        self.0.has_sound
    }

    /// Whether it holds pictures from before the start a trim gave it.
    #[wasm_bindgen(getter, js_name = hiddenStart)]
    pub fn hidden_start(&self) -> bool {
        self.0.hidden_start
    }
}

/// One version of the terms of a collaboration.
#[wasm_bindgen]
pub struct CollaborationTerms(pub(super) crate::CollaborationTerms);

#[wasm_bindgen]
impl CollaborationTerms {
    /// The terms id in hex.
    #[wasm_bindgen(getter, js_name = termsIdText)]
    pub fn terms_id_text(&self) -> String {
        self.0.terms_id_text.clone()
    }

    /// The id of the request in hex.
    #[wasm_bindgen(getter, js_name = requestText)]
    pub fn request_text(&self) -> String {
        self.0.request_text.clone()
    }

    /// The number of this version.
    #[wasm_bindgen(getter)]
    pub fn number(&self) -> u32 {
        self.0.number
    }

    /// The account id of the first side in hex.
    #[wasm_bindgen(getter, js_name = firstText)]
    pub fn first_text(&self) -> String {
        self.0.first_text.clone()
    }

    /// The account id of the second side in hex.
    #[wasm_bindgen(getter, js_name = secondText)]
    pub fn second_text(&self) -> String {
        self.0.second_text.clone()
    }

    /// The side that owns the project, 1 or 2.
    #[wasm_bindgen(getter)]
    pub fn owner(&self) -> u8 {
        self.0.owner
    }

    /// In how many days the other side answers a draft.
    #[wasm_bindgen(getter, js_name = answerDays)]
    pub fn answer_days(&self) -> u8 {
        self.0.answer_days
    }

    /// How often it may ask for changes.
    #[wasm_bindgen(getter, js_name = changeRounds)]
    pub fn change_rounds(&self) -> u8 {
        self.0.change_rounds
    }

    /// How many days a part that is a post stays public at least, from its
    /// publication. It says nothing about a story.
    #[wasm_bindgen(getter, js_name = publicDays)]
    pub fn public_days(&self) -> u16 {
        self.0.public_days
    }

    /// Whether the side that delivers a part shares its figures.
    #[wasm_bindgen(getter, js_name = sharesFigures)]
    pub fn shares_figures(&self) -> bool {
        self.0.shares_figures
    }

    /// The title.
    #[wasm_bindgen(getter)]
    pub fn title(&self) -> String {
        self.0.title.clone()
    }

    /// What else they agree on.
    #[wasm_bindgen(getter)]
    pub fn agreed(&self) -> String {
        self.0.agreed.clone()
    }

    /// The parts, in order.
    #[wasm_bindgen(getter)]
    pub fn parts(&self) -> Vec<TermsPart> {
        self.0.parts.iter().cloned().map(TermsPart).collect()
    }

    /// The side that pays for the parts with a price, 1 or 2, if one has one,
    /// or for each month of a partnership.
    #[wasm_bindgen(getter)]
    pub fn payer(&self) -> Option<u8> {
        self.0.payer
    }

    /// The commission in hundredths of a percent, there with `payer`.
    #[wasm_bindgen(getter, js_name = commissionRate)]
    pub fn commission_rate(&self) -> Option<u16> {
        self.0.commission_rate
    }

    /// What each month of a partnership costs in euro cents.
    #[wasm_bindgen(getter, js_name = monthlyFee)]
    pub fn monthly_fee(&self) -> Option<u32> {
        self.0.monthly_fee
    }

    /// The last day on which a month of a partnership begins, if it has one.
    #[wasm_bindgen(getter, js_name = lastStart)]
    pub fn last_start(&self) -> Option<u32> {
        self.0.last_start
    }
}

/// One part of the terms.
#[wasm_bindgen]
pub struct TermsPart(crate::TermsPart);

#[wasm_bindgen]
impl TermsPart {
    /// 1 for a post, 2 for a story.
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> u8 {
        self.0.kind
    }

    /// The side that delivers it, 1 or 2.
    #[wasm_bindgen(getter)]
    pub fn by(&self) -> u8 {
        self.0.by
    }

    /// The last day on which it goes live, in days since 1970-01-01.
    #[wasm_bindgen(getter, js_name = lastDay)]
    pub fn last_day(&self) -> u32 {
        self.0.last_day
    }

    /// What it shows.
    #[wasm_bindgen(getter)]
    pub fn shows(&self) -> String {
        self.0.shows.clone()
    }

    /// Its price in euro cents, if it has one.
    #[wasm_bindgen(getter)]
    pub fn price(&self) -> Option<u32> {
        self.0.price
    }
}

/// The verified likes and views of a part, each checked by [`number`].
#[wasm_bindgen]
pub struct VerifiedFigures {
    likes: f64,
    views: f64,
    taken_at: f64,
}

impl VerifiedFigures {
    pub(super) fn new(verified: crate::VerifiedFigures) -> JsResult<Self> {
        Ok(Self {
            likes: number(verified.likes)?,
            views: number(verified.views)?,
            taken_at: number(verified.taken_at)?,
        })
    }
}

#[wasm_bindgen]
impl VerifiedFigures {
    /// How many accounts liked it.
    #[wasm_bindgen(getter)]
    pub fn likes(&self) -> f64 {
        self.likes
    }

    /// How often it was viewed.
    #[wasm_bindgen(getter)]
    pub fn views(&self) -> f64 {
        self.views
    }

    /// When the hub took both numbers, by its clock.
    #[wasm_bindgen(getter, js_name = takenAt)]
    pub fn taken_at(&self) -> f64 {
        self.taken_at
    }
}

/// A verified signature under the terms, with its time checked by [`number`].
#[wasm_bindgen]
pub struct VerifiedTermsSignature {
    signed_at: f64,
    for_itself: bool,
}

impl VerifiedTermsSignature {
    pub(super) fn new(verified: crate::VerifiedTermsSignature) -> JsResult<Self> {
        Ok(Self {
            signed_at: number(verified.signed_at)?,
            for_itself: verified.for_itself,
        })
    }
}

#[wasm_bindgen]
impl VerifiedTermsSignature {
    /// When the device of the person says it signed.
    #[wasm_bindgen(getter, js_name = signedAt)]
    pub fn signed_at(&self) -> f64 {
        self.signed_at
    }

    /// Whether the person is the side. It does not say whether the side is
    /// an organisation.
    #[wasm_bindgen(getter, js_name = forItself)]
    pub fn for_itself(&self) -> bool {
        self.for_itself
    }
}

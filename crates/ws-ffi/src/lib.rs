//! The client core of Whitespace: everything a device computes to hold an
//! account and talk to the hub, behind one small interface that binding
//! generators can wrap.
//!
//! The interface has these handles and a few plain functions:
//!
//! - [`RootKey`]: the account root key. `RootKey` builds the reservation
//!   body and signs device certificates, revocations and the deletion of
//!   the account.
//! - [`Session`]: one device key, fixed to one account and one hub. Signs
//!   API requests, media manifests, posts, comments, stories, the terms of
//!   a collaboration and its own sign-out.
//! - [`OrganisationKey`]: the root key or the voice key of an
//!   organisation, which goes to another device as a key share.
//! - [`Opener`]: what the holder of a passkey or a key file has in hand.
//!   It opens the sealed copy of the root key.
//! - [`OpenerList`]: the openers of an account, which the root key signs.
//! - [`RecoveryConsent`]: what the root key says of the account's mail address,
//!   and [`Recovery`]: the way back by mail of somebody else.
//! - [`NewDevice`], and on the device that lets it in [`OfferedDevice`] and
//!   [`ShownApproval`]: the approval of a new device, with [`draw_code`] and
//!   [`read_code`] for the QR code between the two.
//! - [`StaffKey`]: a staff member's key, bound to no account. Signs staff
//!   requests and nothing else.
//! - [`ViewerState`]: what a viewer keeps across restarts to verify what
//!   the hub serves: hub keys, root key pins, revocation evidence and a
//!   time floor.
//! - [`ObjectCheck`]: checks downloaded bytes against the content id and
//!   size a verified manifest names.
//! - [`PostDraft`], what a person means to publish, and
//!   [`check_post_draft`], which finds its faults before anything is
//!   uploaded.
//! - [`StoryDraft`], what a person adds to a story beside its content.
//! - `Messenger`: the conversations of a device, with the feature `messenger`.
//! - [`ExportRequest`]: the key pair of one account export, which opens
//!   the hub's sealed answer once.
//! - [`clean_video`] and [`clean_sound`]: the clean copy of a file the host
//!   holds, which is what a device uploads.
//! - [`video_source`] and [`converted_video`]: the same for a video that a
//!   browser converts first.
//! - [`read_terms`]: the terms of a collaboration, from the bytes a side
//!   signs.
//! - [`content_id`], [`content_id_text`] and [`post_id_text`].
//!
//! The binding interface uses byte slices, strings, integers, options,
//! booleans, collections, handles and plain records. Errors are a [`ClientError`] that carries one [`ErrorCode`] out
//! of a closed set and nothing else, but for a clean copy, which has a set of
//! its own, [`CopyRefusal`], and a recovery phrase, whose [`PhraseFault`]
//! also says where a wrong word stands. There is no async code, no I/O and no
//! global state: the caller passes the time and stores the bytes, and holds
//! the files of a clean copy as a [`CopyHost`]. The only
//! outside resource is the platform's secure random source, which
//! `ws-crypto` reads (on WebAssembly through Web Crypto, see the
//! `ws-crypto` docs).
//!
//! # Secret keys
//!
//! A private key never leaves its handle except through an
//! `export_for_device_storage` method, which returns it in a stored form
//! with a kind tag (see `stored.rs`), so a root key, a session and a staff
//! key cannot be loaded as one another, through [`RootKey::phrase`],
//! the root key as the words a person writes down, sealed to an [`Opener`]
//! of the account ([`RootKey::sign_openers_with`]), a root key's
//! [`BackupKeys`] sealed for the next one, and for an
//! [`OrganisationKey`] as a share that one device opens. The [`RootKey`]
//! and the [`Session`] that an [`OrganisationKey`] returns are ordinary
//! handles with these same exports, which an app must neither store nor
//! show. Handles print only public data through `Debug`, and no error
//! carries an argument. Dropping a signing key wipes its
//! owned seed and expanded key; temporary copies can remain. The package README of `packages/crypto` says what
//! each platform can and cannot protect.
//!
//! # Times
//!
//! Signing takes the device's clock: `device_time`, `issued_at`,
//! `signed_at` and `created_at` are seconds since the Unix epoch. Request
//! signatures have a two-sided window of 300 seconds around the hub's
//! clock, while certificate, revocation and sign-out times are checked for
//! being too far in the future. Verification takes
//! the raw system time, and [`ViewerState`] turns it into a reading of its
//! own directory time floor, which never goes back.
//!
//! # Bindings
//!
//! On `wasm32-unknown-unknown` the module `wasm` adds a `wasm-bindgen`
//! adapter, which `packages/crypto` builds and wraps in TypeScript. With the
//! feature `messenger` the module holds `Messenger` and nothing else. The
//! feature `uniffi`, which `ws-native` turns on for iOS and Android, puts
//! UniFFI's attributes on the same items. UniFFI exports every method of an
//! `impl` block it is on, so the stored forms and private methods are in
//! blocks without it. Its macros expand to unsafe code, to which rustc does
//! not apply the workspace's lint.

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

mod approval;
mod backup;
mod clean;
mod encoding;
mod error;
mod export;
mod media;
#[cfg(feature = "messenger")]
mod messenger;
#[cfg(any(
    feature = "messenger",
    all(target_arch = "wasm32", target_os = "unknown")
))]
mod messenger_keys;
mod opener;
mod organisation;
mod phrase;
mod recovery;
mod root;
mod session;
mod staff;
mod stored;
mod terms;
mod viewer;
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "messenger")
))]
mod wasm;

pub use approval::{
    ApprovedDevice, CODE_SIDE, NewDevice, OfferedDevice, ScannedCode, ShownApproval,
    UnconfirmedDevice, draw_code, read_approval_code, read_code,
};
pub use backup::{BackupKeys, HeldBackupKey};
pub use clean::{
    CleanFile, CleanVideo, CopyHost, CopyRefusal, clean_sound, clean_video, converted_video,
    video_source,
};
pub use error::{ClientError, ErrorCode, Result};
pub use export::ExportRequest;
pub use media::{
    DraftBlock, DraftCover, DraftFault, DraftImage, DraftSound, DraftVideo, HUB_IMAGE_MAX_BYTES,
    HUB_IMAGE_MAX_PIXELS, HUB_IMAGE_TYPES, ObjectCheck, PostDraft, check_post_draft,
    hub_accepts_media_type, media_type_code, media_type_mime,
};
#[cfg(feature = "messenger")]
pub use messenger::Messenger;
pub use opener::{
    OpenedAccount, Opener, OpenerEntry, OpenerInfo, OpenerList, SealedToOpener, SignedOpenerList,
};
pub use organisation::OrganisationKey;
pub use phrase::PhraseFault;
pub use recovery::{NewRecoveryConsent, Recovery, RecoveryConsent};
pub use root::RootKey;
pub use session::{Session, StoryDraft, story_words_fault};
pub use staff::StaffKey;
pub use terms::{CollaborationTerms, TermsPart, VerifiedTermsSignature, read_terms};
pub use viewer::{VerifiedFigures, ViewerState};

use sha2::{Digest, Sha256};
use ws_crypto::VerifyingKey;
use ws_protocol::ContentId;

/// A signed statement for an unsigned route: the envelope, and the JSON
/// body that carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SignedStatement {
    /// The envelope bytes.
    pub envelope: Vec<u8>,
    /// The JSON body of the route.
    pub body: String,
}

/// A signed post: the envelope, its post id and the JSON body of
/// `PUT /posts/{post_id}`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SignedPost {
    /// The envelope bytes.
    pub envelope: Vec<u8>,
    /// The post id: the content id of the envelope, 33 bytes.
    pub post_id: Vec<u8>,
    /// The post id as the hub's paths write it: 66 lowercase hex digits.
    pub post_id_text: String,
    /// The JSON body: `{"post":"<base64url>"}`.
    pub body: String,
}

/// A signed media manifest: the envelope, its manifest id and the JSON body
/// of `PUT /media/manifests/{manifest_id}`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SignedManifest {
    /// The envelope bytes.
    pub envelope: Vec<u8>,
    /// The manifest id: the content id of the envelope, 33 bytes.
    pub manifest_id: Vec<u8>,
    /// The manifest id as the hub's paths write it: 66 lowercase hex
    /// digits.
    pub manifest_id_text: String,
    /// The JSON body: `{"manifest":"<base64url>"}`.
    pub body: String,
}

/// A signed comment: the envelope, its comment id and the JSON body of
/// `PUT /comments/{comment_id}` without `replaces`, which the hub keeps
/// outside the signed bytes (comments section 5.2).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SignedComment {
    /// The envelope bytes.
    pub envelope: Vec<u8>,
    /// The comment id: the content id of the envelope, 33 bytes.
    pub comment_id: Vec<u8>,
    /// The comment id as the hub's paths write it: 66 lowercase hex digits.
    pub comment_id_text: String,
    /// The JSON body: `{"comment":"<base64url>"}`.
    pub body: String,
}

/// A signed story: the envelope, its story id and the JSON body of
/// `PUT /stories/{story_id}`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SignedStory {
    /// The envelope bytes.
    pub envelope: Vec<u8>,
    /// The story id: the content id of the envelope, 33 bytes.
    pub story_id: Vec<u8>,
    /// The story id as the hub's paths write it: 66 lowercase hex digits.
    pub story_id_text: String,
    /// The JSON body: `{"story":"<base64url>"}`, with a mention also its
    /// opening in `mention`.
    pub body: String,
}

/// A story that passed every check of stories section 9 at one reading
/// of the viewer's time floor, with what a viewer shows.
///
/// The story ends at `expires_at`. A viewer stops showing it once the
/// greater of its clock and its time floor, plus 300 seconds, reaches
/// that time (stories section 8), or verifies it again before it shows
/// it later.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VerifiedStory {
    /// The story id, 66 lowercase hex digits.
    pub story_id_text: String,
    /// The creator's account id, 32 lowercase hex digits.
    pub account_text: String,
    /// When the creator's device says it made the story.
    pub created_at: u64,
    /// When the hub received the story, from the signed record.
    pub received_at: u64,
    /// When the hub published the story, from the signed record.
    pub published_at: u64,
    /// When the story ends: `published_at` plus 86400 seconds. Sooner for
    /// one with media whose manifest stops verifying while the story would still
    /// show: then 300 seconds after that moment, so that a viewer who
    /// stops 300 seconds before the end stops with the manifest.
    pub expires_at: u64,
    /// The language of the text, a lowercase BCP 47 tag.
    pub language: Option<String>,
    /// Whether the story carries the paid-partnership label.
    pub paid_partnership: bool,
    /// What the story shows.
    pub content: VerifiedStoryContent,
    /// The words on its picture, if there are any.
    pub words: Option<StoryWords>,
    /// The account the story mentions, 32 hex digits, if the opening given
    /// with the story opens its commitment.
    pub mentioned_text: Option<String>,
    /// Whether the story was signed with a mention. With it and without
    /// `mentioned_text` the name is gone, which a moderator is told and a
    /// viewer is not.
    pub has_mention: bool,
}

/// The words on the picture of a story (stories section 7.5).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StoryWords {
    /// Where they stand: 1 at the top, 2 in the middle, 3 at the bottom.
    pub place: u8,
    /// The words, plain text.
    pub text: String,
}

/// What a verified story shows: a text card, one image or one video.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum VerifiedStoryContent {
    /// A text card.
    Text {
        /// The text of the card.
        text: String,
    },
    /// One image in the 9:16 frame.
    Image(StoryImage),
    /// One video in the 9:16 frame, with the fields of a video block of a
    /// post. [`ViewerState::verify_story_derivation`] says what to play.
    Video(PostBlock),
}

/// The image of a verified story.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StoryImage {
    /// The manifest id, 66 lowercase hex digits.
    pub manifest_id_text: String,
    /// The content id of the original, 66 hex digits.
    pub image_original: String,
    /// The aspect ratio code (4 for 9:16).
    pub aspect_ratio: u8,
    /// The alt text, if the creator set one.
    pub alt_text: Option<String>,
    /// The original's size in bytes, from the verified manifest.
    pub image_size: u64,
    /// The media type code of the original, from the verified manifest.
    pub image_media_type: u16,
    /// The provider ids, 64 hex digits each, that hold the original.
    pub image_locations: Vec<String>,
}

/// A comment that passed its checks, with what a client shows of it: every
/// check of comments section 9 for a published comment
/// ([`ViewerState::verify_comment`]), or those of section 9.1 for one of the
/// viewer's own ([`ViewerState::verify_own_comment`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VerifiedComment {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id_text: String,
    /// The post id of the post it answers, 66 lowercase hex digits.
    pub post_id_text: String,
    /// The writer's account id, 32 lowercase hex digits.
    pub account_text: String,
    /// The key id of the device key that signed the comment.
    pub signer_key_id: Vec<u8>,
    /// When the writer's device says it made the comment.
    pub created_at: u64,
    /// When the hub first received the comment, from the signed record.
    /// `None` for one of the viewer's own comments, which the hub serves
    /// without a record.
    pub received_at: Option<u64>,
    /// The language of the text, a lowercase BCP 47 tag.
    pub language: Option<String>,
    /// The text.
    pub text: String,
}

/// What a block of a verified post is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BlockKind {
    /// Plain text.
    Text,
    /// One original of the post's media manifest.
    Image,
    /// A video, with a poster if the creator chose one.
    Video,
    /// A sound recording, with a cover if the creator chose one.
    Audio,
    /// A block this version cannot show. The app draws a neutral fallback
    /// card.
    Unsupported,
}

/// One block of a verified post. Which fields are set depends on `kind`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PostBlock {
    /// What the block is.
    pub kind: BlockKind,
    /// The block type code of posts section 7.
    pub type_code: u16,
    /// The text of a text block.
    pub text: Option<String>,
    /// The content id, 66 hex digits, of the image a block shows: the
    /// original of an image block, the poster of a video or the cover of a
    /// recording.
    pub image_original: Option<String>,
    /// The aspect ratio code of an image block (posts section 7.3).
    pub aspect_ratio: Option<u8>,
    /// The alt text of an image, a video or the cover of a recording, if it
    /// has one.
    pub alt_text: Option<String>,
    /// The size in bytes of the block's image, from the verified manifest.
    pub image_size: Option<u64>,
    /// The media type code of the block's image (storage section 6.3), from
    /// the verified manifest.
    pub image_media_type: Option<u16>,
    /// The provider ids, 64 hex digits each, the verified manifest names
    /// as the locations of the block's image, in its order. Empty for a
    /// block without one.
    pub image_locations: Vec<String>,
    /// The content id of the original of a video or a recording, 66 hex
    /// digits. [`ViewerState::verify_derivation`] says what to play for it.
    pub recording_original: Option<String>,
    /// The size in bytes of that original, from the verified manifest.
    pub recording_size: Option<u64>,
    /// How long a video or a recording plays, in milliseconds, as the
    /// creator signed it.
    pub duration_ms: Option<u32>,
    /// The width a video is shown at, in pixels.
    pub width: Option<u16>,
    /// The height a video is shown at, in pixels.
    pub height: Option<u16>,
    /// The title of a recording.
    pub title: Option<String>,
}

/// One object a player may load for a video or a recording (storage section
/// 9.3), from a derivation that passed its checks.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DerivedObject {
    /// The content id, 66 hex digits.
    pub content_id: String,
    /// The exact size in bytes.
    pub size: u64,
    /// Whether it is a playlist. Otherwise it is a segment of fragmented
    /// MP4.
    pub playlist: bool,
    /// The provider ids to fetch it from, 64 hex digits each, in order.
    pub locations: Vec<String>,
}

/// A smaller version of an image of a post (storage section 9.4), from a
/// derivation that passed its checks.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ImageVersion {
    /// The content id of the original it was made of, 66 hex digits: the
    /// `image_original` of a block.
    pub original: String,
    /// The content id, 66 hex digits.
    pub content_id: String,
    /// The exact size in bytes.
    pub size: u64,
    /// The media type code to decode it as.
    pub media_type: u16,
    /// The width in pixels.
    pub width: u16,
    /// The height in pixels.
    pub height: u16,
    /// The provider ids to fetch it from, 64 hex digits each, in order.
    pub locations: Vec<String>,
}

/// A post that passed every check of posts section 11, with what a viewer
/// shows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VerifiedPost {
    /// The post id, 33 bytes.
    pub post_id: Vec<u8>,
    /// The post id, 66 lowercase hex digits.
    pub post_id_text: String,
    /// The creator's account id, 16 bytes.
    pub account: Vec<u8>,
    /// The creator's account id, 32 lowercase hex digits.
    pub account_text: String,
    /// The key id of the device key that signed the post.
    pub signer_key_id: Vec<u8>,
    /// When the creator's device says it made the post.
    pub created_at: u64,
    /// When the hub first received the post, from the signed record.
    pub received_at: u64,
    /// When the hub published the post, from the signed record.
    pub published_at: u64,
    /// The language of the text, a lowercase BCP 47 tag.
    pub language: Option<String>,
    /// Whether the post carries the paid-partnership label.
    pub paid_partnership: bool,
    /// The manifest id of a post with media, 66 lowercase hex digits.
    pub manifest_id_text: Option<String>,
    /// The blocks, in order.
    pub blocks: Vec<PostBlock>,
}

/// The content id of `data` (storage section 6.4): a hash algorithm byte
/// and the BLAKE3 hash, 33 bytes.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn content_id(data: &[u8]) -> Vec<u8> {
    ContentId::of(data).to_bytes().to_vec()
}

/// The content id of `data` as text: 66 lowercase hex digits.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn content_id_text(data: &[u8]) -> String {
    ContentId::of(data).to_text()
}

/// The SHA-256 of `data` as text: 64 lowercase hex digits, as the hub names
/// a text of its terms.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn sha256_text(data: &[u8]) -> String {
    encoding::hex(&Sha256::digest(data))
}

/// The post id of a post envelope, as the hub's paths write it: 66
/// lowercase hex digits. The envelope is not verified: only its layout and
/// structure type are checked.
///
/// # Errors
///
/// The envelope layout errors, and
/// [`WrongStructureType`](ErrorCode::WrongStructureType) for an envelope
/// that does not hold a post.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn post_id_text(envelope: &[u8]) -> Result<String> {
    Ok(session::post_id_of(envelope)?.to_text())
}

/// The audience of the hub whose root key is `hub_root_key`: its key id,
/// 32 bytes, as the hub's `WS_API_AUDIENCE` names it in hex.
///
/// # Errors
///
/// [`InvalidInput`](ErrorCode::InvalidInput) or
/// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm) for a key that
/// is not an ML-DSA-87 verifying key.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn hub_audience(hub_root_key: &[u8]) -> Result<Vec<u8>> {
    Ok(encoding::hub_audience(hub_root_key)?.as_bytes().to_vec())
}

/// A device key as the identity protocol takes it: an encoded ML-DSA-65
/// verifying key.
fn identity_device_key(bytes: &[u8]) -> Result<VerifyingKey> {
    encoding::verifying_key(bytes, ws_protocol::identity::DEVICE_KEY_ALGORITHM)
}

#[cfg(test)]
mod tests;

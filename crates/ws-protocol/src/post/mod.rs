//! The signed post format of Whitespace.
//!
//! This module is the reference implementation of
//! `docs/protocol/posts.md`. A post is an ordered list of typed blocks,
//! signed by one device key of the creator. Version 1 knows two block
//! types:
//!
//! - [`TextBlock`]: plain text, without markup, mentions or links.
//! - [`ImageBlock`]: one original of the post's media manifest, in a fixed
//!   [`AspectRatio`], with an optional alt text.
//!
//! Every other block parses as an [`UnsupportedBlock`], kept byte for
//! byte, so an older reader still verifies a post it cannot show in full
//! and shows a fallback card for that block.
//!
//! A post with media names its [`Manifest`](crate::Manifest) by manifest
//! id. The manifest stays the storage protocol's structure, unchanged.
//! [`SignedPost::verify`] checks the post, verifies the manifest and
//! checks the binding between them in one step, in the order of the
//! specification, so no image reaches a viewer without both signatures.
//!
//! A post is published when the hub says so in a [`Publication`] record,
//! signed by the hub media key. It names the post id and states when the
//! hub first received the post and its manifest, which decides whether a
//! post signed by a revoked key counts, and when it published the post.
//! A viewer shows a post only with a verified record. It verifies the
//! bytes it received, record, post and manifest, with
//! [`PublishedPost::verify_bytes`], which follows section 11 of the
//! specification step by step. The typed calls underneath it,
//! [`SignedPublication::verify`], [`SignedPost::verify_published`] and
//! [`SignedPost::verify`], remain available.
//!
//! The key directory's answers reach every call as one
//! [`DirectoryAnswers`], kept by key id, so each key has one answer and a
//! key without one is refused.
//!
//! ```
//! use ws_crypto::{SignatureAlgorithm, SigningKey};
//! use ws_protocol::post::{
//!     AspectRatio, Block, DirectoryAnswers, ImageBlock, KeyStatus, Post, Publication,
//!     PublishedPost, Receipts, SignedPost, TextBlock,
//! };
//! use ws_protocol::{AccountId, ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, UnixTime};
//!
//! let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let hub_media_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let account = AccountId::from_bytes([1; 16]);
//! let now = UnixTime::from_secs(1_800_000_000);
//! let photo = b"pretend these are image bytes";
//!
//! // The composer signs the manifest, then the post that names it.
//! let entry = ObjectEntry::new(
//!     ContentId::of(photo),
//!     photo.len() as u64,
//!     MediaType::Avif,
//!     ObjectRole::Original,
//!     vec![],
//! )?;
//! let manifest = Manifest::new(account, now, vec![entry])?.sign(&device_key)?;
//! let blocks = vec![
//!     Block::Image(ImageBlock::new(ContentId::of(photo), AspectRatio::Portrait4x5, "A lake at dawn")?),
//!     Block::Text(TextBlock::new("Morning light on the lake.")?),
//! ];
//! let post = Post::new(account, now, Some(manifest.content_id()), blocks)?.sign(&device_key)?;
//!
//! // What the key directory answered, fresh and authenticated, about
//! // each key: one answer per key.
//! let directory = DirectoryAnswers::new()
//!     .with_device_key(device_key.verifying_key(), account, KeyStatus::Active)
//!     .with_hub_media_key(hub_media_key.verifying_key(), KeyStatus::Active);
//!
//! // The hub verifies both when it receives them, checks its publish
//! // rules, publishes, and signs the publication record.
//! let receipts = Receipts::new(now, Some((manifest.content_id(), now)));
//! let (verified, verified_manifest) = SignedPost::from_bytes(post.as_bytes())?
//!     .verify(&directory, &account, &receipts, Some(manifest.as_bytes()), now)?;
//! verified.contents().check_publishable(verified_manifest.as_ref().map(|m| m.contents()))?;
//! let record = Publication::new(verified.id(), account, receipts, now)?.sign(&hub_media_key)?;
//!
//! // A viewer verifies the record, the post and its manifest from the
//! // bytes it received.
//! let shown = PublishedPost::verify_bytes(
//!     record.as_bytes(),
//!     post.as_bytes(),
//!     Some(manifest.as_bytes()),
//!     &directory,
//!     None,
//!     Some(&account),
//!     now,
//! )?;
//! assert_eq!(shown.post().contents().blocks().len(), 2);
//! assert_eq!(shown.publication().contents().published_at(), now);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The contents of an unverified post cannot be read:
//!
//! ```compile_fail,E0599
//! use ws_protocol::post::SignedPost;
//!
//! fn peek(signed: &SignedPost) {
//!     let _ = signed.contents();
//! }
//! ```
//!
//! # What this module verifies and what the caller supplies
//!
//! The caller supplies what needs the key directory, the network or
//! state:
//!
//! - the [`DirectoryAnswers`]: for the hub media key that signed the
//!   record, the post's signer key and the manifest's signer key, what
//!   the directory says (the key, the account a device key acts for, and
//!   when the hub recorded its revocation, if it did). Each answer MUST
//!   be signature-authenticated key standing within the directory's
//!   freshness bound for that key, also when the hub supplies the answer
//!   directly. A key without such an answer is left out, and the post is
//!   then refused at the step that looks the key up.
//!   [`directory_answers`](crate::directory::directory_answers) builds
//!   them from verified directory answers and checks the bound;
//! - the manifest envelope the post names, fetched from the hub;
//! - the post id or account it asked the hub for;
//! - a current time from its [`TimeFloor`](crate::TimeFloor).
//!
//! This module checks everything else, in the order of section 11 of
//! the specification: the record's signature and times, its binding to
//! the post id, the requested post and account, the post signer's
//! account and revocation against the record's receipt time, the post's
//! signature and fields, the manifest's signature, signer, revocation and
//! binding, and each image block's original.
//!
//! What callers must still do:
//!
//! - Refuse a post when they have no record for it.
//! - Withhold a post when they hold two verified records for its post id
//!   that conflict ([`VerifiedPublication::conflicts_with`]).
//! - Show only the originals that image blocks name, apply the display
//!   and delisting rules of the storage protocol, and verify each
//!   derivation against [`PublishedPost::manifest`].
//! - On the hub, run [`Post::check_publishable`], check that each image's
//!   pixel size has its block's aspect ratio with
//!   [`AspectRatio::matches`], and sign a [`Publication`] only for a post
//!   its account asked to publish in a signed request.

mod block;
mod directory;
mod payload;
mod publication;
mod publish;
mod text;

pub use block::{
    AspectRatio, Block, IMAGE_BLOCK, ImageBlock, TEXT_BLOCK, TextBlock, UnsupportedBlock,
    VIDEO_BLOCK,
};
pub use directory::{DeviceKeyStanding, DirectoryAnswers, KeyStatus};
pub use payload::{LanguageTag, POST_VERSION, Post, PublishedPost, SignedPost, VerifiedPost};
pub use publication::{
    PUBLICATION_VERSION, Publication, Receipts, SignedPublication, VerifiedPublication,
};
pub use publish::{PublishCode, PublishError};
pub use text::is_refused_code_point;

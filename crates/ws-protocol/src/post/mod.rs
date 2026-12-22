//! The signed post format of Whitespace.
//!
//! This module is the reference implementation of
//! `docs/protocol/posts.md`. A post is an ordered list of typed blocks,
//! signed by one device key of the creator. Version 1 knows four block
//! types:
//!
//! - [`TextBlock`]: plain text, without markup, mentions or links.
//! - [`ImageBlock`]: one original of the post's media manifest, in a fixed
//!   [`AspectRatio`], with an optional alt text.
//! - [`VideoBlock`]: a video original in a fixed [`AspectRatio`], with its
//!   duration, a poster that is an image original, and an optional alt text.
//! - [`AudioBlock`]: an audio original with its duration, a title and an
//!   optional cover that is an image original.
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
//! [`DirectoryState::verify_published_post`](crate::directory::DirectoryState::verify_published_post):
//! the one entry point for a viewer, which verifies the signed answers of
//! the key directory and resolves the standing of every signer at the
//! same time as the post, then follows section 11 of the specification
//! step by step with [`PublishedPost::verify_bytes`].
//!
//! [`PublishedPost::verify_bytes`] and the typed calls underneath it,
//! [`SignedPublication::verify`], [`SignedPost::verify_published`] and
//! [`SignedPost::verify`], take the key directory's answers as one
//! [`DirectoryAnswers`], kept by key id, so each key has one answer and a
//! key without one is refused. Its constructor,
//! [`DirectoryAnswers::from_hub_records`], is the trusted path for the
//! hub's own records of key standing: the hub runs these calls when it
//! receives a post, and tests use them.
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
//! // The hub's own records of each key: one answer per key. A viewer
//! // verifies a post with `DirectoryState::verify_published_post`
//! // instead, from the signed answers of the key directory.
//! let directory = DirectoryAnswers::from_hub_records()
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
//! // The record, the post and its manifest verify together from their
//! // bytes.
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
//! - the key directory's answers: a viewer passes its
//!   [`DirectoryState`](crate::directory::DirectoryState) and the signed
//!   key standing answers, which are verified and resolved at the same
//!   `now` as the post. The hub passes a [`DirectoryAnswers`] built from
//!   its own records with [`DirectoryAnswers::from_hub_records`]: for the
//!   hub media key that signed the record, the post's signer key and the
//!   manifest's signer key, the key, the account a device key acts for,
//!   and when the hub recorded its revocation, if it did. A key without
//!   an answer is left out, and the post is then refused at the step that
//!   looks the key up;
//! - the manifest envelope the post names, fetched from the hub;
//! - the post id or account it asked the hub for;
//! - one reading of its directory time floor, a
//!   [`TimeFloor`](crate::TimeFloor) it never lowers (section 1 of the key
//!   directory protocol).
//!
//! This module checks everything else, in the order of section 11 of
//! the specification: the record's signature and times, its binding to
//! the post id, the requested post and account, the post signer's
//! account and revocation against the record's receipt time, the post's
//! signature and fields, the manifest's signature, signer, revocation and
//! binding, and each original a block names.
//!
//! What callers must still do:
//!
//! - Refuse a post when they have no record for it.
//! - Withhold a post when they hold two verified records for its post id
//!   that conflict ([`VerifiedPublication::conflicts_with`]).
//! - Show only the originals that blocks name, apply the display
//!   and delisting rules of the storage protocol, and verify each
//!   derivation against [`PublishedPost::manifest`].
//! - On the hub, run [`Post::check_publishable`], check that each image's
//!   pixel size has its block's aspect ratio with
//!   [`AspectRatio::matches`], and sign a [`Publication`] only for a post
//!   its account asked to publish in a signed request.

pub(crate) mod block;
mod directory;
pub(crate) mod payload;
mod publication;
mod publish;
pub(crate) mod text;

pub use block::{
    AUDIO_BLOCK, AspectRatio, AudioBlock, Block, IMAGE_BLOCK, ImageBlock, TEXT_BLOCK, TextBlock,
    UnsupportedBlock, VIDEO_BLOCK, VideoBlock,
};
pub use directory::{DeviceKeyStanding, DirectoryAnswers, KeyStatus};
pub use payload::{
    LanguageTag, POST_VERSION, Post, PostError, PublishedPost, SignedPost, VerifiedPost,
};
pub use publication::{
    PUBLICATION_VERSION, Publication, Receipts, SignedPublication, VerifiedPublication,
};
pub use publish::{PublishCode, PublishError};
pub use text::is_refused_code_point;

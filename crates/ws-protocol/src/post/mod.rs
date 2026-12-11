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
//! [`SignedPost::verify`] checks the post and its binding to the manifest
//! in one step, so no image reaches a viewer without both signatures.
//!
//! ```
//! use ws_crypto::{SignatureAlgorithm, SigningKey};
//! use ws_protocol::post::{AspectRatio, Block, ImageBlock, Post, SignedPost, TextBlock};
//! use ws_protocol::{
//!     AccountId, ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, SignedManifest,
//!     UnixTime,
//! };
//!
//! let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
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
//! // A viewer verifies the manifest, then the post against it.
//! let key = device_key.verifying_key();
//! let manifest = SignedManifest::from_bytes(manifest.as_bytes())?.verify(key, now)?;
//! let post = SignedPost::from_bytes(post.as_bytes())?.verify(key, &account, Some(&manifest), now)?;
//! assert_eq!(post.contents().blocks().len(), 2);
//!
//! // The hub also checks its publish rules.
//! post.contents().check_publishable(Some(manifest.contents()))?;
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
//! # What callers must still do
//!
//! - Find the right key: a device key of the post's account, through the
//!   key directory, and check the hub's receipt time against revocations.
//! - Verify the manifest by the storage protocol before the post, and
//!   show only the originals that image blocks name.
//! - On the hub, run [`Post::check_publishable`], and check that each
//!   image's pixel size has its block's aspect ratio with
//!   [`AspectRatio::matches`].

mod block;
mod payload;
mod publish;
mod text;

pub use block::{
    AspectRatio, Block, IMAGE_BLOCK, ImageBlock, TEXT_BLOCK, TextBlock, UnsupportedBlock,
    VIDEO_BLOCK,
};
pub use payload::{LanguageTag, POST_VERSION, Post, SignedPost, VerifiedPost};
pub use publish::{PublishCode, PublishError};
pub use text::is_refused_code_point;

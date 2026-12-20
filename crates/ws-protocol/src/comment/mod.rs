//! The signed comment format of Whitespace.
//!
//! This module is the reference implementation of
//! `docs/protocol/comments.md`. A comment is plain text that answers one
//! post, signed by one device key of its writer. It names the post by its
//! post id, the content id of the exact post envelope, so the hub cannot
//! show a comment under another post, and it names the writer's account,
//! so the hub cannot show it as another account's.
//!
//! The text follows the two rules of the text of posts, unchanged: the
//! format rule that every reader checks, and the publish rule that the
//! hub checks before it accepts a comment
//! ([`Comment::check_publishable`]), with a limit of its own,
//! [`MAX_COMMENT_TEXT_CLUSTERS`](crate::limits::MAX_COMMENT_TEXT_CLUSTERS).
//!
//! When the hub accepts a comment for review it signs a [`CommentRecord`]
//! with the hub media key: the comment id, the post id, the account and
//! the time the hub received the comment, which decides whether a comment
//! signed by a revoked key counts. The hub serves the record only with a
//! comment that passed review, so a viewer shows a comment only with a
//! verified record. It verifies the bytes it received with
//! [`DirectoryState::verify_published_comment`](crate::directory::DirectoryState::verify_published_comment),
//! the one entry point for a viewer, which follows section 9 of the
//! specification step by step with [`PublishedComment::verify_bytes`].
//!
//! ```
//! use ws_crypto::{SignatureAlgorithm, SigningKey};
//! use ws_protocol::comment::{Comment, CommentRecord, PublishedComment, SignedComment};
//! use ws_protocol::post::{DirectoryAnswers, KeyStatus};
//! use ws_protocol::{AccountId, ContentId, UnixTime};
//!
//! let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let hub_media_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let writer = AccountId::from_bytes([2; 16]);
//! let post = ContentId::of(b"the bytes of a post envelope");
//! let now = UnixTime::from_secs(1_800_000_000);
//!
//! // The writer's device signs the comment.
//! let comment = Comment::new(writer, post, now, "The light in the second photo is lovely.")?
//!     .sign(&device_key)?;
//!
//! // The hub's own records of each key.
//! let directory = DirectoryAnswers::from_hub_records()
//!     .with_device_key(device_key.verifying_key(), writer, KeyStatus::Active)
//!     .with_hub_media_key(hub_media_key.verifying_key(), KeyStatus::Active);
//!
//! // The hub verifies the comment when it receives it, checks the publish
//! // rule and signs its record.
//! let verified = SignedComment::from_bytes(comment.as_bytes())?.verify(&directory, &writer, now, now)?;
//! assert_eq!(verified.contents().check_publishable(), Ok(()));
//! let record = CommentRecord::new(verified.id(), post, writer, now).sign(&hub_media_key)?;
//!
//! // Once the comment passed review, a viewer verifies both from their
//! // bytes.
//! let shown = PublishedComment::verify_bytes(
//!     record.as_bytes(),
//!     comment.as_bytes(),
//!     &directory,
//!     Some(&post),
//!     now,
//! )?;
//! assert_eq!(shown.comment().contents().text(), "The light in the second photo is lovely.");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What callers must still do
//!
//! - Show a comment only with a verified record, and only under the post
//!   the record names.
//! - Withhold a comment when they hold two verified records for its
//!   comment id that conflict ([`VerifiedCommentRecord::conflicts_with`]).
//! - On the hub, run [`Comment::check_publishable`], check that the post
//!   exists, sign a record only for a comment its account sent in a signed
//!   request, and serve the record only once the comment passed review.

mod payload;
mod record;

pub use payload::{
    COMMENT_VERSION, Comment, PublishedComment, REPLY_TO_EXTENSION, SignedComment, VerifiedComment,
};
pub use record::{
    COMMENT_RECORD_VERSION, CommentRecord, SignedCommentRecord, VerifiedCommentRecord,
};

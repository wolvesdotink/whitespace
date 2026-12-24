//! Data formats and verification rules of the Whitespace storage,
//! identity, posts, stories, comments and collaborations protocols.
//!
//! This crate is the reference implementation of
//! `docs/protocol/storage.md`, in the [`identity`] module of
//! `docs/protocol/identity.md`, in the [`post`] module of
//! `docs/protocol/posts.md`, in the [`story`] module of
//! `docs/protocol/stories.md`, in the [`comment`] module of
//! `docs/protocol/comments.md`, in the [`terms`] module of
//! `docs/protocol/collaborations.md`, in the [`directory`] module of
//! `docs/protocol/directory.md`, and in the [`http`] module of the wire
//! types of `docs/protocol/storage-http.md`. It has no I/O, no networking and no async
//! code, so the hub, the storage node and the app bindings can all use it.
//! Where this crate and a specification disagree, the committed test
//! vectors in `tests/vectors/` decide, and the other two are fixed.
//!
//! # Storage structures
//!
//! - [`Manifest`]: the objects of a post, signed by a creator device key.
//! - [`Derivation`]: objects the hub made from an original, such as
//!   renditions and HLS segments, signed by the hub media key.
//! - [`UploadGrant`]: permission for one upload to one provider, signed by
//!   the hub grant key.
//! - [`Lease`]: how long one provider keeps a set of objects, signed by the
//!   hub grant key.
//! - [`LeaseAcknowledgement`]: a provider's answer to a lease, which says
//!   for each object whether it holds it. It is not signed.
//! - [`DelistPage`]: one page of the content ids the hub delisted for a
//!   provider, signed by the hub grant key.
//! - [`ConnectionStatement`]: a node's proof that it agrees to serve an
//!   account on a hub, signed by the node's identity key.
//!
//! A manifest can carry an expiry time, which makes it a story. It stops
//! verifying at that time plus the clock skew, and so do its derivations.
//! [`RetainedManifest`] is the one way to read an expired story, for the
//! creator's archive and a collaboration record.
//!
//! The [`identity`] module adds device certificates, MLS key certificates,
//! revocations and signed API requests, which say which keys act for which
//! account.
//!
//! The [`message`] module holds what is inside an encrypted message, and the
//! [`backup`] module how a device keeps such messages for a next one, both of
//! `docs/protocol/messaging.md`.
//!
//! The [`post`] module adds the signed post: an ordered list of typed
//! blocks that names its media manifest, and the hub's signed
//! publication record that a viewer needs before it shows a post.
//!
//! The [`story`] module adds the signed story: one image or text card
//! that a viewer shows for 24 hours from the publication time in the
//! hub's record.
//!
//! The [`comment`] module adds the signed comment on a post, and the
//! hub's signed record of it that a viewer needs before it shows one.
//!
//! The [`terms`] module adds the terms of a collaboration, and the
//! signature of a side under them.
//!
//! The [`message`] module holds the plaintext of an encrypted message and
//! the commitment that makes it reportable.
//!
//! The [`directory`] module adds the signed answers of the key directory:
//! hub key certificates from the hub root key, key standing answers for
//! device keys, root key statements that verifiers pin, and provider
//! entries. Its [`DirectoryState`](directory::DirectoryState) keeps what a
//! verifier must remember across restarts and is the entry point through
//! which a viewer verifies a post.
//!
//! The [`http`] module holds the bodies and headers that the HTTP binding
//! of the storage protocol, `docs/protocol/storage-http.md`, adds around
//! the signed structures: lease batches and their answers, the provider
//! description and the grant header.
//!
//! Each storage, identity and post structure travels in a signed envelope. Parsing an envelope gives a
//! [`Signed`] value, whose contents cannot be read. Its `verify` method
//! takes the expected key and the current time and returns a [`Verified`]
//! value, which can. So code cannot use an unverified structure by
//! accident.
//!
//! ```
//! use ws_crypto::{SignatureAlgorithm, SigningKey};
//! use ws_protocol::{
//!     AccountId, ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId,
//!     SignedManifest, UnixTime, verify_object,
//! };
//!
//! let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65)?;
//! let photo = b"pretend these are image bytes";
//! let now = UnixTime::from_secs(1_800_000_000);
//! let entry = ObjectEntry::new(
//!     ContentId::of(photo),
//!     photo.len() as u64,
//!     MediaType::Avif,
//!     ObjectRole::Original,
//!     vec![ProviderId::from_bytes([7; 32])],
//! )?;
//! let manifest = Manifest::new(AccountId::from_bytes([1; 16]), now, vec![entry])?;
//! let bytes = manifest.sign(&device_key)?.as_bytes().to_vec();
//!
//! // A viewer receives the bytes and looks up the creator's key.
//! let verified = SignedManifest::from_bytes(&bytes)?.verify(device_key.verifying_key(), now)?;
//! let entry = &verified.contents().objects()[0];
//! verify_object(&entry.id(), entry.size(), photo)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Guarantees
//!
//! - No input makes a parser or verifier panic.
//! - Every limit in [`limits`] is checked while parsing, before memory is
//!   spent on the value it limits.
//! - Whatever the constructors accept encodes to bytes that parse back to
//!   the same value, and each value has exactly one encoding.
//! - Signatures are ML-DSA through `ws-crypto`, with one signing context
//!   and one parameter set per structure type, see
//!   [`StructureType::context`] and [`StructureType::signature_algorithm`].
//!
//! # What callers must still do
//!
//! - Find the right key. The key directory says which keys belong to which
//!   account, and which keys the hub uses. The [`directory`] module
//!   verifies its answers. The other modules check only that an envelope
//!   was signed by the key the caller passes.
//! - Keep state. Grant and request replay protection, revocations, the
//!   delist list and the retain until of each stored object need storage.
//! - Pass a current time that never goes back. Every `now` argument is
//!   the time from a [`TimeFloor`] whose value the caller stores durably,
//!   never the raw system time. Otherwise a viewer whose clock went back
//!   verifies an expired story again.
//! - Check a kept [`VerifiedManifest`] again with
//!   [`Manifest::check_not_expired`] before each use. `verify` checks
//!   expiry only at the time it is given.
//! - On the hub, publish a story only if [`Manifest::check_publishable`]
//!   passes, and only after every provider answered its leases with
//!   every object present.
//! - Check downloads with [`ObjectVerifier`] or [`verify_object`], and use
//!   no byte before the check passes.
//! - Apply the hub's fetcher rules to a [`ConnectionStatement`]'s base URL
//!   before any request. The crate checks the syntax of directory
//!   section 9.3 only.
//! - Store the `issued_at` of an accepted connection statement and pass it
//!   back as `last_accepted` on the next verification for the same
//!   provider id.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod acknowledgement;
pub mod backup;
mod base64;
mod base_url;
mod clock;
mod codec;
pub mod comment;
mod connection;
mod delist;
mod derivation;
pub mod directory;
mod download;
mod envelope;
mod error;
mod franking;
mod grant;
pub mod http;
pub mod identity;
mod ids;
mod lease;
pub mod limits;
mod manifest;
pub mod message;
mod object;
pub mod post;
pub mod story;
pub mod terms;

pub use acknowledgement::{ACKNOWLEDGEMENT_VERSION, LeaseAcknowledgement, ObjectState};
pub use base_url::{check_base_url, check_path};
pub use clock::TimeFloor;
pub use connection::{
    CONNECTION_STATEMENT_VERSION, ConnectionStatement, SignedConnectionStatement,
    VerifiedConnectionStatement, decode_connect_code, encode_connect_code,
};
pub use delist::{DELIST_PAGE_VERSION, DelistPage, SignedDelistPage, VerifiedDelistPage};
pub use derivation::{DERIVATION_VERSION, Derivation, SignedDerivation, VerifiedDerivation};
pub use download::{ObjectVerifier, verify_object};
pub use envelope::{
    ENVELOPE_HEADER_LEN, ENVELOPE_MAGIC, ENVELOPE_VERSION, SIGNATURE_ALGORITHM, Signed, Structure,
    StructureType, Verified,
};
pub use error::Error;
pub use franking::TaggedFields;
pub use grant::{GRANT_VERSION, SignedGrant, UploadGrant, UploadGrantFields, VerifiedGrant};
pub use ids::{
    AccountId, CONTENT_ID_LEN, ContentId, GrantId, HASH_BLAKE3_256, KeyId, ProviderId, UnixTime,
};
pub use lease::{LEASE_VERSION, Lease, SignedLease, VerifiedLease};
pub use manifest::{
    MANIFEST_VERSION, Manifest, RetainedManifest, SignedManifest, VerifiedManifest,
};
pub use object::{Extension, MediaType, ObjectEntry, ObjectRole};

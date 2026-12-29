//! Every limit the specification sets, in one place.
//!
//! Parsers check each limit as soon as they read the value it applies to,
//! so hostile input is rejected before it costs memory. Constructors check
//! the same limits, so whatever this crate encodes, it also parses.

/// Largest envelope in bytes: 528 KiB.
pub const MAX_ENVELOPE_LEN: usize = 540_672;

/// Largest payload inside an envelope in bytes: 512 KiB.
pub const MAX_PAYLOAD_LEN: usize = 524_288;

/// Most objects in one media manifest.
pub const MAX_MANIFEST_OBJECTS: usize = 64;

/// Most objects in one derivation. A ten-minute video in three renditions
/// with six-second HLS segments needs about 300.
pub const MAX_DERIVED_OBJECTS: usize = 2048;

/// Most locations listed for one object.
pub const MAX_LOCATIONS: usize = 4;

/// Most extensions on one structure or one object.
pub const MAX_EXTENSIONS: usize = 8;

/// Largest extension value in bytes.
pub const MAX_EXTENSION_LEN: usize = 1024;

/// Largest object of any role in bytes: 4 GiB. Originals and objects of
/// unknown roles may be this large.
pub const MAX_OBJECT_SIZE: u64 = 4 * 1024 * 1024 * 1024;

/// Largest rendition in bytes: 1 GiB.
pub const MAX_RENDITION_SIZE: u64 = 1024 * 1024 * 1024;

/// Largest preview in bytes: 64 KiB.
pub const MAX_PREVIEW_SIZE: u64 = 64 * 1024;

/// Largest HLS playlist in bytes: 1 MiB.
pub const MAX_HLS_PLAYLIST_SIZE: u64 = 1024 * 1024;

/// Largest HLS segment in bytes: 32 MiB.
pub const MAX_HLS_SEGMENT_SIZE: u64 = 32 * 1024 * 1024;

/// Maximum length of the base URL in a connection statement, in bytes.
pub const MAX_BASE_URL_LEN: usize = 255;

/// Maximum age of a connection statement, in seconds: 3600 (60 minutes).
/// Measured from the statement's issued at to the verifier's time.
pub const MAX_CONNECTION_AGE_SECS: u64 = 3600;

/// Longest validity of an upload grant in seconds: one hour.
pub const MAX_GRANT_LIFETIME_SECS: u64 = 3600;

/// Clock skew every time check allows, in seconds: five minutes.
pub const MAX_CLOCK_SKEW_SECS: u64 = 300;

/// Longest lifetime of an expiring manifest in seconds, from its created
/// at to its expires at: 24 hours, the lifetime of a story.
pub const MAX_MANIFEST_LIFETIME_SECS: u64 = 86_400;

/// How old a story's created at may be, by the hub's clock, when the hub
/// publishes it, in seconds: five minutes. So a published story is listed
/// for more than its lifetime minus this. Not a parser limit. Section 8 of
/// `docs/protocol/storage.md` uses it for a story's manifest, and section 8
/// of `docs/protocol/stories.md` for the story itself.
pub const MAX_STORY_PUBLISH_DELAY_SECS: u64 = 300;

/// How long a story lives, in seconds from the publication time in its
/// publication record: 24 hours, as the plan says. A constant of the
/// protocol, not a field the creator sets. Section 8 of
/// `docs/protocol/stories.md`.
pub const STORY_LIFETIME_SECS: u64 = 86_400;

/// Most content ids in one lease, and so most states in one lease
/// acknowledgement.
pub const MAX_LEASE_OBJECTS: usize = 2048;

/// How long after its issued at a provider accepts a lease, in seconds,
/// before the clock skew: one hour.
pub const MAX_LEASE_DELIVERY_SECS: u64 = 3600;

/// How long a provider keeps an object after an upload of it completes,
/// in seconds, when no lease keeps it longer: six hours. Not a parser
/// limit. Section 10.4 of `docs/protocol/storage.md` uses it.
pub const UPLOAD_HOLD_SECS: u64 = 6 * 3600;

/// Most device keys listed in one root key change. Section 9.6 of
/// `docs/protocol/identity.md`.
pub const MAX_ROOT_KEY_CHANGE_DEVICES: usize = 1024;

/// Longest address in a recovery consent in bytes, the most that a mail server
/// takes. Section 23.1 of `docs/protocol/identity.md`.
pub const MAX_RECOVERY_ADDRESS_LEN: usize = 254;

/// Most root key changes of one account. Not a parser limit: the hub checks
/// it before it records a change, and a verifier when it reads the changes.
pub const MAX_ROOT_KEY_CHANGES: usize = 32;

/// How many root key changes an account has at most for the hub to take a
/// planned one, so that a thief leaves places for the way back: a recovery of a
/// person, a replacement of an organisation. Sections 9.6 and 20.6 of
/// `docs/protocol/identity.md`.
pub const MAX_PLANNED_ROOT_KEY_CHANGES: usize = 24;

/// How long after its signed at the hub records a root key change, in
/// seconds, before the clock skew: 24 hours. Not a parser limit.
pub const MAX_ROOT_KEY_CHANGE_AGE_SECS: u64 = 86_400;

/// How long after its signed at an opener request counts, in seconds, before
/// the clock skew: 7 days. Section 21.6 of `docs/protocol/identity.md`.
pub const MAX_OPENER_REQUEST_AGE_SECS: u64 = 7 * 86_400;

/// How long a device key is new after the hub recorded its certificate, in
/// seconds: 14 days. Not a parser limit. Section 9.7 of
/// `docs/protocol/identity.md` says what a new device cannot do.
pub const NEW_DEVICE_SECS: u64 = 14 * 86_400;

/// Most openers of one account. Section 21 of `docs/protocol/identity.md`.
pub const MAX_OPENERS: usize = 16;

/// Longest credential id of a passkey in bytes, as WebAuthn allows.
pub const MAX_CREDENTIAL_ID_LEN: usize = 1023;

/// Longest name of an opener, in bytes of UTF-8.
pub const MAX_OPENER_NAME_LEN: usize = 64;

/// Longest value of the request signature header, in characters.
pub const MAX_SIGNATURE_HEADER_LEN: usize = 8192;

/// Longest HTTP method of a signed request, in bytes.
pub const MAX_METHOD_LEN: usize = 16;

/// Longest path of a signed request, in bytes, as sent.
pub const MAX_PATH_LEN: usize = 2048;

/// Longest query string of a signed request, in bytes, as sent and
/// without the `?`.
pub const MAX_QUERY_LEN: usize = 4096;

/// Most name and value pairs in the query string of a signed request.
pub const MAX_QUERY_PAIRS: usize = 128;

/// Most blocks in one post.
pub const MAX_POST_BLOCKS: usize = 32;

/// Longest text of a text block, title of an audio block and alt text, in
/// bytes of UTF-8. The length field has 16 bits.
pub const MAX_TEXT_LEN: usize = 65_535;

/// Longest language tag of a post, in bytes.
pub const MAX_LANGUAGE_TAG_LEN: usize = 35;

/// Most grapheme clusters in all text blocks of one post together. Not a
/// parser limit: the hub checks it before it publishes, see section 9 of
/// `docs/protocol/posts.md`.
pub const MAX_POST_TEXT_CLUSTERS: usize = 5000;

/// Most grapheme clusters in one alt text. Not a parser limit, like
/// [`MAX_POST_TEXT_CLUSTERS`].
pub const MAX_ALT_TEXT_CLUSTERS: usize = 1500;

/// Most grapheme clusters in the words on the picture of a story. Not a parser
/// limit, like [`MAX_POST_TEXT_CLUSTERS`]: section 10 of
/// `docs/protocol/stories.md`.
pub const MAX_STORY_WORDS_CLUSTERS: usize = 120;

/// Most grapheme clusters in the title of a recording. Not a parser limit,
/// like [`MAX_POST_TEXT_CLUSTERS`].
pub const MAX_AUDIO_TITLE_CLUSTERS: usize = 200;

/// Most grapheme clusters in the text of one comment. Not a parser limit:
/// the hub checks it before it accepts a comment, see section 8 of
/// `docs/protocol/comments.md`.
pub const MAX_COMMENT_TEXT_CLUSTERS: usize = 2000;

/// Most bytes of UTF-8 in the text of one comment. Not a parser limit,
/// like [`MAX_COMMENT_TEXT_CLUSTERS`]: it bounds what the reviewer reads
/// when clusters are long, see section 8 of `docs/protocol/comments.md`.
pub const MAX_COMMENT_TEXT_BYTES: usize = 10_000;

/// Most parts in the terms of a collaboration. Section 5 of
/// `docs/protocol/collaborations.md`.
pub const MAX_TERMS_PARTS: usize = 10;
/// Most grapheme clusters in the title of the terms, as many as in the name of
/// a project, which it becomes. Not a parser limit, like the limits of the
/// terms below: the hub and the app check them before a side signs, see
/// section 6 of `docs/protocol/collaborations.md`.
pub const MAX_TERMS_TITLE_CLUSTERS: usize = 60;
/// Most grapheme clusters in what a part shows.
pub const MAX_TERMS_PART_CLUSTERS: usize = 500;
/// Most grapheme clusters in what else the sides agree on.
pub const MAX_TERMS_AGREED_CLUSTERS: usize = 2000;
/// Fewest days to answer a draft.
pub const MIN_TERMS_ANSWER_DAYS: u8 = 3;
/// Most days to answer a draft.
pub const MAX_TERMS_ANSWER_DAYS: u8 = 14;
/// Most rounds of changes to a draft.
pub const MAX_TERMS_CHANGE_ROUNDS: u8 = 5;
/// Most days for which a part has to stay public.
pub const MAX_TERMS_PUBLIC_DAYS: u16 = 365;
/// The lowest price of a part that has one, in euro cents.
pub const MIN_TERMS_PRICE: u32 = 1000;
/// The highest price of a part, in euro cents.
pub const MAX_TERMS_PRICE: u32 = 200_000;

/// Most grapheme clusters in the text of a message. Not a parser limit: the
/// sender keeps it, see section 13.2 of `docs/protocol/messaging.md`.
pub const MAX_MESSAGE_TEXT_CLUSTERS: usize = 2000;

/// Most bytes of UTF-8 in the text of a message. Not a parser limit, like
/// [`MAX_MESSAGE_TEXT_CLUSTERS`].
pub const MAX_MESSAGE_TEXT_BYTES: usize = 10_000;

/// Most grapheme clusters in the name of a group, as in a display name. Not a
/// parser limit, like [`MAX_MESSAGE_TEXT_CLUSTERS`].
pub const MAX_GROUP_NAME_CLUSTERS: usize = 50;

/// Most bytes of UTF-8 in the name of a group. Not a parser limit, like
/// [`MAX_MESSAGE_TEXT_CLUSTERS`].
pub const MAX_GROUP_NAME_BYTES: usize = 1000;

/// Most code points in one grapheme cluster of a post's text. Not a parser
/// limit, like [`MAX_POST_TEXT_CLUSTERS`].
pub const MAX_CLUSTER_CHARS: usize = 16;

/// Most line breaks in a row in a post's text, so at most one empty line
/// between paragraphs. Not a parser limit, like
/// [`MAX_POST_TEXT_CLUSTERS`].
pub const MAX_LINE_BREAKS_IN_A_ROW: usize = 2;

/// Most leases in one lease batch, section 6 of
/// `docs/protocol/storage-http.md`.
pub const MAX_LEASE_BATCH: usize = 16;

/// Largest lease batch in bytes: [`MAX_LEASE_BATCH`] envelopes of the
/// largest size, each with its four-byte length, after the version and the
/// count, and the largest extension list.
pub const MAX_LEASE_BATCH_LEN: usize =
    1 + 2 + MAX_LEASE_BATCH * (4 + MAX_ENVELOPE_LEN) + MAX_EXTENSION_LIST_LEN;

/// Largest lease acknowledgement in bytes: version, lease id, count,
/// [`MAX_LEASE_OBJECTS`] states and the largest extension list.
pub const MAX_ACKNOWLEDGEMENT_LEN: usize = 1 + 33 + 2 + MAX_LEASE_OBJECTS + MAX_EXTENSION_LIST_LEN;

/// Largest extension list in bytes: the count and [`MAX_EXTENSIONS`]
/// entries with the largest value.
pub const MAX_EXTENSION_LIST_LEN: usize = 1 + MAX_EXTENSIONS * (2 + 2 + MAX_EXTENSION_LEN);

/// Longest problem code in a lease batch answer, in bytes.
pub const MAX_PROBLEM_CODE_LEN: usize = 32;

/// Most protocol versions a provider description lists.
pub const MAX_PROTOCOL_VERSIONS: usize = 8;

/// Most content ids on one delist page. The largest page, with the
/// largest extension list, has a payload of 42077 bytes, far below
/// [`MAX_PAYLOAD_LEN`].
pub const MAX_DELIST_PAGE: usize = 1024;

/// How old a delist page may be, by its issued at, before the clock skew,
/// in seconds: ten minutes, two poll intervals of the HTTP binding.
pub const MAX_DELIST_PAGE_AGE_SECS: u64 = 600;

/// Longest value of the `Whitespace-Grant` header, in characters. It
/// carries a grant envelope of at most [`MAX_GRANT_HEADER_ENVELOPE_LEN`]
/// bytes, and its field line, with the name, the separator and the line
/// end, is 7700 bytes: below the 8 KiB that common servers allow for one
/// header line by default.
pub const MAX_GRANT_HEADER_LEN: usize = 7680;

/// Largest grant envelope that fits the `Whitespace-Grant` header, in
/// bytes: three bytes for every four characters.
pub const MAX_GRANT_HEADER_ENVELOPE_LEN: usize = MAX_GRANT_HEADER_LEN / 4 * 3;

/// Largest encoded extension list of an upload grant, in bytes, with its
/// count byte and each extension's type and length. With the 42-byte
/// envelope header, the 156-byte fixed payload and the 3310-byte ML-DSA-65
/// signature, it makes the largest grant envelope exactly
/// [`MAX_GRANT_HEADER_ENVELOPE_LEN`]: 42 + 156 + 3310 + 2252 = 5760.
pub const MAX_GRANT_EXTENSION_LIST_LEN: usize = 2252;

#[cfg_attr(
    not(test),
    expect(
        clippy::disallowed_macros,
        reason = "a const assertion fails the build, never a run"
    )
)]
const _: () = assert!(
    GRANT_ENVELOPE_FIXED_LEN + MAX_GRANT_EXTENSION_LIST_LEN == MAX_GRANT_HEADER_ENVELOPE_LEN
);

/// The envelope header, the fixed grant payload and an ML-DSA-65 signature.
const GRANT_ENVELOPE_FIXED_LEN: usize = 42 + 156 + 3310;

/// The freshness bound of the key directory, in seconds: how long after
/// its answered at a verifier may use a key standing answer, a root key
/// statement it pins or a provider entry, before the clock skew. 24 hours.
/// Section 10 of `docs/protocol/directory.md`.
pub const MAX_DIRECTORY_ANSWER_AGE_SECS: u64 = 86_400;

/// How old a directory answer the hub serves may be, in seconds: 12 hours,
/// half the freshness bound, so a verifier can use every answer it gets
/// for at least 12 hours. Not a parser limit.
pub const MAX_SERVED_ANSWER_AGE_SECS: u64 = 43_200;

/// How long after the hub stops signing with a directory key, at the
/// least, the hub root key may issue the certificate that retires it in a
/// routine rotation, in seconds. Not a parser limit. An answer the old key
/// signed at the switch counts until the freshness bound plus the clock
/// skew after it, and a verifier accepts a certificate up to the clock
/// skew before its issued at. So the certificate waits for both. Section
/// 6.4 of `docs/protocol/directory.md`.
pub const MIN_DIRECTORY_KEY_RETIREMENT_DELAY_SECS: u64 =
    MAX_DIRECTORY_ANSWER_AGE_SECS + 2 * MAX_CLOCK_SKEW_SECS;

/// Most answers with a revocation that a verifier of the key directory
/// keeps for one account and device key as candidates for R. Not a parser
/// limit. Section 10.4 of `docs/protocol/directory.md` says which ones it
/// drops.
pub const MAX_REVOCATION_CANDIDATES: usize = 4;

/// Longest validity of a hub key certificate, from its issued at to its
/// valid until, in seconds: 90 days. The hub root key signs new
/// certificates at least every 30 days, so a missed signing leaves 60 days.
pub const MAX_HUB_KEY_CERTIFICATE_LIFETIME_SECS: u64 = 90 * 86_400;

/// Most addresses in one provider entry.
pub const MAX_PROVIDER_ADDRESSES: usize = 4;

/// Longest address in a provider entry, in bytes.
pub const MAX_PROVIDER_ADDRESS_LEN: usize = 2048;

/// Largest sealed attachment of a private message in bytes: 100 MiB
/// (messaging section 13.2).
pub const MAX_ATTACHMENT_SIZE: u64 = 100 * 1024 * 1024;

/// How long a lease keeps a sealed attachment, in seconds: 30 days (messaging
/// section 10.4).
pub const ATTACHMENT_LEASE_SECS: u64 = 30 * 86_400;

/// Largest part of a message backup, sealed, in bytes: 1 MiB (messaging
/// section 13.2).
pub const MAX_BACKUP_PART_SIZE: usize = 1024 * 1024;

/// Largest index of a message backup, sealed, in bytes: the largest envelope,
/// and 1646 bytes that the seal adds to it (messaging section 11.3).
pub const MAX_SEALED_BACKUP_INDEX_LEN: usize = 1646 + MAX_ENVELOPE_LEN;

/// How long a box lies at the hub, and a code shown by a device that is signed
/// in counts, in seconds: 10 minutes (identity section 22).
pub const APPROVAL_LIFETIME_SECS: u64 = 600;

/// Largest offer of a new device in bytes: the version, both keys and what the
/// seal adds to them.
pub const MAX_APPROVAL_OFFER_LEN: usize = 4096;

/// Largest later message in a box, in bytes: an answer, with room for
/// extensions of the certificate in it.
pub const MAX_APPROVAL_ANSWER_LEN: usize = 12_288;

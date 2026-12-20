//! The signed comment and its record, section by section of
//! `docs/protocol/comments.md`: what verifies, and every refusal with its
//! code, in the order of section 9.

mod support;

use support::*;
use ws_crypto::SigningKey;
use ws_protocol::comment::{
    COMMENT_VERSION, Comment, CommentRecord, PublishedComment, REPLY_TO_EXTENSION, SignedComment,
    SignedCommentRecord,
};
use ws_protocol::limits::{MAX_COMMENT_TEXT_BYTES, MAX_COMMENT_TEXT_CLUSTERS, MAX_TEXT_LEN};
use ws_protocol::post::{DirectoryAnswers, KeyStatus, LanguageTag, PublishCode};
use ws_protocol::{AccountId, ContentId, Error, Extension, KeyId, StructureType, UnixTime};

fn writer() -> AccountId {
    AccountId::from_bytes([0xc1; 16])
}

fn post() -> ContentId {
    ContentId::of(b"the post envelope")
}

fn device() -> SigningKey {
    key("creator")
}

fn hub() -> SigningKey {
    key("hub-media")
}

fn at(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

fn comment(text: &str) -> Comment {
    Comment::new(writer(), post(), now(), text).unwrap()
}

fn answers<'a>(
    device: &'a SigningKey,
    hub: &'a SigningKey,
    status: KeyStatus,
) -> DirectoryAnswers<'a> {
    DirectoryAnswers::from_hub_records()
        .with_device_key(device.verifying_key(), writer(), status)
        .with_hub_media_key(hub.verifying_key(), KeyStatus::Active)
}

/// A comment signed by `device` and a record of it signed by `hub`,
/// received at `now`.
fn published(text: &str) -> (Vec<u8>, Vec<u8>) {
    let signed = comment(text).sign(&device()).unwrap();
    let record = CommentRecord::new(signed.content_id(), post(), writer(), now())
        .sign(&hub())
        .unwrap();
    (record.as_bytes().to_vec(), signed.as_bytes().to_vec())
}

fn viewer(record: &[u8], comment: &[u8]) -> Result<PublishedComment, Error> {
    let (device, hub) = (device(), hub());
    PublishedComment::verify_bytes(
        record,
        comment,
        &answers(&device, &hub, KeyStatus::Active),
        Some(&post()),
        now(),
    )
}

#[test]
fn the_structure_types_have_their_codes_contexts_and_parameter_sets() {
    assert_eq!(StructureType::Comment.code(), 64);
    assert_eq!(StructureType::CommentRecord.code(), 65);
    assert_eq!(
        StructureType::Comment.context().as_bytes(),
        b"whitespace/comments/v1/comment"
    );
    assert_eq!(
        StructureType::CommentRecord.context().as_bytes(),
        b"whitespace/comments/v1/record"
    );
    assert_eq!(
        StructureType::Comment.signature_algorithm(),
        ws_crypto::SignatureAlgorithm::MlDsa65
    );
    assert_eq!(
        StructureType::CommentRecord.signature_algorithm(),
        ws_crypto::SignatureAlgorithm::MlDsa65
    );
}

#[test]
fn a_comment_and_its_record_verify_and_round_trip() {
    let language = LanguageTag::parse("de").unwrap();
    let original = comment("Schöne Farben.").with_language(Some(language));
    let signed = original.sign(&device()).unwrap();
    let record = CommentRecord::new(signed.content_id(), post(), writer(), now())
        .sign(&hub())
        .unwrap();
    let shown = viewer(record.as_bytes(), signed.as_bytes()).unwrap();
    assert_eq!(shown.comment().contents(), &original);
    assert_eq!(shown.comment().id(), signed.content_id());
    assert_eq!(shown.record().contents().received_at(), now());
    assert_eq!(shown.record().contents().post(), post());
    assert_eq!(shown.record().contents().account(), writer());
    // The hub's own check gives the same value.
    let (device, hub) = (device(), hub());
    let verified = SignedComment::from_bytes(signed.as_bytes())
        .unwrap()
        .verify(
            &answers(&device, &hub, KeyStatus::Active),
            &writer(),
            now(),
            now(),
        )
        .unwrap();
    assert_eq!(verified.contents(), &original);
    // What the hub reads back from its own storage is the same comment.
    assert_eq!(signed.read_stored(), Ok(original));
}

#[test]
fn a_comment_moved_to_another_post_is_refused() {
    let signed = comment("About this post.").sign(&device()).unwrap();
    let other = ContentId::of(b"another post");
    let record = CommentRecord::new(signed.content_id(), other, writer(), now())
        .sign(&hub())
        .unwrap();
    // Asked for the other post, the record matches, the comment does not.
    let (device, hub) = (device(), hub());
    assert_eq!(
        PublishedComment::verify_bytes(
            record.as_bytes(),
            signed.as_bytes(),
            &answers(&device, &hub, KeyStatus::Active),
            Some(&other),
            now(),
        )
        .unwrap_err(),
        Error::PublicationMismatch
    );
    // Asked for the right post, the record names another one.
    assert_eq!(
        viewer(record.as_bytes(), signed.as_bytes()).unwrap_err(),
        Error::PublicationMismatch
    );
}

#[test]
fn a_changed_text_is_refused() {
    let (record, mut bytes) = published("Kind words.");
    // Change one byte of the text, keep the signature. The record no
    // longer names these bytes.
    let at = bytes.windows(4).position(|w| w == b"Kind").unwrap();
    bytes[at] = b'M';
    assert_eq!(
        viewer(&record, &bytes).unwrap_err(),
        Error::PublicationMismatch
    );
    // With a record for the changed bytes, the signature fails.
    let changed = CommentRecord::new(ContentId::of(&bytes), post(), writer(), now())
        .sign(&hub())
        .unwrap();
    assert_eq!(
        viewer(changed.as_bytes(), &bytes).unwrap_err(),
        Error::BadSignature
    );
}

#[test]
fn a_wrong_key_is_refused() {
    let signed = comment("Signed by a stranger.")
        .sign(&key("other-creator"))
        .unwrap();
    let record = CommentRecord::new(signed.content_id(), post(), writer(), now())
        .sign(&hub())
        .unwrap();
    // The directory lists no such device key.
    assert_eq!(
        viewer(record.as_bytes(), signed.as_bytes()).unwrap_err(),
        Error::WrongSigner
    );
    // The key acts for another account.
    let other = key("other-creator");
    let hub = hub();
    let directory = DirectoryAnswers::from_hub_records()
        .with_device_key(
            other.verifying_key(),
            AccountId::from_bytes([9; 16]),
            KeyStatus::Active,
        )
        .with_hub_media_key(hub.verifying_key(), KeyStatus::Active);
    assert_eq!(
        PublishedComment::verify_bytes(
            record.as_bytes(),
            signed.as_bytes(),
            &directory,
            Some(&post()),
            now()
        )
        .unwrap_err(),
        Error::WrongSigner
    );
}

#[test]
fn a_record_signed_by_another_key_is_refused() {
    let signed = comment("Fine.").sign(&device()).unwrap();
    let record = CommentRecord::new(signed.content_id(), post(), writer(), now())
        .sign(&key("hub-grant"))
        .unwrap();
    assert_eq!(
        viewer(record.as_bytes(), signed.as_bytes()).unwrap_err(),
        Error::WrongSigner
    );
    // A revoked hub media key signs no record a viewer accepts.
    let good = CommentRecord::new(signed.content_id(), post(), writer(), now())
        .sign(&hub())
        .unwrap();
    let (device, hub) = (device(), hub());
    let revoked = DirectoryAnswers::from_hub_records()
        .with_device_key(device.verifying_key(), writer(), KeyStatus::Active)
        .with_hub_media_key(hub.verifying_key(), KeyStatus::RevokedAt(at(1)));
    assert_eq!(
        PublishedComment::verify_bytes(good.as_bytes(), signed.as_bytes(), &revoked, None, now())
            .unwrap_err(),
        Error::WrongSigner
    );
}

#[test]
fn revocation_counts_by_the_receipt_time_in_the_record() {
    let signed = comment("Before the theft.").sign(&device()).unwrap();
    let record = |received: u64| {
        CommentRecord::new(signed.content_id(), post(), writer(), at(received))
            .sign(&hub())
            .unwrap()
    };
    let (device, hub) = (device(), hub());
    let directory = answers(&device, &hub, KeyStatus::RevokedAt(at(NOW)));
    let check = |received: u64| {
        PublishedComment::verify_bytes(
            record(received).as_bytes(),
            signed.as_bytes(),
            &directory,
            None,
            now(),
        )
        .map(|_| ())
    };
    assert_eq!(check(NOW - 1), Ok(()));
    assert_eq!(check(NOW), Err(Error::WrongSigner));
    // A comment received after the revocation: refused, also when the
    // record is ahead of the viewer's clock within the skew.
    assert_eq!(check(NOW + 1), Err(Error::WrongSigner));
}

#[test]
fn the_record_names_the_account_and_the_comment_names_it_too() {
    let other = AccountId::from_bytes([0xc2; 16]);
    // The comment names another account than the record; the key acts
    // for the record's account.
    let signed = Comment::new(other, post(), now(), "Whose?")
        .unwrap()
        .sign(&device())
        .unwrap();
    let record = CommentRecord::new(signed.content_id(), post(), writer(), now())
        .sign(&hub())
        .unwrap();
    assert_eq!(
        viewer(record.as_bytes(), signed.as_bytes()).unwrap_err(),
        Error::WrongAccount
    );
}

#[test]
fn times_ahead_of_the_skew_are_not_yet_valid() {
    let ahead = Comment::new(writer(), post(), at(NOW + 301), "From the future.")
        .unwrap()
        .sign(&device())
        .unwrap();
    let record = CommentRecord::new(ahead.content_id(), post(), writer(), now())
        .sign(&hub())
        .unwrap();
    assert_eq!(
        viewer(record.as_bytes(), ahead.as_bytes()).unwrap_err(),
        Error::NotYetValid
    );
    let within = Comment::new(writer(), post(), at(NOW + 300), "Just in time.")
        .unwrap()
        .sign(&device())
        .unwrap();
    let record = CommentRecord::new(within.content_id(), post(), writer(), now())
        .sign(&hub())
        .unwrap();
    assert!(viewer(record.as_bytes(), within.as_bytes()).is_ok());
    // A record received ahead of the skew.
    let late = CommentRecord::new(within.content_id(), post(), writer(), at(NOW + 301))
        .sign(&hub())
        .unwrap();
    assert_eq!(
        viewer(late.as_bytes(), within.as_bytes()).unwrap_err(),
        Error::NotYetValid
    );
}

#[test]
fn envelopes_of_the_wrong_type_are_refused() {
    let (record, comment) = published("Typed.");
    // A comment given as a record, and the reverse.
    assert_eq!(
        viewer(&comment, &comment).unwrap_err(),
        Error::WrongStructureType
    );
    let device = device();
    let directory = DirectoryAnswers::from_hub_records().with_device_key(
        device.verifying_key(),
        writer(),
        KeyStatus::Active,
    );
    let as_comment = SignedComment::from_bytes(&record).unwrap();
    // The record's signer is not a device key at all.
    assert_eq!(
        as_comment
            .verify(&directory, &writer(), now(), now())
            .unwrap_err(),
        Error::WrongSigner
    );
    // A post signed by the device key is not a comment.
    let payload = comment_payload_of(&comment);
    let as_post = EnvelopeSpec::new(StructureType::Post, payload, &device).build();
    assert_eq!(
        SignedComment::from_bytes(&as_post)
            .unwrap()
            .verify(&directory, &writer(), now(), now())
            .unwrap_err(),
        Error::WrongStructureType
    );
}

fn comment_payload_of(envelope: &[u8]) -> Vec<u8> {
    let len = u32::from_be_bytes(envelope[38..42].try_into().unwrap()) as usize;
    envelope[42..42 + len].to_vec()
}

/// A comment payload written by hand, with the text bytes `text` and the
/// extension list `tail`.
fn raw(text: &[u8], tail: &[u8]) -> Vec<u8> {
    let mut out = vec![COMMENT_VERSION];
    out.extend(writer().as_bytes());
    out.extend(post().to_bytes());
    out.extend(NOW.to_be_bytes());
    out.push(0);
    out.extend(u16::try_from(text.len()).unwrap().to_be_bytes());
    out.extend(text);
    out.extend(tail);
    out
}

fn hub_check(payload: Vec<u8>) -> Result<(), Error> {
    let device = device();
    let bytes = EnvelopeSpec::new(StructureType::Comment, payload, &device).build();
    let directory = DirectoryAnswers::from_hub_records().with_device_key(
        device.verifying_key(),
        writer(),
        KeyStatus::Active,
    );
    SignedComment::from_bytes(&bytes)?
        .verify(&directory, &writer(), now(), now())
        .map(|_| ())
}

#[test]
fn every_parse_refusal_reaches_the_verifier_with_its_code() {
    assert_eq!(hub_check(raw(b"ok", &[0])), Ok(()));
    let mut version = raw(b"ok", &[0]);
    version[0] = 2;
    assert_eq!(hub_check(version), Err(Error::UnknownVersion));
    let mut algorithm = raw(b"ok", &[0]);
    algorithm[17] = 0x02;
    assert_eq!(hub_check(algorithm), Err(Error::UnsupportedAlgorithm));
    assert_eq!(hub_check(raw(b"", &[0])), Err(Error::Malformed));
    assert_eq!(hub_check(raw(b"a\rb", &[0])), Err(Error::Malformed));
    assert_eq!(hub_check(raw(b"a\xc3", &[0])), Err(Error::Malformed));
    assert_eq!(hub_check(raw(b"ok", &[0, 0])), Err(Error::Malformed));
    let reply = [1, 0, REPLY_TO_EXTENSION.to_be_bytes()[1], 0, 1, 7];
    assert_eq!(
        hub_check(raw(b"ok", &reply)),
        Err(Error::UnknownCriticalExtension)
    );
    // An optional extension is kept.
    assert_eq!(hub_check(raw(b"ok", &[1, 0, 3, 0, 1, 7])), Ok(()));
    let mut language = raw(b"ok", &[0]);
    language[58] = 36;
    assert_eq!(hub_check(language), Err(Error::OverLimit));
}

#[test]
fn the_text_limits_hold_at_and_one_past_the_bound() {
    // The format rule counts bytes: 65535 is the most a comment holds.
    let longest = "a".repeat(MAX_TEXT_LEN);
    assert!(Comment::new(writer(), post(), now(), &longest).is_ok());
    assert_eq!(
        Comment::new(writer(), post(), now(), &format!("{longest}a")).unwrap_err(),
        Error::OverLimit
    );
    // The publish rule counts grapheme clusters: 2000 is the most.
    let at_limit = "ä".repeat(MAX_COMMENT_TEXT_CLUSTERS);
    assert_eq!(comment(&at_limit).check_publishable(), Ok(()));
    let over = format!("{at_limit}a");
    assert_eq!(
        comment(&over).check_publishable(),
        Err(PublishCode::TooLong)
    );
    // And bytes: 10000 is the most, here in 1250 clusters of 8 bytes.
    let at_bytes = "👍🏽".repeat(MAX_COMMENT_TEXT_BYTES / 8);
    assert_eq!(at_bytes.len(), MAX_COMMENT_TEXT_BYTES);
    assert_eq!(comment(&at_bytes).check_publishable(), Ok(()));
    assert_eq!(
        comment(&format!("{at_bytes}a")).check_publishable(),
        Err(PublishCode::TooLong)
    );
}

#[test]
fn records_that_conflict_are_told_apart_from_resigned_ones() {
    let (record, _) = published("Once.");
    let hub = hub();
    let directory = DirectoryAnswers::from_hub_records()
        .with_hub_media_key(hub.verifying_key(), KeyStatus::Active);
    let a = SignedCommentRecord::from_bytes(&record)
        .unwrap()
        .verify(&directory, now())
        .unwrap();
    let fields = a.contents();
    let same = CommentRecord::new(
        fields.comment(),
        fields.post(),
        fields.account(),
        fields.received_at(),
    )
    .with_extensions(vec![Extension::new(1, b"x").unwrap()])
    .unwrap()
    .sign(&hub)
    .unwrap();
    let b = same.verify(&directory, now()).unwrap();
    assert!(!a.conflicts_with(&b));
    let later = CommentRecord::new(
        fields.comment(),
        fields.post(),
        fields.account(),
        at(NOW - 1),
    )
    .sign(&hub)
    .unwrap()
    .verify(&directory, now())
    .unwrap();
    assert!(a.conflicts_with(&later));
    let other_post = CommentRecord::new(
        fields.comment(),
        ContentId::of(b"x"),
        fields.account(),
        fields.received_at(),
    )
    .sign(&hub)
    .unwrap()
    .verify(&directory, now())
    .unwrap();
    assert!(a.conflicts_with(&other_post));
    let other_comment =
        CommentRecord::new(ContentId::of(b"y"), fields.post(), fields.account(), at(1))
            .sign(&hub)
            .unwrap()
            .verify(&directory, now())
            .unwrap();
    assert!(!a.conflicts_with(&other_comment));
    // The key id is the hub media key's.
    assert_eq!(a.signer(), KeyId::of(hub.verifying_key()));
}

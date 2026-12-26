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
use ws_protocol::limits::MAX_TEXT_LEN;
use ws_protocol::post::{DirectoryAnswers, KeyStatus, LanguageTag};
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
    // A comment given as a record: the type is refused before its signer is
    // looked up.
    assert_eq!(
        viewer(signed.as_bytes(), signed.as_bytes()).unwrap_err(),
        Error::WrongStructureType
    );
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
    assert_eq!(hub_check(raw(longest.as_bytes(), &[0])), Ok(()));
    assert_eq!(
        Comment::new(writer(), post(), now(), &format!("{longest}a")).unwrap_err(),
        Error::OverLimit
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

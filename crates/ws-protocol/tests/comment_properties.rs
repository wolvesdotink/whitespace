//! Property tests for the signed comment and its record: round trips,
//! tamper detection, panic-free parsing, truncation and the binding of a
//! comment to its post.

mod support;

use std::sync::OnceLock;

use proptest::prelude::*;
use proptest::sample::Index;
use support::*;
use ws_crypto::SigningKey;
use ws_protocol::comment::{
    Comment, CommentRecord, PublishedComment, SignedComment, SignedCommentRecord,
};
use ws_protocol::post::{DirectoryAnswers, KeyStatus, LanguageTag, is_refused_code_point};
use ws_protocol::{AccountId, ContentId, Error, Extension, StructureType, UnixTime};

// Signing is the slow part, so properties that sign run fewer cases.
const SIGNING_CASES: u32 = 48;

fn creator() -> &'static SigningKey {
    static KEY: OnceLock<SigningKey> = OnceLock::new();
    KEY.get_or_init(|| key("creator"))
}

fn hub_media() -> &'static SigningKey {
    static KEY: OnceLock<SigningKey> = OnceLock::new();
    KEY.get_or_init(|| key("hub-media"))
}

fn extensions() -> impl Strategy<Value = Vec<Extension>> {
    prop::collection::btree_map(0u16..200, prop::collection::vec(any::<u8>(), 0..16), 0..3)
        .prop_map(|map| {
            map.into_iter()
                .map(|(k, v)| Extension::new(2 * k + 1, &v).unwrap())
                .collect()
        })
}

/// Text that passes the format rule: any characters but the refused ones.
fn text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        any::<char>().prop_filter("allowed", |c| !is_refused_code_point(*c)),
        1..40,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

fn language() -> impl Strategy<Value = Option<LanguageTag>> {
    prop::option::of("[a-z]{2,3}(-[a-z]{4})?(-([a-z]{2}|[0-9]{3}))?")
        .prop_map(|tag| tag.map(|t| LanguageTag::parse(&t).unwrap()))
}

fn comment() -> impl Strategy<Value = Comment> {
    (
        any::<[u8; 16]>(),
        any::<[u8; 8]>(),
        0..=NOW + 300,
        language(),
        text(),
        extensions(),
    )
        .prop_map(|(account, post, created, language, text, ext)| {
            Comment::new(
                AccountId::from_bytes(account),
                ContentId::of(&post),
                UnixTime::from_secs(created),
                &text,
            )
            .unwrap()
            .with_language(language)
            .with_extensions(ext)
            .unwrap()
        })
}

fn directory_for(account: AccountId) -> DirectoryAnswers<'static> {
    DirectoryAnswers::from_hub_records()
        .with_device_key(creator().verifying_key(), account, KeyStatus::Active)
        .with_hub_media_key(hub_media().verifying_key(), KeyStatus::Active)
}

/// The hub's check of `bytes` as a comment of `account`, received at now.
fn check(bytes: &[u8], account: &AccountId, now: UnixTime) -> Result<Comment, Error> {
    SignedComment::from_bytes(bytes)?
        .verify(&directory_for(*account), account, support::now(), now)
        .map(|v| v.contents().clone())
}

/// A record of the signed comment `bytes`, received at now.
fn record_of(bytes: &[u8], c: &Comment) -> Vec<u8> {
    CommentRecord::new(ContentId::of(bytes), c.post(), c.account(), now())
        .sign(hub_media())
        .unwrap()
        .as_bytes()
        .to_vec()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(SIGNING_CASES))]

    #[test]
    fn comments_round_trip_and_resist_bit_flips(
        c in comment(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = c.sign(creator()).unwrap();
        prop_assert_eq!(check(signed.as_bytes(), &c.account(), now()), Ok(c.clone()));
        let mut flipped = signed.as_bytes().to_vec();
        let i = index.index(flipped.len());
        flipped[i] ^= 1 << bit;
        prop_assert!(check(&flipped, &c.account(), now()).is_err());
    }

    #[test]
    fn a_published_comment_verifies_only_under_its_own_post(
        c in comment(), other in any::<[u8; 8]>(),
    ) {
        let signed = c.sign(creator()).unwrap();
        let record = record_of(signed.as_bytes(), &c);
        let directory = directory_for(c.account());
        let shown = PublishedComment::verify_bytes(
            &record, signed.as_bytes(), &directory, Some(&c.post()), now(),
        ).unwrap();
        prop_assert_eq!(shown.comment().contents(), &c);
        let other = ContentId::of(&other);
        prop_assume!(other != c.post());
        prop_assert_eq!(
            PublishedComment::verify_bytes(&record, signed.as_bytes(), &directory, Some(&other), now())
                .unwrap_err(),
            Error::PublicationMismatch
        );
    }

    #[test]
    fn truncated_payloads_are_malformed(c in comment(), cut in any::<Index>()) {
        let payload = c.to_payload_bytes().unwrap();
        let len = cut.index(payload.len()).max(1);
        let bytes = EnvelopeSpec::new(StructureType::Comment, payload[..len].to_vec(), creator()).build();
        prop_assert_eq!(check(&bytes, &c.account(), now()), Err(Error::Malformed));
    }

    #[test]
    fn signed_payloads_of_random_bytes_never_panic(
        payload in prop::collection::vec(any::<u8>(), 1..400),
    ) {
        let bytes = EnvelopeSpec::new(StructureType::Comment, payload.clone(), creator()).build();
        let account = AccountId::from_bytes(payload.get(1..17).and_then(|a| a.try_into().ok()).unwrap_or([0; 16]));
        // Whatever verifies encodes back to the same payload.
        if let Ok(c) = check(&bytes, &account, UnixTime::from_secs(u64::MAX)) {
            prop_assert_eq!(c.to_payload_bytes().unwrap(), payload);
        }
    }

    #[test]
    fn mutated_valid_payloads_never_panic_and_reencode(
        c in comment(), index in any::<Index>(), byte in any::<u8>(),
    ) {
        let mut payload = c.to_payload_bytes().unwrap();
        let i = index.index(payload.len());
        payload[i] = byte;
        let bytes = EnvelopeSpec::new(StructureType::Comment, payload.clone(), creator()).build();
        if let Ok(parsed) = check(&bytes, &c.account(), UnixTime::from_secs(u64::MAX)) {
            prop_assert_eq!(parsed.to_payload_bytes().unwrap(), payload);
        }
    }
}

fn record() -> impl Strategy<Value = CommentRecord> {
    (
        any::<[u8; 8]>(),
        any::<[u8; 8]>(),
        any::<[u8; 16]>(),
        0..=NOW,
        extensions(),
    )
        .prop_map(|(comment, post, account, received, ext)| {
            CommentRecord::new(
                ContentId::of(&comment),
                ContentId::of(&post),
                AccountId::from_bytes(account),
                UnixTime::from_secs(received),
            )
            .with_extensions(ext)
            .unwrap()
        })
}

fn open_record(bytes: &[u8]) -> Result<CommentRecord, Error> {
    let directory = DirectoryAnswers::from_hub_records()
        .with_hub_media_key(hub_media().verifying_key(), KeyStatus::Active);
    SignedCommentRecord::from_bytes(bytes)?
        .verify(&directory, UnixTime::from_secs(u64::MAX))
        .map(|v| v.contents().clone())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(SIGNING_CASES))]

    #[test]
    fn records_round_trip_and_resist_bit_flips(
        r in record(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = r.sign(hub_media()).unwrap();
        prop_assert_eq!(open_record(signed.as_bytes()), Ok(r));
        let mut flipped = signed.as_bytes().to_vec();
        let i = index.index(flipped.len());
        flipped[i] ^= 1 << bit;
        prop_assert!(open_record(&flipped).is_err());
    }

    #[test]
    fn truncated_records_are_malformed(r in record(), cut in any::<Index>()) {
        let payload = r.to_payload_bytes().unwrap();
        let len = cut.index(payload.len()).max(1);
        let bytes = EnvelopeSpec::new(StructureType::CommentRecord, payload[..len].to_vec(), hub_media()).build();
        prop_assert_eq!(open_record(&bytes), Err(Error::Malformed));
    }

    #[test]
    fn mutated_records_never_panic_and_reencode(
        r in record(), index in any::<Index>(), byte in any::<u8>(),
    ) {
        let mut payload = r.to_payload_bytes().unwrap();
        let i = index.index(payload.len());
        payload[i] = byte;
        let bytes = EnvelopeSpec::new(StructureType::CommentRecord, payload.clone(), hub_media()).build();
        if let Ok(parsed) = open_record(&bytes) {
            prop_assert_eq!(parsed.to_payload_bytes().unwrap(), payload);
        }
    }
}

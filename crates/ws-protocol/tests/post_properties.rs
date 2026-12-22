//! Property tests for the post format: round trips, tamper detection,
//! panic-free parsing, truncation, unknown blocks and the text rules.

mod support;

use core::num::{NonZeroU16, NonZeroU32};
use std::sync::OnceLock;

use proptest::prelude::*;
use proptest::sample::Index;
use support::posts::sign_post;
use support::*;
use ws_crypto::SigningKey;
use ws_protocol::{
    AccountId, ContentId, Error, Extension, StructureType, UnixTime,
    post::{
        AspectRatio, AudioBlock, Block, DirectoryAnswers, ImageBlock, KeyStatus, LanguageTag, Post,
        Publication, Receipts, SignedPost, SignedPublication, TextBlock, UnsupportedBlock,
        VerifiedPost, VideoBlock, is_refused_code_point,
    },
};

// Signing is the slow part, so properties that sign run fewer cases.
const SIGNING_CASES: u32 = 48;

fn creator() -> &'static SigningKey {
    static KEY: OnceLock<SigningKey> = OnceLock::new();
    KEY.get_or_init(|| key("creator"))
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

fn aspect_ratio() -> impl Strategy<Value = AspectRatio> {
    prop::sample::select(AspectRatio::ALL.to_vec())
}

/// A block of a type version 1 does not know, with any body.
fn unknown_block() -> impl Strategy<Value = Block> {
    (5u16..=u16::MAX, prop::collection::vec(any::<u8>(), 0..64))
        .prop_map(|(kind, body)| Block::Unsupported(UnsupportedBlock::new(kind, &body).unwrap()))
}

/// A block with media: an image, a video with or without a poster, or a
/// recording with or without a cover. Its originals come from one seed.
fn media_block() -> impl Strategy<Value = Block> {
    let alt = prop::option::of(text()).prop_map(Option::unwrap_or_default);
    let size = any::<[NonZeroU16; 2]>();
    let fields = ((aspect_ratio(), size), any::<NonZeroU32>(), text(), alt);
    (0..5, any::<[u8; 8]>(), fields, extensions()).prop_map(
        |(kind, seed, ((ratio, size), ms, title, alt), e)| {
            let original = ContentId::of(&seed);
            let picture = ContentId::of(&seed[1..]);
            if kind == 0 {
                let block = ImageBlock::new(original, ratio, &alt).unwrap();
                return Block::Image(block.with_extensions(e).unwrap());
            }
            if kind == 1 || kind == 2 {
                let poster = (kind == 1).then_some(picture);
                let block = VideoBlock::new(original, size, ms, poster, &alt).unwrap();
                return Block::Video(block.with_extensions(e).unwrap());
            }
            let mut block = AudioBlock::new(original, ms, &title).unwrap();
            if kind == 3 {
                block = block.with_cover(picture, &alt).unwrap();
            }
            Block::Audio(block.with_extensions(e).unwrap())
        },
    )
}

/// A block of any type, known or not.
fn block() -> impl Strategy<Value = Block> {
    prop_oneof![
        (text(), extensions()).prop_map(|(t, e)| {
            Block::Text(TextBlock::new(&t).unwrap().with_extensions(e).unwrap())
        }),
        media_block(),
        unknown_block(),
    ]
}

/// A well-formed RFC 5646 tag: a language, then optionally a script, a
/// region, a variant, an extension and a private use part. At most 34
/// bytes.
fn language_tag() -> impl Strategy<Value = String> {
    "[a-z]{2,3}(-[a-z]{4})?(-([a-z]{2}|[0-9]{3}))?(-([a-z0-9]{5,6}|[0-9][a-z0-9]{3}))?(-[a-wyz]-[a-z0-9]{2,3})?(-x-[a-z0-9]{1,3})?"
}

fn language() -> impl Strategy<Value = Option<LanguageTag>> {
    prop::option::of(language_tag()).prop_map(|tag| tag.map(|t| LanguageTag::parse(&t).unwrap()))
}

fn post() -> impl Strategy<Value = Post> {
    (
        any::<[u8; 16]>(),
        0..=NOW + 300,
        language(),
        any::<bool>(),
        any::<[u8; 8]>(),
        prop::collection::vec(block(), 1..6),
        extensions(),
    )
        .prop_map(
            |(account, created, language, label, manifest, blocks, ext)| {
                // Drop blocks that repeat an original.
                let mut seen = std::collections::BTreeSet::new();
                let blocks: Vec<Block> = blocks
                    .into_iter()
                    .filter(|b| match b {
                        Block::Image(image) => seen.insert(image.original()),
                        Block::Video(video) => {
                            let free = seen.insert(video.original());
                            video.poster().is_none_or(|id| seen.insert(id)) && free
                        }
                        Block::Audio(audio) => {
                            let free = seen.insert(audio.original());
                            audio.cover().is_none_or(|id| seen.insert(id)) && free
                        }
                        Block::Text(_) | Block::Unsupported(_) => true,
                    })
                    .collect();
                Post::new(
                    AccountId::from_bytes(account),
                    UnixTime::from_secs(created),
                    Some(ContentId::of(&manifest)),
                    blocks,
                )
                .unwrap()
                .with_language(language)
                .with_paid_partnership(label)
                .with_extensions(ext)
                .unwrap()
            },
        )
}

/// Verifies `bytes` as a post of `account` signed by "creator", not
/// revoked, with receipts at `now` that name no manifest and no manifest
/// given. Only a post without media can verify this way.
fn check(bytes: &[u8], account: &AccountId, now: UnixTime) -> Result<VerifiedPost, Error> {
    let directory = DirectoryAnswers::from_hub_records().with_device_key(
        creator().verifying_key(),
        *account,
        KeyStatus::Active,
    );
    SignedPost::from_bytes(bytes)?
        .verify(&directory, account, &Receipts::new(now, None), None, now)
        .map(|(post, _)| post)
}

/// Parses `bytes` as a post, without the media checks, which need a
/// manifest. Errors before the binding to the receipts and the manifest
/// are those of the format.
fn open(bytes: &[u8], account: &AccountId) -> Result<(), Error> {
    match check(bytes, account, now()) {
        Err(Error::PublicationMismatch | Error::ManifestMismatch) | Ok(_) => Ok(()),
        Err(e) => Err(e),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(SIGNING_CASES))]

    #[test]
    fn posts_round_trip_and_resist_bit_flips(
        p in post(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = p.sign(creator()).unwrap();
        prop_assert_eq!(open(signed.as_bytes(), &p.account()), Ok(()));
        // Parsing gives the same post: without media binding, a post with
        // a manifest stops at the binding, so compare the payloads.
        let bytes = signed.as_bytes();
        let payload_len = u32::from_be_bytes(bytes[38..42].try_into().unwrap()) as usize;
        prop_assert_eq!(&bytes[42..42 + payload_len], &p.to_payload_bytes().unwrap()[..]);
        let mut flipped = bytes.to_vec();
        let i = index.index(flipped.len());
        flipped[i] ^= 1 << bit;
        prop_assert!(open(&flipped, &p.account()).is_err());
    }

    #[test]
    fn text_posts_verify_to_the_same_value(
        blocks in prop::collection::vec(prop_oneof![
            text().prop_map(|t| Block::Text(TextBlock::new(&t).unwrap())),
            unknown_block(),
        ], 1..6),
    ) {
        let p = Post::new(account(), now(), None, blocks).unwrap();
        let verified = check(&sign_post(&p, creator()), &account(), now()).unwrap();
        prop_assert_eq!(verified.contents(), &p);
    }

    #[test]
    fn truncated_payloads_are_malformed(p in post(), cut in any::<Index>()) {
        let payload = p.to_payload_bytes().unwrap();
        let len = cut.index(payload.len()).max(1);
        let bytes = EnvelopeSpec::new(StructureType::Post, payload[..len].to_vec(), creator()).build();
        prop_assert_eq!(open(&bytes, &p.account()), Err(Error::Malformed));
    }

    #[test]
    fn signed_payloads_of_random_bytes_never_panic(
        payload in prop::collection::vec(any::<u8>(), 1..400),
    ) {
        let bytes = EnvelopeSpec::new(StructureType::Post, payload.clone(), creator()).build();
        let account = AccountId::from_bytes(payload.get(1..17).and_then(|a| a.try_into().ok()).unwrap_or([0; 16]));
        // Whatever verifies encodes back to the same payload.
        if let Ok(v) = check(&bytes, &account, UnixTime::from_secs(u64::MAX)) {
            prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
        }
    }

    #[test]
    fn mutated_valid_payloads_never_panic_and_reencode(
        p in post(), index in any::<Index>(), byte in any::<u8>(),
    ) {
        let mut payload = p.to_payload_bytes().unwrap();
        let i = index.index(payload.len());
        payload[i] = byte;
        let bytes = EnvelopeSpec::new(StructureType::Post, payload.clone(), creator()).build();
        if let Ok(v) = check(&bytes, &p.account(), UnixTime::from_secs(u64::MAX)) {
            prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
        }
    }
}

fn hub_media() -> &'static SigningKey {
    static KEY: OnceLock<SigningKey> = OnceLock::new();
    KEY.get_or_init(|| key("hub-media"))
}

/// A publication record with times in order: received at `received`,
/// published `delay` seconds later, and a manifest received at most that
/// late, if any.
fn publication() -> impl Strategy<Value = Publication> {
    (
        any::<[u8; 8]>(),
        any::<[u8; 16]>(),
        0..=NOW,
        0..=300u64,
        prop::option::of((any::<[u8; 8]>(), 0..=NOW + 300)),
        extensions(),
    )
        .prop_map(|(post, account, received, delay, manifest, ext)| {
            let published = received + delay;
            let manifest = manifest
                .map(|(seed, at)| (ContentId::of(&seed), UnixTime::from_secs(at.min(published))));
            Publication::new(
                ContentId::of(&post),
                AccountId::from_bytes(account),
                Receipts::new(UnixTime::from_secs(received), manifest),
                UnixTime::from_secs(published),
            )
            .unwrap()
            .with_extensions(ext)
            .unwrap()
        })
}

fn open_record(bytes: &[u8]) -> Result<Publication, Error> {
    let directory = DirectoryAnswers::from_hub_records()
        .with_hub_media_key(hub_media().verifying_key(), KeyStatus::Active);
    SignedPublication::from_bytes(bytes)?
        .verify(&directory, UnixTime::from_secs(u64::MAX))
        .map(|v| v.contents().clone())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(SIGNING_CASES))]

    #[test]
    fn records_round_trip_and_resist_bit_flips(
        r in publication(), index in any::<Index>(), bit in 0u8..8,
    ) {
        let signed = r.sign(hub_media()).unwrap();
        prop_assert_eq!(open_record(signed.as_bytes()), Ok(r));
        let mut flipped = signed.as_bytes().to_vec();
        let i = index.index(flipped.len());
        flipped[i] ^= 1 << bit;
        prop_assert!(open_record(&flipped).is_err());
    }

    #[test]
    fn truncated_records_are_malformed(r in publication(), cut in any::<Index>()) {
        let payload = r.to_payload_bytes().unwrap();
        let len = cut.index(payload.len()).max(1);
        let bytes = EnvelopeSpec::new(StructureType::Publication, payload[..len].to_vec(), hub_media()).build();
        prop_assert_eq!(open_record(&bytes), Err(Error::Malformed));
    }

    #[test]
    fn mutated_records_never_panic_and_reencode(
        r in publication(), index in any::<Index>(), byte in any::<u8>(),
    ) {
        let mut payload = r.to_payload_bytes().unwrap();
        let i = index.index(payload.len());
        payload[i] = byte;
        let bytes = EnvelopeSpec::new(StructureType::Publication, payload.clone(), hub_media()).build();
        if let Ok(parsed) = open_record(&bytes) {
            prop_assert_eq!(parsed.to_payload_bytes().unwrap(), payload);
            prop_assert!(parsed.published_at() >= parsed.received_at());
            if let Some((_, at)) = parsed.manifest() {
                prop_assert!(at <= parsed.published_at());
            }
        }
    }
}

proptest! {
    #[test]
    fn a_key_counts_exactly_for_receipts_before_its_revocation(
        received in any::<u64>(), revoked in prop::option::of(any::<u64>()),
    ) {
        let key = creator();
        let status = revoked.map_or(KeyStatus::Active, |r| KeyStatus::RevokedAt(UnixTime::from_secs(r)));
        let directory = DirectoryAnswers::from_hub_records().with_device_key(key.verifying_key(), account(), status);
        let standing = directory.device_key(&ws_protocol::KeyId::of(key.verifying_key())).unwrap();
        let counts = standing.check_received(UnixTime::from_secs(received)).is_ok();
        prop_assert_eq!(counts, revoked.is_none_or(|r| received < r));
    }

    #[test]
    fn the_format_rule_refuses_exactly_the_listed_code_points(s in "\\PC{0,20}", c in any::<char>()) {
        let text = format!("x{s}{c}");
        let refused = text.chars().any(is_refused_code_point);
        prop_assert_eq!(TextBlock::new(&text).is_err(), refused);
        let listed = matches!(c, '\0'..='\u{9}' | '\u{B}'..='\u{1F}' | '\u{7F}'..='\u{9F}'
            | '\u{61C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
        prop_assert_eq!(is_refused_code_point(c), listed);
    }

    #[test]
    fn well_formed_language_tags_parse(tag in language_tag()) {
        prop_assert_eq!(LanguageTag::parse(&tag).map(|t| t.as_str().to_owned()), Ok(tag));
    }

    #[test]
    fn language_tags_never_panic_and_keep_their_bytes(tag in "[a-zA-Z0-9-]{0,40}") {
        match LanguageTag::parse(&tag) {
            Ok(parsed) => {
                prop_assert_eq!(parsed.as_str(), tag.as_str());
                prop_assert!(tag.len() <= 35 && !tag.is_empty());
                prop_assert!(!tag.bytes().any(|b| b.is_ascii_uppercase()));
                prop_assert!(!tag.contains("--") && !tag.starts_with('-') && !tag.ends_with('-'));
                // A one-character last subtag is a private use subtag:
                // an extension singleton, x included, never ends a tag.
                let subtags: Vec<&str> = tag.split('-').collect();
                let (last, before) = subtags.split_last().unwrap();
                prop_assert!(last.len() > 1 || before.contains(&"x"));
            }
            Err(e) => prop_assert!(e == Error::Malformed || (e == Error::OverLimit && tag.len() > 35)),
        }
    }

    #[test]
    fn a_tag_with_a_dangling_singleton_is_refused(tag in language_tag(), singleton in "[a-wyz0-9]") {
        let dangling = format!("{tag}-{singleton}");
        if !dangling.contains("-x-") && dangling.len() <= 35 {
            prop_assert_eq!(LanguageTag::parse(&dangling), Err(Error::Malformed));
        }
    }

    #[test]
    fn unsupported_blocks_of_unknown_types_take_any_body(
        kind in 5u16..=u16::MAX, body in prop::collection::vec(any::<u8>(), 0..200),
    ) {
        let block = UnsupportedBlock::new(kind, &body).unwrap();
        prop_assert_eq!(block.kind(), kind);
        prop_assert_eq!(block.body(), &body[..]);
    }

    #[test]
    fn aspect_ratio_match_is_rounding_of_one_side(
        ratio in aspect_ratio(), base in 1u32..2000,
    ) {
        let (a, b) = ratio.ratio();
        // Exact multiples match, and so does the rounded height of any
        // width.
        prop_assert!(ratio.matches(a * base, b * base));
        let width = a * base + 1;
        let height = ((u64::from(width) * u64::from(b) * 2 + u64::from(a)) / (2 * u64::from(a))) as u32;
        prop_assert!(ratio.matches(width, height));
        prop_assert!(!ratio.matches(width, height + b + 1));
    }
}

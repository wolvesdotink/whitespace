//! Property tests for the post format: round trips, tamper detection,
//! panic-free parsing, truncation, unknown blocks and the text rules.

mod support;

use std::sync::OnceLock;

use proptest::prelude::*;
use proptest::sample::Index;
use support::posts::sign_post;
use support::*;
use ws_crypto::SigningKey;
use ws_protocol::{
    AccountId, ContentId, Error, Extension, StructureType, UnixTime,
    post::{
        AspectRatio, Block, ImageBlock, LanguageTag, Post, SignedPost, TextBlock, UnsupportedBlock,
        is_refused_code_point,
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
    (3u16..=u16::MAX, prop::collection::vec(any::<u8>(), 0..64))
        .prop_map(|(kind, body)| Block::Unsupported(UnsupportedBlock::new(kind, &body).unwrap()))
}

/// A block: text, an image of one of the given originals, or unknown.
fn block() -> impl Strategy<Value = Block> {
    prop_oneof![
        (text(), extensions()).prop_map(|(t, e)| {
            Block::Text(TextBlock::new(&t).unwrap().with_extensions(e).unwrap())
        }),
        (
            any::<[u8; 8]>(),
            aspect_ratio(),
            prop::option::of(text()),
            extensions()
        )
            .prop_map(|(seed, ratio, alt, e)| {
                Block::Image(
                    ImageBlock::new(ContentId::of(&seed), ratio, alt.as_deref().unwrap_or(""))
                        .unwrap()
                        .with_extensions(e)
                        .unwrap(),
                )
            }),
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
                // Drop image blocks that repeat an original.
                let mut seen = std::collections::BTreeSet::new();
                let blocks: Vec<Block> = blocks
                    .into_iter()
                    .filter(|b| match b {
                        Block::Image(image) => seen.insert(image.original()),
                        _ => true,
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

/// Parses `bytes` as a post, without the media checks, which need a
/// manifest. Errors before the media checks are those of the format.
fn open(bytes: &[u8], account: &AccountId) -> Result<(), Error> {
    match SignedPost::from_bytes(bytes)?.verify(creator().verifying_key(), account, None, now()) {
        Err(Error::ManifestMismatch) | Ok(_) => Ok(()),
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
        let verified = SignedPost::from_bytes(&sign_post(&p, creator()))
            .unwrap()
            .verify(creator().verifying_key(), &account(), None, now())
            .unwrap();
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
        if let Ok(v) = SignedPost::from_bytes(&bytes)
            .and_then(|s| s.verify(creator().verifying_key(), &account, None, UnixTime::from_secs(u64::MAX)))
        {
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
        if let Ok(v) = SignedPost::from_bytes(&bytes).and_then(|s| {
            s.verify(creator().verifying_key(), &p.account(), None, UnixTime::from_secs(u64::MAX))
        }) {
            prop_assert_eq!(v.contents().to_payload_bytes().unwrap(), payload);
        }
    }
}

proptest! {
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
        kind in 3u16..=u16::MAX, body in prop::collection::vec(any::<u8>(), 0..200),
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

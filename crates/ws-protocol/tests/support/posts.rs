//! Media manifests and posts that the posts tests and vectors share.

use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{
    AccountId, ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, SignedManifest, UnixTime,
    VerifiedManifest,
    post::{AspectRatio, Block, ImageBlock, Post, TextBlock},
};

use super::{
    TestKey, account, key, now, other_account, pattern, photo, photo_preview, provider_id,
};

/// Keys that only the posts tests and vectors use, so that the storage
/// vectors, which list every key of [`KEYS`](super::KEYS), stay as they
/// are. "second-device" is a second device key of "account", for a post
/// and a manifest signed by different keys of one account.
pub const POST_KEYS: [TestKey; 1] = [TestKey {
    name: "second-device",
    algorithm: SignatureAlgorithm::MlDsa65,
    seed: [0x14; 32],
}];

/// A second photo, for posts with two images.
pub fn second_photo() -> Vec<u8> {
    pattern(2000)
}

/// A video original, which an image block must not show.
pub fn video() -> Vec<u8> {
    pattern(3000)
}

/// A sound recording, which neither an image nor a video block must show.
pub fn audio() -> Vec<u8> {
    pattern(5000)
}

/// An original of a media type version 1 does not know.
pub fn future_image() -> Vec<u8> {
    pattern(4000)
}

pub fn original(data: &[u8], media_type: MediaType) -> ObjectEntry {
    ObjectEntry::new(
        ContentId::of(data),
        data.len() as u64,
        media_type,
        ObjectRole::Original,
        vec![provider_id("provider")],
    )
    .unwrap()
}

pub fn preview_entry() -> ObjectEntry {
    let preview = photo_preview();
    ObjectEntry::new(
        ContentId::of(&preview),
        preview.len() as u64,
        MediaType::Webp,
        ObjectRole::Preview,
        vec![],
    )
    .unwrap()
}

/// Every manifest the posts tests use, by name, unsigned.
pub fn manifest_named(name: &str) -> Manifest {
    let at = now();
    let one = |account: AccountId, entry: ObjectEntry| Manifest::new(account, at, vec![entry]);
    match name {
        "photo" | "photo-second-device" => one(account(), original(&photo(), MediaType::Jpeg)),
        "two-photos" => Manifest::new(
            account(),
            at,
            vec![
                original(&photo(), MediaType::Jpeg),
                original(&second_photo(), MediaType::Webp),
                preview_entry(),
            ],
        ),
        "story" => Ok(super::story_manifest(at)),
        "video-story" => Manifest::new(
            account(),
            at,
            vec![
                original(&video(), MediaType::Mp4),
                original(&photo(), MediaType::Jpeg),
            ],
        )
        .and_then(|manifest| manifest.with_expiry(at.saturating_add(super::DAY))),
        "other-account" => one(other_account(), original(&photo(), MediaType::Jpeg)),
        "video" => one(account(), original(&video(), MediaType::Mp4)),
        "video-and-audio" => Manifest::new(
            account(),
            at,
            vec![
                original(&video(), MediaType::Mp4),
                original(&photo(), MediaType::Jpeg),
                original(&audio(), MediaType::AudioMp4),
                original(&second_photo(), MediaType::Webp),
                preview_entry(),
            ],
        ),
        "future-image" => one(
            account(),
            original(&future_image(), MediaType::Unknown(200)),
        ),
        other => panic!("unknown manifest {other}"),
    }
    .unwrap()
}

/// The names of [`manifest_named`], in the order of the vector file.
pub const MANIFESTS: [&str; 8] = [
    "photo",
    "photo-second-device",
    "two-photos",
    "story",
    "other-account",
    "video",
    "video-and-audio",
    "future-image",
];

/// The key that signs the manifest `name`: a device key of the account
/// the manifest names, "other-creator" for "other-account",
/// "second-device" for "photo-second-device", the same contents as
/// "photo", and "creator" for every other one.
pub fn manifest_signer(name: &str) -> &'static str {
    match name {
        "other-account" => "other-creator",
        "photo-second-device" => "second-device",
        _ => "creator",
    }
}

/// The account the key `name` acts for: "other-creator" for
/// "other-account", every other device key for "account".
pub fn key_account(name: &str) -> AccountId {
    match name {
        "other-creator" => other_account(),
        _ => account(),
    }
}

/// The manifest `name`, signed deterministically by its signer.
pub fn signed_manifest(name: &str) -> SignedManifest {
    let payload = manifest_named(name).to_payload_bytes().unwrap();
    let bytes = super::EnvelopeSpec::new(
        ws_protocol::StructureType::MediaManifest,
        payload,
        &key(manifest_signer(name)),
    )
    .build();
    SignedManifest::from_bytes(&bytes).unwrap()
}

/// The manifest `name`, verified at now.
pub fn verified_manifest(name: &str) -> VerifiedManifest {
    signed_manifest(name)
        .verify(key(manifest_signer(name)).verifying_key(), now())
        .unwrap()
}

pub fn text(text: &str) -> Block {
    Block::Text(TextBlock::new(text).unwrap())
}

pub fn image(data: &[u8], alt: &str) -> Block {
    Block::Image(ImageBlock::new(ContentId::of(data), AspectRatio::Portrait4x5, alt).unwrap())
}

/// A post of one text block.
pub fn text_post() -> Post {
    Post::new(
        account(),
        now(),
        None,
        vec![text("Morning light on the lake.")],
    )
    .unwrap()
}

/// A post of the photo of the manifest "photo" and a caption.
pub fn photo_post() -> Post {
    Post::new(
        account(),
        now(),
        Some(signed_manifest("photo").content_id()),
        vec![
            image(&photo(), "A lake at dawn"),
            text("Morning light on the lake."),
        ],
    )
    .unwrap()
}

/// Signs `post` deterministically with `signer`.
pub fn sign_post(post: &Post, signer: &SigningKey) -> Vec<u8> {
    super::EnvelopeSpec::new(
        ws_protocol::StructureType::Post,
        post.to_payload_bytes().unwrap(),
        signer,
    )
    .build()
}

pub fn at(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

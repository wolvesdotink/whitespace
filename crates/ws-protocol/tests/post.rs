//! Tests of the post format through the public API: signing, verifying,
//! the binding to the media manifest, unsupported blocks and the publish
//! rules. Each rejection of `docs/protocol/posts.md` has a test here or in
//! the vectors.

mod support;

use core::num::{NonZeroU16, NonZeroU32};

use support::posts::*;
use support::*;
use ws_protocol::{
    AccountId, ContentId, Error, Extension, MediaType, SignedManifest, StructureType, UnixTime,
    limits::{
        MAX_ALT_TEXT_CLUSTERS, MAX_AUDIO_TITLE_CLUSTERS, MAX_CLOCK_SKEW_SECS, MAX_POST_BLOCKS,
        MAX_POST_TEXT_CLUSTERS, MAX_TEXT_LEN,
    },
    post::{
        AspectRatio, AudioBlock, Block, DirectoryAnswers, IMAGE_BLOCK, ImageBlock, KeyStatus,
        LanguageTag, Post, Publication, PublishCode, PublishedPost, Receipts, SignedPost,
        SignedPublication, TEXT_BLOCK, TextBlock, UnsupportedBlock, VerifiedPost, VideoBlock,
    },
};

/// Every device key the tests use.
const DEVICE_KEYS: [&str; 4] = [
    "creator",
    "second-device",
    "other-creator",
    "creator-ml-dsa-87",
];

fn status(revoked_at: Option<u64>) -> KeyStatus {
    revoked_at.map_or(KeyStatus::Active, |at| {
        KeyStatus::RevokedAt(UnixTime::from_secs(at))
    })
}

/// The directory's answers, one per key: each key of `keys` with the
/// account it acts for and when the hub recorded its revocation, and the
/// key "hub-media", active.
fn directory_of(keys: &[(&str, AccountId, Option<u64>)], f: impl FnOnce(&DirectoryAnswers<'_>)) {
    let signing: Vec<_> = keys.iter().map(|(name, ..)| key(name)).collect();
    let hub = key("hub-media");
    let directory = keys.iter().zip(&signing).fold(
        DirectoryAnswers::from_hub_records()
            .with_hub_media_key(hub.verifying_key(), KeyStatus::Active),
        |d, ((_, account, revoked_at), k)| {
            d.with_device_key(k.verifying_key(), *account, status(*revoked_at))
        },
    );
    f(&directory)
}

/// Everything a verification takes beyond the envelope, with defaults:
/// every device key listed for its own account and not revoked, the post
/// expected from "account", the manifest `given`, and receipts at now
/// that name `received`.
struct Input<'a> {
    keys: Vec<(&'static str, AccountId, Option<u64>)>,
    account: AccountId,
    given: Option<&'a str>,
    received: Option<&'a str>,
    now: u64,
}

impl<'a> Input<'a> {
    fn new(manifest: Option<&'a str>) -> Self {
        Self {
            keys: DEVICE_KEYS
                .iter()
                .map(|name| (*name, key_account(name), None))
                .collect(),
            account: account(),
            given: manifest,
            received: manifest,
            now: NOW,
        }
    }

    /// The directory answers that the hub recorded the revocation of the
    /// key `name` at `at`.
    fn revoke(&mut self, name: &str, at: u64) {
        self.keys.iter_mut().find(|k| k.0 == name).unwrap().2 = Some(at);
    }

    /// The directory answers that the key `name` acts for `account`.
    fn answer(&mut self, name: &str, account: AccountId) {
        self.keys.iter_mut().find(|k| k.0 == name).unwrap().1 = account;
    }

    /// The directory has no answer for the key `name`.
    fn forget(&mut self, name: &str) {
        self.keys.retain(|k| k.0 != name);
    }

    fn verify(&self, bytes: &[u8]) -> Result<VerifiedPost, Error> {
        let manifest = self
            .given
            .map(|name| signed_manifest(name).as_bytes().to_vec());
        let receipts = Receipts::new(
            now(),
            self.received
                .map(|name| (signed_manifest(name).content_id(), now())),
        );
        let mut result = Err(Error::Malformed);
        directory_of(&self.keys, |directory| {
            result = SignedPost::from_bytes(bytes).and_then(|post| {
                post.verify(
                    directory,
                    &self.account,
                    &receipts,
                    manifest.as_deref(),
                    UnixTime::from_secs(self.now),
                )
                .map(|(post, _)| post)
            });
        });
        result
    }
}

/// Verifies `bytes` as the hub does when it receives a post, with the
/// defaults of [`Input`].
fn verify(bytes: &[u8], manifest: Option<&str>) -> Result<VerifiedPost, Error> {
    Input::new(manifest).verify(bytes)
}

#[test]
fn a_photo_post_round_trips() {
    let post = photo_post()
        .with_language(Some(LanguageTag::parse("en").unwrap()))
        .with_paid_partnership(true);
    let signed = post.sign(&key("creator")).unwrap();
    let verified = verify(signed.as_bytes(), Some("photo")).unwrap();
    assert_eq!(verified.contents(), &post);
    assert_eq!(verified.id(), ContentId::of(signed.as_bytes()));
    assert_eq!(verified.signer(), signed.signer_key_id());
    let [Block::Image(image), Block::Text(_)] = verified.contents().blocks() else {
        panic!("not a photo and a caption");
    };
    assert_eq!(image.original(), ContentId::of(&photo()));
    assert_eq!(image.alt_text(), Some("A lake at dawn"));
    assert_eq!(image.aspect_ratio(), AspectRatio::Portrait4x5);
    assert!(verified.contents().paid_partnership());
    assert_eq!(verified.contents().language().unwrap().as_str(), "en");
}

#[test]
fn a_text_post_needs_no_manifest() {
    let bytes = sign_post(&text_post(), &key("creator"));
    let verified = verify(&bytes, None).unwrap();
    assert_eq!(verified.contents().manifest(), None);
    assert!(verified.contents().check_publishable(None).is_ok());
}

#[test]
fn signing_twice_gives_two_ids() {
    // Hedged signatures differ, so the id names one envelope.
    let a = text_post().sign(&key("creator")).unwrap();
    let b = text_post().sign(&key("creator")).unwrap();
    assert_ne!(a.content_id(), b.content_id());
}

#[test]
fn only_an_ml_dsa_65_key_signs() {
    assert_eq!(
        text_post().sign(&key("creator-ml-dsa-87")).map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn envelope_errors() {
    let creator = key("creator");
    let payload = text_post().to_payload_bytes().unwrap();
    // A manifest is not a post, and a post is not a manifest.
    let manifest = signed_manifest("photo");
    assert_eq!(
        verify(manifest.as_bytes(), None).map(|_| ()),
        Err(Error::WrongStructureType)
    );
    let post = sign_post(&text_post(), &creator);
    assert_eq!(
        SignedManifest::from_bytes(&post)
            .unwrap()
            .verify(creator.verifying_key(), now())
            .map(|_| ()),
        Err(Error::WrongStructureType)
    );
    // The context of the manifest does not sign a post.
    let mut spec = EnvelopeSpec::new(StructureType::Post, payload.clone(), &creator);
    spec.context = StructureType::MediaManifest.context();
    assert_eq!(
        verify(&spec.build(), None).map(|_| ()),
        Err(Error::BadSignature)
    );
    // Another device key, and one whose id the header claims falsely.
    let other = key("other-creator");
    assert_eq!(
        verify(&sign_post(&text_post(), &other), None).map(|_| ()),
        Err(Error::WrongSigner)
    );
    let mut spec = EnvelopeSpec::new(StructureType::Post, payload, &other);
    spec.key_id = *ws_protocol::KeyId::of(creator.verifying_key()).as_bytes();
    assert_eq!(
        verify(&spec.build(), None).map(|_| ()),
        Err(Error::BadSignature)
    );
    // Every changed byte of the payload breaks the signature.
    let mut bytes = sign_post(&text_post(), &creator);
    bytes[60] ^= 1;
    assert_eq!(verify(&bytes, None).map(|_| ()), Err(Error::BadSignature));
}

#[test]
fn account_and_time_checks() {
    let bytes = sign_post(&text_post(), &key("creator"));
    // The key acts for account, and the post is expected from another.
    let mut input = Input::new(None);
    input.account = other_account();
    assert_eq!(input.verify(&bytes).map(|_| ()), Err(Error::WrongSigner));
    // A device key of account signs a post that names another account.
    let elsewhere = Post::new(other_account(), now(), None, vec![text("x")]).unwrap();
    assert_eq!(
        verify(&sign_post(&elsewhere, &key("creator")), None).map(|_| ()),
        Err(Error::WrongAccount)
    );

    let later = |secs: u64| {
        let post = Post::new(account(), at(NOW + secs), None, vec![text("x")]).unwrap();
        verify(&sign_post(&post, &key("creator")), None).map(|_| ())
    };
    assert_eq!(later(MAX_CLOCK_SKEW_SECS), Ok(()));
    assert_eq!(later(MAX_CLOCK_SKEW_SECS + 1), Err(Error::NotYetValid));
    // A post never expires: a created at long ago verifies.
    let old = Post::new(account(), at(1), None, vec![text("x")]).unwrap();
    assert!(verify(&sign_post(&old, &key("creator")), None).is_ok());
}

#[test]
fn revocation_is_decided_by_the_receipt_time() {
    let bytes = sign_post(&text_post(), &key("creator"));
    let revoked = |at: u64| {
        let mut input = Input::new(None);
        input.revoke("creator", at);
        input.verify(&bytes).map(|_| ())
    };
    // Receipts are at now. A revocation after it leaves the post valid;
    // one at or before it does not.
    assert_eq!(revoked(NOW + 1), Ok(()));
    assert_eq!(revoked(NOW), Err(Error::WrongSigner));
    assert_eq!(revoked(NOW - 1), Err(Error::WrongSigner));
    // The created at of the post does not matter: a post dated long
    // before the revocation, received after it, does not count.
    let old = Post::new(account(), at(1), None, vec![text("x")]).unwrap();
    let mut input = Input::new(None);
    input.revoke("creator", 2);
    assert_eq!(
        input.verify(&sign_post(&old, &key("creator"))).map(|_| ()),
        Err(Error::WrongSigner)
    );
    // The same for the key that signed the manifest, by the manifest's
    // receipt time. The post is signed by another device key of the
    // account, which is not revoked, so only the manifest's check can
    // fail.
    let photo_bytes = sign_post(&photo_post(), &key("second-device"));
    for (revoked_at, expected) in [
        (NOW + 1, Ok(())),
        (NOW, Err(Error::WrongSigner)),
        (NOW - 1, Err(Error::WrongSigner)),
    ] {
        let mut input = Input::new(Some("photo"));
        input.revoke("creator", revoked_at);
        assert_eq!(input.verify(&photo_bytes).map(|_| ()), expected);
    }
    // When one key signed both, its one revocation time decides for the
    // post first: revoked after the manifest arrived but at the post's
    // receipt, the post fails on its own signer.
    let mut input = Input::new(Some("photo"));
    input.revoke("creator", NOW);
    assert_eq!(
        input
            .verify(&sign_post(&photo_post(), &key("creator")))
            .map(|_| ()),
        Err(Error::WrongSigner)
    );
}

#[test]
fn media_binding_errors_in_order() {
    let creator = key("creator");
    let photo_bytes = sign_post(&photo_post(), &creator);
    let given = |bytes: &[u8], given: Option<&str>, received: Option<&str>| {
        let mut input = Input::new(given);
        input.received = received;
        input.verify(bytes).map(|_| ())
    };
    // The post names another manifest than the one given, or names one
    // and none is given, or names none and one is given.
    assert_eq!(
        given(&photo_bytes, Some("two-photos"), Some("photo")),
        Err(Error::ManifestMismatch)
    );
    assert_eq!(
        given(&photo_bytes, None, Some("photo")),
        Err(Error::ManifestMismatch)
    );
    let text_bytes = sign_post(&text_post(), &creator);
    assert_eq!(
        given(&text_bytes, Some("photo"), None),
        Err(Error::ManifestMismatch)
    );
    // The receipts name another manifest than the post, or none.
    assert_eq!(
        given(&photo_bytes, Some("photo"), Some("two-photos")),
        Err(Error::PublicationMismatch)
    );
    assert_eq!(
        given(&photo_bytes, Some("photo"), None),
        Err(Error::PublicationMismatch)
    );
    assert_eq!(
        given(&text_bytes, None, Some("photo")),
        Err(Error::PublicationMismatch)
    );
    // The manifest's signer is a device key of another account than the
    // one the manifest names. The post is signed by another key, so the
    // directory's one answer for the manifest's key does not touch it.
    let by_second = sign_post(&photo_post(), &key("second-device"));
    let mut input = Input::new(Some("photo"));
    input.answer("creator", other_account());
    assert_eq!(
        input.verify(&by_second).map(|_| ()),
        Err(Error::WrongSigner)
    );
    // The directory has no answer for the manifest's signer.
    let mut input = Input::new(Some("photo"));
    input.forget("creator");
    assert_eq!(
        input.verify(&by_second).map(|_| ()),
        Err(Error::WrongSigner)
    );
    // Nor for the post's signer.
    let mut input = Input::new(Some("photo"));
    input.forget("second-device");
    assert_eq!(
        input.verify(&by_second).map(|_| ()),
        Err(Error::WrongSigner)
    );

    let with_manifest = |name: &str, blocks: Vec<Block>| {
        let id = signed_manifest(name).content_id();
        let post = Post::new(account(), now(), Some(id), blocks).unwrap();
        verify(&sign_post(&post, &creator), Some(name)).map(|_| ())
    };
    assert_eq!(
        with_manifest("story", vec![image(&photo(), "")]),
        Err(Error::ExpiringManifest)
    );
    assert_eq!(
        with_manifest("other-account", vec![image(&photo(), "")]),
        Err(Error::WrongAccount)
    );
    assert_eq!(
        with_manifest("photo", vec![image(&second_photo(), "")]),
        Err(Error::UnknownSource)
    );
    // The preview of a manifest is not an original.
    assert_eq!(
        with_manifest("two-photos", vec![image(&photo_preview(), "")]),
        Err(Error::UnknownSource)
    );
    assert_eq!(
        with_manifest("video", vec![image(&video(), "")]),
        Err(Error::MediaMismatch)
    );
    // An unknown media type passes verification. The viewer skips the
    // object and shows the fallback.
    assert_eq!(
        with_manifest("future-image", vec![image(&future_image(), "")]),
        Ok(())
    );
    assert_eq!(
        with_manifest(
            "two-photos",
            vec![image(&second_photo(), ""), image(&photo(), "")]
        ),
        Ok(())
    );
}

#[test]
fn unsupported_blocks_stay_verifiable_and_round_trip() {
    let unknown_type = UnsupportedBlock::new(9, b"a later block").unwrap();
    let critical = UnsupportedBlock::new(TEXT_BLOCK, &[0, 1, b'x', 1, 0, 2, 0, 0]).unwrap();
    let mut wide = ContentId::of(&photo()).to_bytes().to_vec();
    wide.extend([7, 0, 0, 0]);
    let unknown_ratio = UnsupportedBlock::new(IMAGE_BLOCK, &wide).unwrap();
    let blocks = vec![
        text("before"),
        Block::Unsupported(unknown_type),
        Block::Unsupported(critical),
        Block::Unsupported(unknown_ratio),
        text("after"),
    ];
    // No manifest is needed: an unsupported image block is not read.
    let post = Post::new(account(), now(), None, blocks).unwrap();
    let verified = verify(&sign_post(&post, &key("creator")), None).unwrap();
    assert_eq!(verified.contents(), &post);
    let supported: Vec<bool> = post.blocks().iter().map(Block::is_supported).collect();
    assert_eq!(supported, [true, false, false, false, true]);
    assert_eq!(
        verified.contents().to_payload_bytes().unwrap(),
        post.to_payload_bytes().unwrap()
    );
    let refusal = post.check_publishable(None).unwrap_err();
    assert_eq!(refusal.code(), PublishCode::UnsupportedBlock);
    assert_eq!(refusal.block(), Some(1));
}

#[test]
fn optional_extensions_are_kept_and_critical_ones_refused() {
    let ext = vec![Extension::new(5, b"later").unwrap()];
    let block = Block::Text(
        TextBlock::new("x")
            .unwrap()
            .with_extensions(ext.clone())
            .unwrap(),
    );
    let post = Post::new(account(), now(), None, vec![block])
        .unwrap()
        .with_extensions(ext)
        .unwrap();
    let verified = verify(&sign_post(&post, &key("creator")), None).unwrap();
    assert_eq!(verified.contents(), &post);
    assert!(post.check_publishable(None).is_ok());

    // A critical extension of the post itself refuses the post.
    let mut payload = text_post().to_payload_bytes().unwrap();
    payload.pop();
    payload.extend([1, 0, 2, 0, 0]);
    let bytes = EnvelopeSpec::new(StructureType::Post, payload, &key("creator")).build();
    assert_eq!(
        verify(&bytes, None).map(|_| ()),
        Err(Error::UnknownCriticalExtension)
    );
}

#[test]
fn constructors_check_the_format_rule() {
    assert_eq!(TextBlock::new(""), Err(Error::Malformed));
    assert_eq!(TextBlock::new("a\u{202E}b"), Err(Error::Malformed));
    assert_eq!(TextBlock::new("a\rb"), Err(Error::Malformed));
    assert_eq!(
        TextBlock::new(&"a".repeat(MAX_TEXT_LEN + 1)),
        Err(Error::OverLimit)
    );
    let id = ContentId::of(&photo());
    assert!(ImageBlock::new(id, AspectRatio::Square, "").is_ok());
    assert_eq!(
        ImageBlock::new(id, AspectRatio::Square, "\u{0}"),
        Err(Error::Malformed)
    );
    let (ms, size) = (NonZeroU32::MIN, [NonZeroU16::MIN; 2]);
    let other = ContentId::of(b"another original");
    for (poster, alt) in [(other, "\u{0}"), (id, "")] {
        let video = VideoBlock::new(id, size, ms, Some(poster), alt);
        assert_eq!(video, Err(Error::Malformed), "{alt:?}");
    }
    for (cover, title, alt) in [
        (other, "", ""),
        (other, "\u{0}", ""),
        (other, "x", "\u{0}"),
        (id, "x", ""),
    ] {
        let audio = AudioBlock::new(id, ms, title).and_then(|block| block.with_cover(cover, alt));
        assert_eq!(audio, Err(Error::Malformed), "{title:?} {alt:?}");
    }
    // A post too large for one envelope.
    let big = text(&"a".repeat(MAX_TEXT_LEN));
    let post = Post::new(account(), now(), None, vec![big; MAX_POST_BLOCKS]).unwrap();
    assert_eq!(post.to_payload_bytes().map(|_| ()), Err(Error::OverLimit));
    assert_eq!(
        post.sign(&key("creator")).map(|_| ()),
        Err(Error::OverLimit)
    );
}

fn publish(post: &Post, manifest: Option<&str>) -> Result<(), (PublishCode, Option<usize>)> {
    let manifest = manifest.map(manifest_named);
    post.check_publishable(manifest.as_ref())
        .map_err(|e| (e.code(), e.block()))
}

#[test]
fn publish_rules() {
    use PublishCode::*;
    let plain = |blocks: Vec<Block>| Post::new(account(), now(), None, blocks).unwrap();
    assert_eq!(publish(&photo_post(), Some("photo")), Ok(()));
    assert_eq!(
        publish(&plain(vec![text("ok"), text("cafe\u{301}")]), None),
        Err((NotNormalized, Some(1)))
    );
    assert_eq!(
        publish(&plain(vec![text("zero\u{200B}width")]), None),
        Err((InvalidCharacters, Some(0)))
    );
    assert_eq!(
        publish(&plain(vec![text("trailing ")]), None),
        Err((InvalidFormat, Some(0)))
    );
    let half = "a".repeat(MAX_POST_TEXT_CLUSTERS / 2);
    assert_eq!(
        publish(&plain(vec![text(&half), text(&half)]), None),
        Ok(())
    );
    assert_eq!(
        publish(&plain(vec![text(&half), text(&format!("{half}a"))]), None),
        Err((TooLong, None))
    );

    let photo_id = Some(signed_manifest("photo").content_id());
    let with_alt =
        |alt: &str| Post::new(account(), now(), photo_id, vec![image(&photo(), alt)]).unwrap();
    assert_eq!(
        publish(&with_alt(&"a".repeat(MAX_ALT_TEXT_CLUSTERS)), Some("photo")),
        Ok(())
    );
    assert_eq!(
        publish(
            &with_alt(&"a".repeat(MAX_ALT_TEXT_CLUSTERS + 1)),
            Some("photo")
        ),
        Err((TooLong, Some(0)))
    );
    assert_eq!(
        publish(&with_alt(" alt"), Some("photo")),
        Err((InvalidFormat, Some(0)))
    );

    // The title of a recording, and the alt text of a video.
    let (ms, size) = (NonZeroU32::MIN, [NonZeroU16::MIN; 2]);
    let id = |bytes: &[u8]| ContentId::of(bytes);
    let of_media = |title: &str, alt: &str| {
        let recording = AudioBlock::new(id(&audio()), ms, title)
            .and_then(|block| block.with_cover(id(&second_photo()), ""));
        let film = VideoBlock::new(id(&video()), size, ms, Some(id(&photo())), alt);
        let blocks = vec![
            Block::Audio(recording.unwrap()),
            Block::Video(film.unwrap()),
        ];
        let manifest = signed_manifest("video-and-audio").content_id();
        let post = Post::new(account(), now(), Some(manifest), blocks).unwrap();
        publish(&post, Some("video-and-audio"))
    };
    let title = "a".repeat(MAX_AUDIO_TITLE_CLUSTERS);
    assert_eq!(of_media(&title, "A roof."), Ok(()));
    let long = format!("{title}a");
    let long_alt = "a".repeat(MAX_ALT_TEXT_CLUSTERS + 1);
    for (title, alt, refusal) in [
        (long.as_str(), "", (TooLong, Some(0))),
        ("Rain\non the roof", "", (InvalidFormat, Some(0))),
        ("Rain ", "", (InvalidFormat, Some(0))),
        ("Rain", &long_alt, (TooLong, Some(1))),
        ("Rain", " roof", (InvalidFormat, Some(1))),
    ] {
        assert_eq!(of_media(title, alt), Err(refusal), "{title:?} {alt:?}");
    }

    // A manifest original that no block shows.
    let one_of_two = Post::new(
        account(),
        now(),
        Some(signed_manifest("two-photos").content_id()),
        vec![image(&photo(), "")],
    )
    .unwrap();
    assert_eq!(
        publish(&one_of_two, Some("two-photos")),
        Err((UnusedMedia, None))
    );
    let caption_only = Post::new(account(), now(), photo_id, vec![text("x")]).unwrap();
    assert_eq!(
        publish(&caption_only, Some("photo")),
        Err((UnusedMedia, None))
    );
    // An original of a media type the hub does not know.
    let future = Post::new(
        account(),
        now(),
        Some(signed_manifest("future-image").content_id()),
        vec![image(&future_image(), "")],
    )
    .unwrap();
    assert_eq!(
        publish(&future, Some("future-image")),
        Err((UnsupportedBlock, Some(0)))
    );
}

#[test]
fn the_shapes_of_a_video_and_its_poster() {
    let of = |width, height| {
        let size = [width, height].map(|side| NonZeroU16::new(side).unwrap());
        let id = ContentId::of(&video());
        VideoBlock::new(id, size, NonZeroU32::MIN, None, "").unwrap()
    };
    // Also with one side rounded, as many files have it.
    for (width, height) in [(1080, 1920), (1000, 1000), (480, 854), (854, 480)] {
        let video = of(width, height);
        assert!(video.has_publishable_ratio(), "{video:?}");
    }
    for (width, height) in [(478, 854), (856, 480)] {
        let video = of(width, height);
        assert!(!video.has_publishable_ratio(), "{video:?}");
    }
    let video = of(1920, 1080);
    assert!(video.fits_poster(640, 360) && video.fits_poster(1000, 563));
    assert!(!video.fits_poster(1000, 564) && !video.fits_poster(1080, 1920));
}

#[test]
fn a_deliverable_carries_the_label() {
    assert_eq!(
        text_post().check_deliverable().map_err(|e| e.code()),
        Err(PublishCode::MissingPartnershipLabel)
    );
    assert!(
        text_post()
            .with_paid_partnership(true)
            .check_deliverable()
            .is_ok()
    );
}

#[test]
fn media_types_of_images() {
    // Every image type of the storage protocol is shown, no other.
    let creator = key("creator");
    for code in 1..=u16::MAX {
        let media_type = MediaType::from_code(code).unwrap();
        if !media_type.is_known() {
            continue;
        }
        let entry = original(&photo(), media_type);
        let manifest = ws_protocol::Manifest::new(account(), now(), vec![entry]).unwrap();
        let signed = manifest.sign(&creator).unwrap();
        let post = Post::new(
            account(),
            now(),
            Some(signed.content_id()),
            vec![image(&photo(), "")],
        )
        .unwrap();
        let receipts = Receipts::new(now(), Some((signed.content_id(), now())));
        let directory = DirectoryAnswers::from_hub_records().with_device_key(
            creator.verifying_key(),
            account(),
            KeyStatus::Active,
        );
        let result = SignedPost::from_bytes(&sign_post(&post, &creator))
            .unwrap()
            .verify(
                &directory,
                &account(),
                &receipts,
                Some(signed.as_bytes()),
                now(),
            );
        let is_image = media_type.mime().unwrap().starts_with("image/");
        assert_eq!(result.is_ok(), is_image, "{media_type:?}");
        if !is_image {
            assert_eq!(result.map(|_| ()), Err(Error::MediaMismatch));
        }
    }
}

// Publication records.

/// A record for the envelope `post`, signed by the key "hub-media".
fn record(
    post: &[u8],
    account: AccountId,
    receipts: Receipts,
    published_at: u64,
) -> SignedPublication {
    Publication::new(
        ContentId::of(post),
        account,
        receipts,
        UnixTime::from_secs(published_at),
    )
    .unwrap()
    .sign(&key("hub-media"))
    .unwrap()
}

/// Verifies `record`, then `post` against it, from their bytes as a
/// viewer does, with the key "creator" revoked at `revoked_at` if given.
fn show(
    record: &SignedPublication,
    post: &[u8],
    manifest: Option<&str>,
    revoked_at: Option<u64>,
) -> Result<PublishedPost, Error> {
    let manifest = manifest.map(|name| signed_manifest(name).as_bytes().to_vec());
    let mut keys = Input::new(None).keys;
    keys[0].2 = revoked_at;
    let mut result = Err(Error::Malformed);
    directory_of(&keys, |directory| {
        result = PublishedPost::verify_bytes(
            record.as_bytes(),
            post,
            manifest.as_deref(),
            directory,
            None,
            None,
            now(),
        );
    });
    result
}

/// Verifies `record` alone, with the key "hub-media" as the directory's
/// only answer, with the status `status`.
fn verify_record(
    record: &[u8],
    status: KeyStatus,
) -> Result<ws_protocol::post::VerifiedPublication, Error> {
    let hub = key("hub-media");
    let directory =
        DirectoryAnswers::from_hub_records().with_hub_media_key(hub.verifying_key(), status);
    SignedPublication::from_bytes(record)?.verify(&directory, now())
}

#[test]
fn a_published_post_verifies_with_its_record() {
    let post = sign_post(&photo_post(), &key("creator"));
    let manifest_id = signed_manifest("photo").content_id();
    let receipts = Receipts::new(at(NOW - 10), Some((manifest_id, at(NOW - 20))));
    let signed = record(&post, account(), receipts, NOW - 5);
    let shown = show(&signed, &post, Some("photo"), None).unwrap();
    let r = shown.publication().contents();
    assert_eq!(r.post(), ContentId::of(&post));
    assert_eq!(r.account(), account());
    assert_eq!(r.received_at(), at(NOW - 10));
    assert_eq!(r.published_at(), at(NOW - 5));
    assert_eq!(r.manifest(), Some((manifest_id, at(NOW - 20))));
    assert_eq!(shown.post().id(), ContentId::of(&post));
    assert_eq!(shown.manifest().unwrap().id(), manifest_id);
    // The record round trips through its envelope.
    let again = verify_record(signed.as_bytes(), KeyStatus::Active).unwrap();
    assert_eq!(again.contents(), r);
}

#[test]
fn a_record_binds_the_post_id_and_the_account() {
    let text = sign_post(&text_post(), &key("creator"));
    let photo = sign_post(&photo_post(), &key("creator"));
    let plain = Receipts::new(now(), None);
    // A record of another post, even one of the same account.
    let of_photo = record(&photo, account(), plain, NOW);
    assert_eq!(
        show(&of_photo, &text, None, None).map(|_| ()),
        Err(Error::PublicationMismatch)
    );
    // A record that names another account: the post's signer does not
    // act for it.
    let elsewhere = record(&text, other_account(), plain, NOW);
    assert_eq!(
        show(&elsewhere, &text, None, None).map(|_| ()),
        Err(Error::WrongSigner)
    );
    // A record of a post without media for a post with media, and one
    // that names another manifest.
    let no_manifest = record(&photo, account(), plain, NOW);
    assert_eq!(
        show(&no_manifest, &photo, Some("photo"), None).map(|_| ()),
        Err(Error::PublicationMismatch)
    );
    let other_manifest = record(
        &photo,
        account(),
        Receipts::new(
            now(),
            Some((signed_manifest("two-photos").content_id(), now())),
        ),
        NOW,
    );
    assert_eq!(
        show(&other_manifest, &photo, Some("photo"), None).map(|_| ()),
        Err(Error::PublicationMismatch)
    );
}

#[test]
fn what_the_viewer_requested_must_match() {
    let text = sign_post(&text_post(), &key("creator"));
    let signed = record(&text, account(), Receipts::new(now(), None), NOW);
    let verified = verify_record(signed.as_bytes(), KeyStatus::Active).unwrap();
    let id = ContentId::of(&text);
    assert_eq!(verified.check_requested(None, None), Ok(()));
    assert_eq!(
        verified.check_requested(Some(&id), Some(&account())),
        Ok(())
    );
    let other = ContentId::of(b"another post");
    assert_eq!(
        verified.check_requested(Some(&other), Some(&account())),
        Err(Error::PublicationMismatch)
    );
    assert_eq!(
        verified.check_requested(Some(&id), Some(&other_account())),
        Err(Error::WrongAccount)
    );
    // The post id is checked first.
    assert_eq!(
        verified.check_requested(Some(&other), Some(&other_account())),
        Err(Error::PublicationMismatch)
    );
}

#[test]
fn revocation_uses_the_receipt_time_of_the_record() {
    let text = sign_post(&text_post(), &key("creator"));
    let received = NOW - 100;
    let signed = record(&text, account(), Receipts::new(at(received), None), NOW);
    assert!(show(&signed, &text, None, Some(received + 1)).is_ok());
    assert_eq!(
        show(&signed, &text, None, Some(received)).map(|_| ()),
        Err(Error::WrongSigner)
    );
    assert_eq!(
        show(&signed, &text, None, Some(received - 1)).map(|_| ()),
        Err(Error::WrongSigner)
    );
}

#[test]
fn type_codes_and_contexts_of_posts() {
    assert_eq!(StructureType::Post.code(), 32);
    assert_eq!(StructureType::Publication.code(), 33);
    assert_eq!(
        StructureType::Post.context().as_bytes(),
        b"whitespace/posts/v1/post"
    );
    assert_eq!(
        StructureType::Publication.context().as_bytes(),
        b"whitespace/posts/v1/publication"
    );
    assert_eq!(
        StructureType::Publication.signature_algorithm(),
        ws_crypto::SignatureAlgorithm::MlDsa65
    );
}

#[test]
fn record_envelope_and_time_errors() {
    let text = sign_post(&text_post(), &key("creator"));
    let hub = key("hub-media");
    let verify = |bytes: &[u8]| verify_record(bytes, KeyStatus::Active).map(|_| ());
    let plain = Receipts::new(now(), None);
    let good = record(&text, account(), plain, NOW);
    assert_eq!(verify(good.as_bytes()), Ok(()));
    // A changed byte of the payload, and a record signed by another key.
    let mut bytes = good.as_bytes().to_vec();
    bytes[60] ^= 1;
    assert_eq!(verify(&bytes), Err(Error::BadSignature));
    let by_grant_key = Publication::new(ContentId::of(&text), account(), plain, now())
        .unwrap()
        .sign(&key("hub-grant"))
        .unwrap();
    assert_eq!(verify(by_grant_key.as_bytes()), Err(Error::WrongSigner));
    // A revoked hub media key, revoked at any time: a record carries no
    // time of its own signature.
    for revoked_at in [0, NOW, NOW + DAY] {
        assert_eq!(
            verify_record(good.as_bytes(), KeyStatus::RevokedAt(at(revoked_at))).map(|_| ()),
            Err(Error::WrongSigner)
        );
    }
    // A record signed by a device key the directory lists as a device key,
    // not as a hub media key.
    let creator = key("creator");
    let by_device = Publication::new(ContentId::of(&text), account(), plain, now())
        .unwrap()
        .sign(&creator)
        .unwrap();
    let directory = DirectoryAnswers::from_hub_records()
        .with_hub_media_key(hub.verifying_key(), KeyStatus::Active)
        .with_device_key(creator.verifying_key(), account(), KeyStatus::Active);
    assert_eq!(
        by_device.verify(&directory, now()).map(|_| ()),
        Err(Error::WrongSigner)
    );
    // A post is not a record. A record is not a post either: its signer
    // is a hub media key, never a device key, so it fails at the lookup
    // of the post's signer, before the structure type.
    assert_eq!(verify(&text), Err(Error::WrongStructureType));
    assert_eq!(
        SignedPost::from_bytes(good.as_bytes())
            .unwrap()
            .verify(&directory, &account(), &plain, None, now())
            .map(|_| ()),
        Err(Error::WrongSigner)
    );
    // The derivation context does not sign a record.
    let payload = Publication::new(ContentId::of(&text), account(), plain, now())
        .unwrap()
        .to_payload_bytes()
        .unwrap();
    let mut spec = EnvelopeSpec::new(StructureType::Publication, payload, &hub);
    spec.context = StructureType::Derivation.context();
    assert_eq!(verify(&spec.build()), Err(Error::BadSignature));
    // A publication time up to the clock skew ahead verifies, one more
    // second does not.
    let ahead = |secs: u64| {
        let r = Publication::new(ContentId::of(&text), account(), plain, at(NOW + secs))
            .unwrap()
            .sign(&hub)
            .unwrap();
        verify(r.as_bytes())
    };
    assert_eq!(ahead(MAX_CLOCK_SKEW_SECS), Ok(()));
    assert_eq!(ahead(MAX_CLOCK_SKEW_SECS + 1), Err(Error::NotYetValid));
    // Only an ML-DSA-65 key signs a record.
    assert_eq!(
        Publication::new(ContentId::of(&text), account(), plain, now())
            .unwrap()
            .sign(&key("creator-ml-dsa-87"))
            .map(|_| ()),
        Err(Error::UnsupportedAlgorithm)
    );
}

#[test]
fn a_post_in_the_future_with_a_bad_manifest_fails_on_its_time_first() {
    // Manifest envelopes that fail, each in another way: a broken
    // signature, and one byte short, so that the envelope does not even
    // parse. A post names exactly that envelope.
    let mut bad_signature = signed_manifest("photo").as_bytes().to_vec();
    let last = bad_signature.len() - 1;
    bad_signature[last] ^= 1;
    let mut truncated = signed_manifest("photo").as_bytes().to_vec();
    truncated.pop();
    let creator = key("creator");
    let directory = DirectoryAnswers::from_hub_records().with_device_key(
        creator.verifying_key(),
        account(),
        KeyStatus::Active,
    );
    for (manifest, alone) in [
        (bad_signature, Error::BadSignature),
        (truncated, Error::Malformed),
    ] {
        let id = ContentId::of(&manifest);
        let receipts = Receipts::new(now(), Some((id, now())));
        let post_at = |created: u64| {
            let post =
                Post::new(account(), at(created), Some(id), vec![image(&photo(), "")]).unwrap();
            SignedPost::from_bytes(&sign_post(&post, &creator))
                .unwrap()
                .verify(&directory, &account(), &receipts, Some(&manifest), now())
                .map(|_| ())
        };
        // Each failure on its own.
        assert_eq!(post_at(NOW), Err(alone));
        // The same broken envelope given for a post that names another
        // manifest: its content id is compared before it is parsed.
        let photo_bytes = sign_post(&photo_post(), &creator);
        let photo_receipts =
            Receipts::new(now(), Some((signed_manifest("photo").content_id(), now())));
        assert_eq!(
            SignedPost::from_bytes(&photo_bytes)
                .unwrap()
                .verify(
                    &directory,
                    &account(),
                    &photo_receipts,
                    Some(&manifest),
                    now()
                )
                .map(|_| ()),
            Err(Error::ManifestMismatch)
        );
        // Together: the time check of the post comes before the manifest.
        assert_eq!(
            post_at(NOW + MAX_CLOCK_SKEW_SECS + 1),
            Err(Error::NotYetValid)
        );
    }
}

#[test]
fn the_raw_post_id_is_checked_before_the_post_envelope() {
    let text = sign_post(&text_post(), &key("creator"));
    let photo = sign_post(&photo_post(), &key("creator"));
    let plain = Receipts::new(now(), None);
    let mut truncated = text.clone();
    truncated.pop();
    // A truncated post with the record of another post: the post id
    // differs, and that is the first failure.
    let of_photo = record(&photo, account(), plain, NOW);
    assert_eq!(
        show(&of_photo, &truncated, None, None).map(|_| ()),
        Err(Error::PublicationMismatch)
    );
    // With a record of exactly these bytes, the envelope fails to parse.
    let of_truncated = record(&truncated, account(), plain, NOW);
    assert_eq!(
        show(&of_truncated, &truncated, None, None).map(|_| ()),
        Err(Error::Malformed)
    );
}

#[test]
fn conflicting_records_for_one_post() {
    let photo = sign_post(&photo_post(), &key("creator"));
    let text = sign_post(&text_post(), &key("creator"));
    let manifest = signed_manifest("photo").content_id();
    let receipts =
        |post: u64, manifest_at: u64| Receipts::new(at(post), Some((manifest, at(manifest_at))));
    let verified = |r: SignedPublication| verify_record(r.as_bytes(), KeyStatus::Active).unwrap();
    let base = verified(record(
        &photo,
        account(),
        receipts(NOW - 10, NOW - 20),
        NOW - 5,
    ));
    // The same contents, signed again: no conflict, also with itself.
    let again = verified(record(
        &photo,
        account(),
        receipts(NOW - 10, NOW - 20),
        NOW - 5,
    ));
    assert!(!base.conflicts_with(&base));
    assert!(!base.conflicts_with(&again));
    // Another receipt time of the post or of the manifest, another
    // publication time, another manifest, another account.
    let others = [
        record(&photo, account(), receipts(NOW - 11, NOW - 20), NOW - 5),
        record(&photo, account(), receipts(NOW - 10, NOW - 21), NOW - 5),
        record(&photo, account(), receipts(NOW - 10, NOW - 20), NOW - 4),
        record(
            &photo,
            account(),
            Receipts::new(
                at(NOW - 10),
                Some((signed_manifest("two-photos").content_id(), at(NOW - 20))),
            ),
            NOW - 5,
        ),
        record(
            &photo,
            account(),
            Receipts::new(at(NOW - 10), None),
            NOW - 5,
        ),
        record(
            &photo,
            other_account(),
            receipts(NOW - 10, NOW - 20),
            NOW - 5,
        ),
    ];
    for other in others {
        let other = verified(other);
        assert!(base.conflicts_with(&other), "{:?}", other.contents());
        assert!(other.conflicts_with(&base));
    }
    // Records of different posts never conflict.
    let of_text = verified(record(
        &text,
        account(),
        Receipts::new(at(NOW - 10), None),
        NOW - 5,
    ));
    assert!(!base.conflicts_with(&of_text));
}

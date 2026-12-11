//! Tests of the post format through the public API: signing, verifying,
//! the binding to the media manifest, unsupported blocks and the publish
//! rules. Each rejection of `docs/protocol/posts.md` has a test here or in
//! the vectors.

mod support;

use support::posts::*;
use support::*;
use ws_protocol::{
    ContentId, Error, Extension, MediaType, SignedManifest, StructureType,
    limits::{
        MAX_ALT_TEXT_CLUSTERS, MAX_CLOCK_SKEW_SECS, MAX_POST_BLOCKS, MAX_POST_TEXT_CLUSTERS,
        MAX_TEXT_LEN,
    },
    post::{
        AspectRatio, Block, IMAGE_BLOCK, ImageBlock, LanguageTag, Post, PublishCode, SignedPost,
        TEXT_BLOCK, TextBlock, UnsupportedBlock, VIDEO_BLOCK,
    },
};

fn verify(bytes: &[u8], manifest: Option<&str>) -> Result<ws_protocol::post::VerifiedPost, Error> {
    let manifest = manifest.map(verified_manifest);
    SignedPost::from_bytes(bytes)?.verify(
        key("creator").verifying_key(),
        &account(),
        manifest.as_ref(),
        now(),
    )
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
    let images: Vec<_> = verified.contents().images().collect();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].original(), ContentId::of(&photo()));
    assert_eq!(images[0].alt_text(), Some("A lake at dawn"));
    assert_eq!(images[0].aspect_ratio(), AspectRatio::Portrait4x5);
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
    let result = SignedPost::from_bytes(&bytes).unwrap().verify(
        key("creator").verifying_key(),
        &other_account(),
        None,
        now(),
    );
    assert_eq!(result.map(|_| ()), Err(Error::WrongAccount));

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
fn media_binding_errors_in_order() {
    let creator = key("creator");
    let photo_bytes = sign_post(&photo_post(), &creator);
    // The post names another manifest than the one given, or names one
    // and none is given, or names none and one is given.
    assert_eq!(
        verify(&photo_bytes, Some("two-photos")).map(|_| ()),
        Err(Error::ManifestMismatch)
    );
    assert_eq!(
        verify(&photo_bytes, None).map(|_| ()),
        Err(Error::ManifestMismatch)
    );
    assert_eq!(
        verify(&sign_post(&text_post(), &creator), Some("photo")).map(|_| ()),
        Err(Error::ManifestMismatch)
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
    let video = UnsupportedBlock::new(VIDEO_BLOCK, b"a later block").unwrap();
    let critical = UnsupportedBlock::new(TEXT_BLOCK, &[0, 1, b'x', 1, 0, 2, 0, 0]).unwrap();
    let mut wide = ContentId::of(&photo()).to_bytes().to_vec();
    wide.extend([7, 0, 0, 0]);
    let unknown_ratio = UnsupportedBlock::new(IMAGE_BLOCK, &wide).unwrap();
    let blocks = vec![
        text("before"),
        Block::Unsupported(video),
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
        let verified = signed.verify(creator.verifying_key(), now()).unwrap();
        let post = Post::new(
            account(),
            now(),
            Some(signed.content_id()),
            vec![image(&photo(), "")],
        )
        .unwrap();
        let result = SignedPost::from_bytes(&sign_post(&post, &creator))
            .unwrap()
            .verify(creator.verifying_key(), &account(), Some(&verified), now());
        let is_image = media_type.mime().unwrap().starts_with("image/");
        assert_eq!(result.is_ok(), is_image, "{media_type:?}");
        if !is_image {
            assert_eq!(result.map(|_| ()), Err(Error::MediaMismatch));
        }
    }
}

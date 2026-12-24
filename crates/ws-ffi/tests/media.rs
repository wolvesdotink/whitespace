//! Posts with images: the checks before signing, the two signatures, what
//! a viewer learns of each image, provider entries and downloaded bytes.

mod support;

use support::{Fixture, ManifestSigner, NOW, PROVIDER, hex};
use ws_crypto::VerifyingKey;
use ws_ffi::{
    BlockKind, DraftBlock, DraftCover, DraftFault, DraftImage, DraftSound, DraftVideo, ErrorCode,
    ObjectCheck, PostDraft, Session, ViewerState, check_post_draft, content_id,
};
use ws_protocol::post::{DirectoryAnswers, KeyStatus, Receipts, SignedPost};
use ws_protocol::{AccountId, ContentId, UnixTime};

fn code<T: core::fmt::Debug>(result: ws_ffi::Result<T>) -> ErrorCode {
    result.unwrap_err().code()
}

/// A JPEG original of `bytes` shown square, 1000 by 1000 pixels.
fn square(bytes: &[u8]) -> DraftImage {
    DraftImage {
        content_id: content_id(bytes),
        size: u64::try_from(bytes.len()).unwrap(),
        media_type: 1,
        width: 1000,
        height: 1000,
        aspect_ratio: 1,
        alt_text: String::new(),
    }
}

fn image(image: DraftImage) -> DraftBlock {
    DraftBlock::Image { image }
}

fn text(text: &str) -> DraftBlock {
    DraftBlock::Text { text: text.into() }
}

fn draft(blocks: Vec<DraftBlock>) -> PostDraft {
    PostDraft {
        blocks,
        language: None,
        paid_partnership: false,
    }
}

fn fault(code: ErrorCode, block: Option<u32>) -> Option<DraftFault> {
    Some(DraftFault { code, block })
}

/// The draft with one change to its only image.
fn with_image(change: impl FnOnce(&mut DraftImage)) -> PostDraft {
    let mut one = square(b"an image");
    change(&mut one);
    draft(vec![text("Look."), image(one)])
}

fn session(account: [u8; 16]) -> Session {
    Session::generate(&account, &Fixture::build().hub_root_key).unwrap()
}

#[test]
fn the_block_count_is_checked_at_its_edges() {
    assert_eq!(
        check_post_draft(&draft(Vec::new())),
        fault(ErrorCode::Malformed, None)
    );
    let images = |n: u8| draft((0..n).map(|i| image(square(&[i]))).collect());
    assert_eq!(check_post_draft(&images(32)), None);
    assert_eq!(
        check_post_draft(&images(33)),
        fault(ErrorCode::OverLimit, None)
    );
    // The count comes before the blocks: a fault in a block past the
    // limit does not hide it.
    let mut blocks: Vec<_> = (0..33).map(|i| image(square(&[i]))).collect();
    let mut wide = square(&[99]);
    wide.width = 2000;
    blocks[32] = image(wide);
    assert_eq!(
        check_post_draft(&draft(blocks)),
        fault(ErrorCode::OverLimit, None)
    );
}

#[test]
fn alt_text_and_text_are_checked_at_their_edges() {
    let alt = |n: usize| with_image(|i| i.alt_text = "a".repeat(n));
    assert_eq!(check_post_draft(&alt(1500)), None);
    assert_eq!(
        check_post_draft(&alt(1501)),
        fault(ErrorCode::TooLong, Some(1))
    );
    let both = |n: usize| draft(vec![text(&"b".repeat(n)), image(square(b"x"))]);
    assert_eq!(check_post_draft(&both(5000)), None);
    assert_eq!(
        check_post_draft(&both(5001)),
        fault(ErrorCode::TooLong, None)
    );
    assert_eq!(
        check_post_draft(&with_image(|i| i.alt_text = " padded".into())),
        fault(ErrorCode::InvalidFormat, Some(1))
    );
    let mut bad_language = with_image(|_| {});
    bad_language.language = Some("EN".into());
    assert_eq!(
        check_post_draft(&bad_language),
        fault(ErrorCode::Malformed, None)
    );
}

#[test]
fn only_media_types_the_hub_scans_pass() {
    for (media_type, expected) in [
        (1, None),
        (2, None),
        (3, None),
        (4, fault(ErrorCode::MediaTypeNotSupported, Some(1))),
        (5, fault(ErrorCode::MediaTypeNotSupported, Some(1))),
        (16, fault(ErrorCode::MediaMismatch, Some(1))),
        (999, fault(ErrorCode::UnknownMediaType, Some(1))),
        (0, fault(ErrorCode::Malformed, Some(1))),
    ] {
        let checked = check_post_draft(&with_image(|i| i.media_type = media_type));
        assert_eq!(checked, expected, "{media_type}");
    }
    assert_eq!(ws_ffi::HUB_IMAGE_TYPES, [1, 2, 3]);
}

#[test]
fn the_pixel_size_must_match_the_ratio() {
    let sized = |ratio: u8, width: u32, height: u32| {
        check_post_draft(&with_image(|i| {
            i.aspect_ratio = ratio;
            i.width = width;
            i.height = height;
        }))
    };
    // Posts section 10.5: within half a pixel of the ratio.
    assert_eq!(sized(2, 1000, 1250), None);
    assert_eq!(sized(2, 1001, 1251), None);
    assert_eq!(
        sized(2, 1002, 1251),
        fault(ErrorCode::AspectMismatch, Some(1))
    );
    assert_eq!(
        sized(1, 1000, 1001),
        fault(ErrorCode::AspectMismatch, Some(1))
    );
    assert_eq!(sized(6, 1920, 1080), None);
    assert_eq!(
        sized(7, 1000, 1000),
        fault(ErrorCode::InvalidInput, Some(1))
    );
    assert_eq!(
        sized(0, 1000, 1000),
        fault(ErrorCode::InvalidInput, Some(1))
    );
    assert_eq!(sized(1, 0, 0), fault(ErrorCode::InvalidInput, Some(1)));
}

/// The hub's scan refuses an image of more than 2^26 pixels with
/// `image_over_limit` after its upload; the draft check refuses it before.
#[test]
fn the_pixel_size_stays_within_what_the_hub_scans() {
    let sized = |ratio: u8, width: u32, height: u32| {
        check_post_draft(&with_image(|i| {
            i.aspect_ratio = ratio;
            i.width = width;
            i.height = height;
        }))
    };
    let over = fault(ErrorCode::OverLimit, Some(1));
    assert_eq!(ws_ffi::HUB_IMAGE_MAX_PIXELS, 1 << 26);
    // 8192 by 8192 is 2^26 pixels.
    assert_eq!(sized(1, 8192, 8192), None);
    assert_eq!(sized(1, 8193, 8193), over);
    // At 16:9, the longest side within 2^26 pixels is 10922.
    assert_eq!(sized(6, 10922, 6144), None);
    assert_eq!(sized(6, 10923, 6144), over);
    assert_eq!(sized(1, 16385, 16385), over);
    assert_eq!(sized(1, u32::MAX, u32::MAX), over);
}

#[test]
fn sizes_and_content_ids_are_checked() {
    // The hub's scan reads at most 64 MiB, below the protocol's limit.
    let max = ws_ffi::HUB_IMAGE_MAX_BYTES;
    assert_eq!(max, 64 << 20);
    assert_eq!(check_post_draft(&with_image(|i| i.size = max)), None);
    for size in [max + 1, ws_protocol::limits::MAX_OBJECT_SIZE + 1] {
        assert_eq!(
            check_post_draft(&with_image(|i| i.size = size)),
            fault(ErrorCode::OverLimit, Some(1)),
            "{size}"
        );
    }
    assert_eq!(
        check_post_draft(&with_image(|i| i.size = 0)),
        fault(ErrorCode::Malformed, Some(1))
    );
    assert_eq!(
        check_post_draft(&with_image(|i| i.content_id.truncate(32))),
        fault(ErrorCode::InvalidInput, Some(1))
    );
    // Posts section 7.3: an original shows in one block only.
    let one = square(b"twice");
    assert_eq!(
        check_post_draft(&draft(vec![image(one.clone()), image(one)])),
        fault(ErrorCode::Malformed, Some(1))
    );
}

/// Inside one image block the faults come in a fixed order, so the
/// composer names the fault the person can act on first: the type, then
/// the shape, then the size, then the alt text. Each image here also
/// breaks every later rule.
#[test]
fn the_faults_of_one_image_come_in_order() {
    let max = ws_ffi::HUB_IMAGE_MAX_BYTES;
    let too_big = |i: &mut DraftImage| {
        i.size = max + 1;
        i.width = 9000;
        i.height = 9000;
        i.alt_text = " padded".into();
    };
    for (change, expected) in [
        (
            (|i: &mut DraftImage| i.media_type = 999) as fn(&mut DraftImage),
            ErrorCode::UnknownMediaType,
        ),
        (|i| i.media_type = 16, ErrorCode::MediaMismatch),
        (|i| i.media_type = 4, ErrorCode::MediaTypeNotSupported),
        (|i| i.aspect_ratio = 7, ErrorCode::InvalidInput),
        (|i| i.width = 8000, ErrorCode::AspectMismatch),
        (|_| {}, ErrorCode::OverLimit),
    ] {
        let checked = check_post_draft(&with_image(|i| {
            too_big(i);
            change(i);
        }));
        assert_eq!(checked, fault(expected, Some(1)), "{expected:?}");
    }
    // The size alone, then the alt text alone.
    assert_eq!(
        check_post_draft(&with_image(|i| {
            i.size = max + 1;
            i.alt_text = " padded".into();
        })),
        fault(ErrorCode::OverLimit, Some(1))
    );
}

/// A video of 1280 by 720 pixels and a file of sound, each changed.
fn recordings(
    video: impl FnOnce(&mut DraftVideo),
    sound: impl FnOnce(&mut DraftSound),
) -> PostDraft {
    let mut film = DraftVideo {
        content_id: content_id(b"a video"),
        size: 7,
        width: 1280,
        height: 720,
        duration_millis: 1500,
        alt_text: "A harbour.".into(),
        poster: content_id(b"a poster"),
        poster_size: 8,
    };
    let mut tone = DraftSound {
        content_id: content_id(b"a tone"),
        size: 6,
        duration_millis: 900,
        title: "Bells".into(),
        cover: Some(DraftCover {
            content_id: content_id(b"a cover"),
            size: 7,
            alt_text: "A bell tower.".into(),
        }),
    };
    video(&mut film);
    sound(&mut tone);
    draft(vec![
        DraftBlock::Video { video: film },
        DraftBlock::Sound { sound: tone },
    ])
}

#[test]
fn a_video_and_a_sound_are_signed_with_what_the_hub_asks_for() {
    let good = recordings(|_| {}, |_| {});
    let session = session([5; 16]);
    let manifest = session.sign_manifest(&good, &PROVIDER, NOW).unwrap();
    session
        .sign_post(&good, Some(&manifest.envelope), NOW)
        .unwrap();

    let video = |change: fn(&mut DraftVideo)| check_post_draft(&recordings(change, |_| {}));
    let sound = |change: fn(&mut DraftSound)| check_post_draft(&recordings(|_| {}, change));
    let at = |block, code| fault(code, Some(block));
    assert_eq!(video(|v| v.width = 1281), at(0, ErrorCode::AspectMismatch));
    assert_eq!(video(|v| v.height = 0), at(0, ErrorCode::InvalidInput));
    assert_eq!(
        video(|v| v.alt_text = "a".repeat(1501)),
        at(0, ErrorCode::TooLong)
    );
    assert_eq!(
        video(|v| v.poster = v.content_id.clone()),
        at(0, ErrorCode::Malformed)
    );
    assert_eq!(sound(|s| s.title.clear()), at(1, ErrorCode::Malformed));
    assert_eq!(sound(|s| s.cover = None), None);
    assert_eq!(
        sound(|s| s.cover.as_mut().unwrap().alt_text = "a".repeat(1501)),
        at(1, ErrorCode::TooLong)
    );
    assert_eq!(
        sound(|s| s.title = "two\nlines".into()),
        at(1, ErrorCode::InvalidFormat)
    );
    assert_eq!(
        sound(|s| s.content_id = content_id(b"a poster")),
        at(1, ErrorCode::Malformed)
    );
}

#[test]
fn signing_runs_the_same_checks() {
    let device = session([0xac; 16]);
    let bad = with_image(|i| i.width = 999);
    assert_eq!(
        code(device.sign_manifest(&bad, &PROVIDER, NOW)),
        ErrorCode::AspectMismatch
    );
    let good = with_image(|_| {});
    let manifest = device.sign_manifest(&good, &PROVIDER, NOW).unwrap();
    assert_eq!(
        code(device.sign_post(&bad, Some(&manifest.envelope), NOW)),
        ErrorCode::AspectMismatch
    );
    assert_eq!(
        code(device.sign_manifest(&PostDraft::text("Words.", None), &PROVIDER, NOW)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(device.sign_manifest(&good, &PROVIDER[..31], NOW)),
        ErrorCode::InvalidInput
    );
}

#[test]
fn a_signed_post_names_its_signed_manifest_and_carries_the_label() {
    let account = [0xac; 16];
    let device = session(account);
    let mut post_draft = draft(vec![
        text("Two views."),
        image(square(b"first")),
        image(DraftImage {
            alt_text: "A tall one.".into(),
            width: 900,
            height: 1600,
            aspect_ratio: 4,
            media_type: 3,
            ..square(b"second")
        }),
        image(square(b"third")),
    ]);
    post_draft.language = Some("en".into());
    post_draft.paid_partnership = true;
    let manifest = device.sign_manifest(&post_draft, &PROVIDER, NOW).unwrap();
    let post = device
        .sign_post(&post_draft, Some(&manifest.envelope), NOW + 5)
        .unwrap();

    assert_eq!(manifest.manifest_id, content_id(&manifest.envelope));
    assert_eq!(manifest.manifest_id_text, hex(&manifest.manifest_id));
    assert!(manifest.body.starts_with("{\"manifest\":\""));
    assert_eq!(post.post_id, content_id(&post.envelope));

    // The reference verifier of the hub accepts the pair.
    let key = VerifyingKey::from_bytes(&device.device_key()).unwrap();
    let account = AccountId::from_bytes(account);
    let now = UnixTime::from_secs(NOW + 10);
    let manifest_id = ContentId::from_bytes(&manifest.manifest_id).unwrap();
    let directory =
        DirectoryAnswers::from_hub_records().with_device_key(&key, account, KeyStatus::Active);
    let (verified, verified_manifest) = SignedPost::from_bytes(&post.envelope)
        .unwrap()
        .verify(
            &directory,
            &account,
            &Receipts::new(now, Some((manifest_id, now))),
            Some(&manifest.envelope),
            now,
        )
        .unwrap();
    assert!(verified.contents().paid_partnership());
    verified
        .contents()
        .check_publishable(verified_manifest.as_ref().map(|m| m.contents()))
        .unwrap();
    let listed = verified_manifest.unwrap();
    let objects = listed.contents().objects();
    assert_eq!(objects.len(), 3);
    assert_eq!(objects[0].id().to_bytes().to_vec(), content_id(b"first"));
    assert_eq!(objects[1].media_type().code(), 3);
    assert!(
        objects
            .iter()
            .all(|o| o.locations() == [ws_protocol::ProviderId::from_bytes(PROVIDER)])
    );
    assert_eq!(listed.contents().expires_at(), None);
}

#[test]
fn a_post_takes_only_the_manifest_of_its_own_originals() {
    let device = session([0xac; 16]);
    let first = with_image(|_| {});
    let manifest = device.sign_manifest(&first, &PROVIDER, NOW).unwrap();

    // The image changed after the manifest was signed.
    let changed = with_image(|i| i.content_id = content_id(b"another image"));
    assert_eq!(
        code(device.sign_post(&changed, Some(&manifest.envelope), NOW)),
        ErrorCode::ManifestMismatch
    );
    // One image more than the manifest lists.
    let mut more = first.clone();
    more.blocks.push(image(square(b"one more")));
    assert_eq!(
        code(device.sign_post(&more, Some(&manifest.envelope), NOW)),
        ErrorCode::ManifestMismatch
    );
    // Text and alt text may change: the originals stay.
    let reworded = with_image(|i| i.alt_text = "Now with alt text.".into());
    assert!(
        device
            .sign_post(&reworded, Some(&manifest.envelope), NOW)
            .is_ok()
    );

    // A draft with images needs a manifest, one without takes none.
    assert_eq!(
        code(device.sign_post(&first, None, NOW)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(device.sign_post(
            &PostDraft::text("Words.", None),
            Some(&manifest.envelope),
            NOW
        )),
        ErrorCode::InvalidInput
    );
    // Another device's manifest, of this account or another.
    let other = session([0xac; 16]);
    assert_eq!(
        code(other.sign_post(&first, Some(&manifest.envelope), NOW)),
        ErrorCode::WrongSigner
    );
    let stranger = session([0xbd; 16]);
    assert_eq!(
        code(stranger.sign_post(&first, Some(&manifest.envelope), NOW)),
        ErrorCode::WrongSigner
    );
    // Not a manifest at all.
    assert_eq!(
        code(device.sign_post(&first, Some(b"not an envelope"), NOW)),
        ErrorCode::Malformed
    );
    // A text post is signed with the same function.
    assert!(
        device
            .sign_post(&PostDraft::text("Words.", None), None, NOW)
            .is_ok()
    );
}

/// A state that learned the hub's keys and pinned the account's root key.
fn ready() -> ViewerState {
    let f = Fixture::build();
    let state = ViewerState::new(&f.hub_root_key).unwrap();
    for certificate in &f.hub_key_certificates {
        state.add_hub_key_certificate(certificate, NOW).unwrap();
    }
    state
        .pin_root_key(f.account.as_bytes(), &f.root_key_statement, vec![], NOW)
        .unwrap();
    state
}

fn verify_image_post(
    post: &support::ImagePost,
    manifest: Option<Vec<u8>>,
) -> ws_ffi::Result<ws_ffi::VerifiedPost> {
    let state = ready();
    for (account, statement) in &post.root_key_statements {
        state.pin_root_key(account, statement, vec![], NOW).unwrap();
    }
    state.verify_post(
        &post.published.record,
        &post.published.post,
        manifest,
        post.standings.clone(),
        None,
        None,
        NOW,
    )
}

#[test]
fn a_viewer_learns_where_each_image_is_and_what_to_expect() {
    let post = Fixture::image_post(ManifestSigner::Device);
    let verified = verify_image_post(&post, post.published.manifest.clone()).unwrap();
    let manifest = post.published.manifest.as_deref().unwrap();
    assert_eq!(
        verified.manifest_id_text.as_deref(),
        Some(ContentId::of(manifest).to_text().as_str())
    );
    let block = &verified.blocks[1];
    assert_eq!(block.kind, BlockKind::Image);
    assert_eq!(
        block.image_original.as_deref(),
        Some(ContentId::of(b"the fixture's image").to_text().as_str())
    );
    assert_eq!(block.image_size, Some(1000));
    assert_eq!(block.image_media_type, Some(1));
    assert_eq!(block.image_locations, [hex(&PROVIDER)]);
    assert_eq!(block.aspect_ratio, Some(1));
    let words = &verified.blocks[0];
    assert_eq!(words.image_size, None);
    assert!(words.image_locations.is_empty());
}

#[test]
fn a_manifest_that_does_not_belong_is_refused() {
    let f = Fixture::build();
    // Signed by a device in good standing of another account.
    let foreign = Fixture::image_post(ManifestSigner::OtherAccount);
    assert_eq!(
        code(verify_image_post(
            &foreign,
            foreign.published.manifest.clone()
        )),
        ErrorCode::WrongAccount
    );
    // Signed by a device key revoked before the hub received it.
    let revoked = Fixture::image_post(ManifestSigner::RevokedDevice);
    assert_eq!(
        code(verify_image_post(
            &revoked,
            revoked.published.manifest.clone()
        )),
        ErrorCode::WrongSigner
    );
    // Another manifest than the one the post names.
    let good = Fixture::image_post(ManifestSigner::Device);
    assert_eq!(
        code(verify_image_post(&good, f.image.manifest.clone())),
        ErrorCode::ManifestMismatch
    );
}

#[test]
fn provider_entries_name_the_addresses_to_fetch_from() {
    let state = ready();
    let addresses = ["https://media.example", "https://backup.example/objects"];
    let (provider, entry) = Fixture::provider_entry(0x51, &addresses, 60, false);
    assert_eq!(
        state.verify_provider_entry(&provider, &entry, NOW).unwrap(),
        addresses
    );
    // The entry of another provider.
    assert_eq!(
        code(state.verify_provider_entry(&[0x52; 32], &entry, NOW)),
        ErrorCode::WrongProvider
    );
    // Signed by the hub's media key, not its directory key.
    let (provider, by_media) = Fixture::provider_entry(0x51, &addresses, 60, true);
    assert_eq!(
        code(state.verify_provider_entry(&provider, &by_media, NOW)),
        ErrorCode::WrongSigner
    );
    assert_eq!(
        code(state.verify_provider_entry(&provider[..31], &entry, NOW)),
        ErrorCode::InvalidInput
    );
    // Fresh for a day and the 300 seconds of clock skew after its answer
    // time, 60 seconds before NOW.
    let last = NOW - 60 + 86_400 + 300;
    assert!(
        ready()
            .verify_provider_entry(&provider, &entry, last - 1)
            .is_ok()
    );
    assert_eq!(
        code(ready().verify_provider_entry(&provider, &entry, last)),
        ErrorCode::Expired
    );
}

#[test]
fn downloaded_bytes_count_only_when_size_and_hash_match() {
    let bytes = b"the bytes of an image".as_slice();
    let id = content_id(bytes);
    let size = u64::try_from(bytes.len()).unwrap();

    let check = ObjectCheck::new(&id, size).unwrap();
    let (head, tail) = bytes.split_at(5);
    check.update(head).unwrap();
    assert_eq!(check.received(), 5);
    check.update(tail).unwrap();
    check.finish().unwrap();
    assert_eq!(code(check.finish()), ErrorCode::InvalidInput);
    assert_eq!(code(check.update(b"")), ErrorCode::InvalidInput);

    // One byte too many stops the download at once.
    let check = ObjectCheck::new(&id, size).unwrap();
    check.update(bytes).unwrap();
    assert_eq!(code(check.update(b"!")), ErrorCode::SizeMismatch);
    assert_eq!(code(check.finish()), ErrorCode::SizeMismatch);

    let short = ObjectCheck::new(&id, size).unwrap();
    short.update(&bytes[1..]).unwrap();
    assert_eq!(code(short.finish()), ErrorCode::SizeMismatch);

    let mut changed = bytes.to_vec();
    changed[0] ^= 1;
    let wrong = ObjectCheck::new(&id, size).unwrap();
    wrong.update(&changed).unwrap();
    assert_eq!(code(wrong.finish()), ErrorCode::HashMismatch);

    assert_eq!(
        code(ObjectCheck::new(&id[1..], size)),
        ErrorCode::InvalidInput
    );
}

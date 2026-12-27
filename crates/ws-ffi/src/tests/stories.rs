//! Signing stories and their manifests.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::*;

#[test]
fn a_text_story_matches_the_vector_and_only_a_publishable_one_is_signed() {
    let v = json(STORIES);
    let case = v["stories"].as_array().unwrap().iter();
    let case = case.clone().find(|c| c["name"] == "text").unwrap();
    let contents = &case["expected"]["contents"];
    // The stories vectors share the creator's seed with the posts vectors,
    // which hold an ML-DSA-87 key to make a session with.
    let device = session(
        &json(POSTS),
        "creator",
        &unhex(s(contents, "account")),
        POSTS_HUB,
    );
    let text = s(&contents["content"], "text");
    let draft = StoryDraft {
        language: contents["language"].as_str().map(str::to_owned),
        ..StoryDraft::default()
    };
    let paid = StoryDraft {
        paid_partnership: true,
        ..draft.clone()
    };
    let mine = device
        .sign_story(text, &draft, u(contents, "created_at"))
        .unwrap();
    assert_eq!(
        signed_part(&mine.envelope),
        signed_part(&unhex(s(case, "story")))
    );
    assert_eq!(mine.story_id_text, crate::content_id_text(&mine.envelope));
    assert_eq!(mine.story_id, crate::content_id(&mine.envelope));
    assert_eq!(
        mine.body,
        format!(
            "{{\"story\":\"{}\"}}",
            crate::encoding::base64url(&mine.envelope)
        )
    );
    // The label is the payload's byte after the version, the account, the
    // created at and the language "en" (stories section 7).
    let label = ENVELOPE_HEADER_LEN + 1 + 16 + 8 + 1 + 2;
    let paid = device
        .sign_story(text, &paid, u(contents, "created_at"))
        .unwrap();
    assert_eq!((mine.envelope[label], paid.envelope[label]), (0, 1));
    // The hub's publish rule refuses a text that ends in a space.
    assert_eq!(
        code(device.sign_story("Off to the lake. ", &draft, 0)),
        ErrorCode::InvalidFormat
    );
}

#[test]
fn an_image_story_and_its_manifest_pass_the_reference_verifier() {
    let v = json(STORIES);
    let pv = json(POSTS);
    let account_bytes = account(&v, "account");
    let device = session(&pv, "creator", &account_bytes, POSTS_HUB);
    let created_at: u64 = 1_800_000_000;
    let image = DraftImage {
        content_id: crate::content_id(b"test-image-bytes-for-story"),
        size: 1024,
        media_type: 1,
        width: 1080,
        height: 1920,
        aspect_ratio: 4,
        alt_text: "A lake at dawn".to_owned(),
    };
    let mentioned = [0x51; 16];
    let draft = StoryDraft {
        words: Some(StoryWords {
            place: 3,
            text: "Off to the lake".to_owned(),
        }),
        mention: Some(mentioned.to_vec()),
        ..StoryDraft::default()
    };
    let provider = [0xaa; 32];
    let manifest = device
        .sign_story_manifest(&image, &provider, created_at)
        .unwrap();
    let device_vk = VerifyingKey::from_bytes(&verifying_key(&pv, "creator")).unwrap();
    let manifest_verified = ws_protocol::SignedManifest::from_bytes(&manifest.envelope)
        .unwrap()
        .verify(&device_vk, UnixTime::from_secs(created_at))
        .unwrap();
    assert_eq!(
        manifest_verified.contents().expires_at(),
        Some(UnixTime::from_secs(created_at + 86_400))
    );
    let story = device
        .sign_image_story(&image, &manifest.envelope, &draft, created_at)
        .unwrap();
    assert_eq!(story.story_id_text, crate::content_id_text(&story.envelope));
    // The hub publishes it, and the reference verifier passes it.
    let hub_media_key = ws_crypto::SigningKey::from_random_seed(
        ws_crypto::SignatureAlgorithm::MlDsa65,
        &seed(&v, "hub-media"),
    );
    let account_id = AccountId::from_bytes(account_bytes.try_into().unwrap());
    let pub_time = UnixTime::from_secs(created_at);
    let record = ws_protocol::post::Publication::new(
        ws_protocol::ContentId::from_bytes(&story.story_id).unwrap(),
        account_id,
        Receipts::new(pub_time, Some((manifest_verified.id(), pub_time))),
        pub_time,
    )
    .unwrap()
    .sign(&hub_media_key)
    .unwrap();
    let directory = DirectoryAnswers::from_hub_records()
        .with_device_key(&device_vk, account_id, KeyStatus::Active)
        .with_hub_media_key(hub_media_key.verifying_key(), KeyStatus::Active);
    let published = ws_protocol::story::PublishedStory::verify_bytes(
        record.as_bytes(),
        story.envelope.as_slice(),
        Some(&manifest.envelope),
        &directory,
        None,
        Some(&account_id),
        pub_time,
    )
    .unwrap();
    assert!(published.manifest().is_some());
    assert_eq!(published.expires_at(), pub_time.saturating_add(86_400));
    let words = published.story().words().unwrap();
    assert_eq!((words.place().code(), words.text()), (3, "Off to the lake"));
    // The body holds the opening of the mention, and the signed story does not
    // name the account.
    let body: Value = serde_json::from_str(&story.body).unwrap();
    let opening = URL_SAFE_NO_PAD.decode(s(&body, "mention")).unwrap();
    let shown = published.story().mentioned(&opening);
    assert_eq!(shown, Some(AccountId::from_bytes(mentioned)));
    let held = |bytes: &[u8]| bytes.windows(16).any(|part| part == mentioned);
    assert!(!held(&story.envelope));
}

#[test]
fn image_story_signing_refuses_wrong_drafts() {
    let pv = json(POSTS);
    let account = [0xac; 16];
    let device = session(&pv, "creator", &account, POSTS_HUB);
    let created_at: u64 = 1_800_000_000;
    let original = crate::content_id(b"test-image-bytes");
    let image = DraftImage {
        content_id: original.clone(),
        size: 1024,
        media_type: 1,
        width: 1080,
        height: 1920,
        aspect_ratio: 4,
        alt_text: String::new(),
    };
    let draft = PostDraft {
        blocks: vec![crate::DraftBlock::Image {
            image: image.clone(),
        }],
        language: None,
        paid_partnership: false,
    };
    let provider = [0xaa; 32];
    let manifest = device
        .sign_story_manifest(&image, &provider, created_at)
        .unwrap();
    // A manifest without an expiry time (from sign_manifest, not sign_story_manifest).
    let lasting_manifest = device.sign_manifest(&draft, &provider, created_at).unwrap();
    // Lasting manifest.
    assert_eq!(
        code(device.sign_image_story(
            &image,
            &lasting_manifest.envelope,
            &StoryDraft::default(),
            created_at
        )),
        ErrorCode::LastingManifest,
        "lasting manifest"
    );
    // The draft of a part names one, and no other.
    let approval = StoryDraft {
        for_approval: true,
        ..StoryDraft::default()
    };
    device
        .sign_image_story(&image, &lasting_manifest.envelope, &approval, created_at)
        .unwrap();
    assert_eq!(
        code(device.sign_image_story(&image, &manifest.envelope, &approval, created_at)),
        ErrorCode::ExpiringManifest
    );
    // Manifest of another original.
    let other = DraftImage {
        content_id: crate::content_id(b"other-image-bytes"),
        ..image.clone()
    };
    assert_eq!(
        code(device.sign_image_story(
            &other,
            &manifest.envelope,
            &StoryDraft::default(),
            created_at
        )),
        ErrorCode::ManifestMismatch,
        "manifest of another original"
    );
    // Aspect ratio other than 9:16.
    let square = DraftImage {
        content_id: original,
        width: 1000,
        height: 1000,
        aspect_ratio: 1,
        ..image.clone()
    };
    assert_eq!(
        code(device.sign_image_story(
            &square,
            &manifest.envelope,
            &StoryDraft::default(),
            created_at
        )),
        ErrorCode::Malformed,
        "aspect ratio other than 9:16 in sign_image_story"
    );
    assert_eq!(
        code(device.sign_story_manifest(&square, &provider, created_at)),
        ErrorCode::Malformed,
        "aspect ratio other than 9:16 in sign_story_manifest"
    );
    // created_at at the top of the range.
    assert_eq!(
        code(device.sign_story_manifest(&image, &provider, u64::MAX - 86_400)),
        ErrorCode::InvalidInput,
        "created_at at the top of the range"
    );
    // Expiring manifest to sign_post.
    assert_eq!(
        code(device.sign_post(&draft, Some(&manifest.envelope), created_at)),
        ErrorCode::ExpiringManifest,
        "expiring manifest to sign_post"
    );
    // Manifest too old at created_at.
    let old = device
        .sign_story_manifest(&image, &provider, created_at - 400)
        .unwrap();
    assert_eq!(
        code(device.sign_image_story(&image, &old.envelope, &StoryDraft::default(), created_at)),
        ErrorCode::Expired,
        "manifest too old at created_at"
    );
}

#[test]
fn words_no_story_can_carry_have_a_fault_and_are_not_signed() {
    let fault = |place, text: String| story_words_fault(&StoryWords { place, text });
    assert_eq!(fault(1, "é".repeat(120)), None);
    assert_eq!(fault(1, "é".repeat(121)), Some(ErrorCode::TooLong));
    assert_eq!(fault(1, "Off ".to_owned()), Some(ErrorCode::InvalidFormat));
    assert_eq!(fault(4, "Off".to_owned()), Some(ErrorCode::Malformed));
    let device = session(&json(POSTS), "creator", &[0xac; 16], POSTS_HUB);
    let words = StoryWords {
        place: 1,
        text: "Off".to_owned(),
    };
    let draft = StoryDraft {
        words: Some(words),
        ..StoryDraft::default()
    };
    assert_eq!(
        code(device.sign_story("A card has no picture.", &draft, 1)),
        ErrorCode::Malformed
    );
}

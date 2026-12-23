//! Image stories with the real identity, directory and media modules on
//! hub clocks the tests set: published and served with their manifest, and
//! refused for each media check of docs/protocol/stories.md, section 10, at
//! its exact edge.

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use common::devices::{Device, Setup, manual_registry, now};
use common::hub::settings_with_grant;
use common::images::png;
use common::staff::{enrolled_owner, staff_call, staff_reply};
use common::storage::{self, TempDir};
use common::stories::{DAY, follow, id, ids, live, put, signed, verified};
use serde_json::json;
use sqlx::PgPool;
use ws_core::{Dispatcher, DispatcherConfig};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_identity::ManualClock;
use ws_protocol::post::{AspectRatio, ImageBlock};
use ws_protocol::story::StoryContent;
use ws_protocol::{ContentId, UnixTime};

/// The length at which [`png`] gives a photo of 9:16.
const PORTRAIT: usize = 22_090;

/// A hub with hosted storage, both on the clock of the test.
struct Hub {
    setup: Setup,
    clock: Arc<ManualClock>,
    provider_clock: ws_storage::ManualClock,
    _hosted: ws_api::hosted::Hosted,
    _dir: TempDir,
}

impl Hub {
    async fn start(pool: PgPool, at: u64) -> Self {
        let clock = Arc::new(ManualClock::new(at));
        let provider_clock = ws_storage::ManualClock::new(UnixTime::from_secs(at));
        let dir = TempDir::new();
        let config = storage::config(&dir);
        let settings = settings_with_grant(at, config.grant_key.verifying_key());
        let (setup, hosted) = Setup::start_manual_hosted(
            pool,
            clock.clone(),
            settings,
            &config,
            provider_clock.clone(),
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        Self {
            setup,
            clock,
            provider_clock,
            _hosted: hosted,
            _dir: dir,
        }
    }

    fn set(&self, at: u64) {
        self.clock.set(at);
        self.provider_clock.set(UnixTime::from_secs(at));
    }

    /// Uploads `photos` and registers a manifest that lists them, made at
    /// the hub's time and expiring at `expiry`, if given. Returns the
    /// content of an image story that shows the first photo.
    async fn photo_story(
        &self,
        device: &Device,
        photos: &[&[u8]],
        expiry: Option<u64>,
    ) -> StoryContent {
        for photo in photos {
            let (grant, _) = storage::grant(&self.setup, device, photo).await;
            storage::upload(&self.setup, &grant, photo).await;
        }
        let expiry = expiry.map(UnixTime::from_secs);
        let at = self.setup.now();
        let manifest = storage::register(&self.setup, device, photos, at, expiry).await;
        image_of(manifest, ContentId::of(photos[0]), "A lake at dawn.")
    }

    async fn delete_manifest(&self, device: &Device, content: &StoryContent) -> common::Reply {
        let path = format!("/media/manifests/{}", manifest_of(content).to_text());
        self.setup.call(device, "DELETE", &path).await
    }

    /// Whether the provider serves `photo` to anyone.
    async fn public(&self, photo: &[u8]) -> bool {
        let id = ContentId::of(photo).to_text();
        let object = common::get(&format!("/hosted-storage/v1/objects/{id}"));
        self.setup.send(object).await.status == StatusCode::OK
    }

    /// Reports `story` as `reporter`. Returns the path of the case that opens.
    async fn case_of(&self, staff: (&SigningKey, &str), reporter: &Device, story: &[u8]) -> String {
        let report = json!({"story_id": id(story), "category": "spam", "ground": "guideline",
                            "explanation": "An advert."});
        let report = report.to_string();
        let report = self
            .setup
            .signed(reporter, "POST", "/moderation/reports", &report);
        let reported = self.setup.send(report).await;
        assert_eq!(reported.status, StatusCode::CREATED, "{:?}", reported.body);
        let (_, queue) = staff_call(&self.setup, staff, "GET", "/moderation/cases", None).await;
        let last = queue["cases"].as_array().and_then(|cases| cases.last());
        let case = last.and_then(|case| case["case_id"].as_str());
        format!("/moderation/cases/{}", case.unwrap_or_default())
    }

    async fn run_outbox(&self) {
        Dispatcher::new(
            ws_app::handler_state(self.setup.state.pool().clone()),
            &manual_registry(&self.clock),
            DispatcherConfig::default(),
        )
        .unwrap_or_else(|err| panic!("{err}"))
        .run_until_idle()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// The newest story of the first account of `reader`'s row.
    async fn row_head(&self, reader: &Device) -> serde_json::Value {
        let row = self.setup.call(reader, "GET", "/stories/following").await;
        assert_eq!(row.status, StatusCode::OK, "{:?}", row.body);
        row.json()["accounts"][0]["newest_story_id"].clone()
    }
}

fn image_of(manifest: ContentId, original: ContentId, alt: &str) -> StoryContent {
    let image = ImageBlock::new(original, AspectRatio::Portrait9x16, alt)
        .unwrap_or_else(|err| panic!("{err}"));
    StoryContent::Image { manifest, image }
}

fn manifest_of(content: &StoryContent) -> ContentId {
    match content {
        StoryContent::Image { manifest, .. } => *manifest,
        StoryContent::Text(_) => panic!("a text story names no manifest"),
    }
}

#[sqlx::test(migrations = false)]
async fn an_image_story_is_published_and_served_with_its_manifest(pool: PgPool) {
    let at = 1_700_100_000;
    let hub = Hub::start(pool, at).await;
    let setup = &hub.setup;
    let quill = setup.device().await;
    let brush = setup.second_device(&quill).await;
    let reader = setup.device().await;
    // One device registers the manifest, another signs the story: the read
    // serves the standings of both keys, or it would not verify.
    let photo = png(PORTRAIT, 1);
    let content = hub.photo_story(&brush, &[&photo], Some(at + DAY)).await;
    let story = signed(&quill, at, content.clone());
    assert_eq!(put(setup, &quill, &story).await.status, StatusCode::CREATED);
    assert_eq!(put(setup, &quill, &story).await.status, StatusCode::OK);

    let page = live(setup, &quill).await;
    assert_eq!(ids(&page), [id(&story)]);
    let hints = &page["stories"][0]["display_hints"];
    assert_eq!(hints.as_array().map(Vec::len), Some(1));
    assert_eq!(hints[0]["original"], ContentId::of(&photo).to_text());
    verified(setup, &quill, &page, 0).await;
    follow(setup, &reader, "PUT", &quill).await;
    assert_eq!(hub.row_head(&reader).await, id(&story));

    // The story holds its manifest until it ends.
    let refused = hub.delete_manifest(&quill, &content).await;
    assert_eq!(
        refused.assert_problem(StatusCode::CONFLICT)["code"],
        "manifest_in_use"
    );
    hub.set(at + DAY);
    assert_eq!(ids(&live(setup, &quill).await), Vec::<String>::new());
    let deleted = hub.delete_manifest(&quill, &content).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
}

#[sqlx::test(migrations = false)]
async fn an_image_story_is_refused_for_each_media_check(pool: PgPool) {
    let at = 1_700_200_000;
    let hub = Hub::start(pool, at - 300).await;
    let setup = &hub.setup;
    let quill = setup.device().await;
    let other = setup.device().await;
    let photo = |seed| png(PORTRAIT, seed);
    let day = Some(at + DAY);
    let old = hub
        .photo_story(&quill, &[&photo(6)], Some(at - 300 + DAY))
        .await;
    hub.set(at - 299);
    let fresh = hub
        .photo_story(&quill, &[&photo(7)], Some(at - 299 + DAY))
        .await;
    hub.set(at - 1);
    let ended = hub.photo_story(&quill, &[&photo(8)], Some(at)).await;
    let ending = hub.photo_story(&quill, &[&photo(9)], Some(at + 1)).await;
    hub.set(at);
    let good = hub.photo_story(&quill, &[&photo(1)], day).await;
    let lasting = hub.photo_story(&quill, &[&photo(3)], None).await;
    let theirs = hub.photo_story(&other, &[&photo(1)], day).await;
    let square = hub.photo_story(&quill, &[&png(12_440, 2)], day).await;
    let two = hub.photo_story(&quill, &[&photo(4), &photo(5)], day).await;
    let elsewhere = image_of(manifest_of(&square), ContentId::of(&photo(1)), "");
    // The media are checked before the text of the story.
    let ended_not_nfc = image_of(manifest_of(&ended), ContentId::of(&photo(8)), "Cafe\u{301}");

    let unprocessable = StatusCode::UNPROCESSABLE_ENTITY;
    for (label, content, status, code) in [
        ("a manifest 300 s old", old, unprocessable, "expired"),
        (
            "a manifest that expires now",
            ended,
            unprocessable,
            "expired",
        ),
        (
            "the same, text not in NFC",
            ended_not_nfc,
            unprocessable,
            "expired",
        ),
        ("no expiry", lasting, unprocessable, "lasting_manifest"),
        (
            "another account",
            theirs,
            StatusCode::FORBIDDEN,
            "wrong_account",
        ),
        (
            "not in the manifest",
            elsewhere,
            unprocessable,
            "unknown_source",
        ),
        (
            "a square original",
            square,
            unprocessable,
            "aspect_mismatch",
        ),
        ("two originals", two, unprocessable, "unused_media"),
    ] {
        let reply = put(setup, &quill, &signed(&quill, at, content)).await;
        assert_eq!(reply.assert_problem(status)["code"], code, "{label}");
    }
    for (label, content) in [
        ("a manifest 299 s old", fresh),
        ("a manifest that expires in 1 s", ending),
    ] {
        let reply = put(setup, &quill, &signed(&quill, at, content)).await;
        assert_eq!(
            reply.status,
            StatusCode::CREATED,
            "{label}: {:?}",
            reply.body
        );
    }

    // The signature is checked before the manifest is looked up.
    let missing = image_of(ContentId::of(b"a"), ContentId::of(b"b"), "");
    let mut forged = signed(&quill, at, missing);
    if let Some(byte) = forged.last_mut() {
        *byte ^= 0xff;
    }
    let reply = put(setup, &quill, &forged).await;
    assert_eq!(
        reply.assert_problem(StatusCode::FORBIDDEN)["code"],
        "bad_signature"
    );

    // A deleted story lets its manifest go, and a retry names the deletion,
    // not the missing manifest.
    let story = signed(&quill, at, good.clone());
    assert_eq!(put(setup, &quill, &story).await.status, StatusCode::CREATED);
    let path = format!("/stories/{}", id(&story));
    let deleted = setup.call(&quill, "DELETE", &path).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let deleted = hub.delete_manifest(&quill, &good).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let reply = put(setup, &quill, &story).await;
    assert_eq!(
        reply.assert_problem(StatusCode::CONFLICT)["code"],
        "story_deleted"
    );

    // A manifest that expires before the story's day is over ends the
    // story for both reads at its expiry time. A retry still gets the
    // record.
    follow(setup, &other, "PUT", &quill).await;
    hub.set(at + 1);
    let content = hub.photo_story(&quill, &[&photo(11)], Some(at + 100)).await;
    let short = signed(&quill, at + 1, content);
    assert_eq!(put(setup, &quill, &short).await.status, StatusCode::CREATED);
    for (time, shown) in [(at + 99, true), (at + 100, false)] {
        hub.set(time);
        let served = ids(&live(setup, &quill).await);
        assert_eq!(served.contains(&id(&short)), shown, "at + {}", time - at);
        assert_eq!(hub.row_head(&other).await, served[0]);
    }
    assert_eq!(put(setup, &quill, &short).await.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_removal_of_an_image_story_can_delist_its_picture(pool: PgPool) {
    // check-allow(test-clock): staff sign at the real time, and the hub starts
    // from it.
    let at = now().as_secs();
    let hub = Hub::start(pool, at).await;
    let setup = &hub.setup;
    let owner = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let owner_id = enrolled_owner(setup, &owner).await;
    let by_owner = (&owner, owner_id.as_str());
    let (author, reporter) = (setup.device().await, setup.device().await);
    let photo = png(PORTRAIT, 7);
    let content = hub.photo_story(&author, &[&photo], Some(at + DAY)).await;
    let story = signed(&author, at, content);
    assert_eq!(
        put(setup, &author, &story).await.status,
        StatusCode::CREATED
    );
    let path = hub.case_of(by_owner, &reporter, &story).await;
    let decision = json!({"outcome": "removed", "ground": "illegal", "delist_media": true,
                          "law": "Section 130 of the Criminal Code",
                          "explanation": "The photo calls for violence."});
    let decide = format!("{path}/decision");
    let (status, decided) = staff_call(setup, by_owner, "POST", &decide, Some(decision)).await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");

    let read = format!("{path}/story");
    let (_, story) = staff_call(setup, by_owner, "GET", &read, None).await;
    let picture = ContentId::of(&photo).to_text();
    assert!(story["manifest"].is_string(), "{story}");
    assert_eq!(story["delisted"], json!([picture]));
    // The outbox takes the bytes off the provider.
    assert!(hub.public(&photo).await);
    hub.run_outbox().await;
    assert!(!hub.public(&photo).await);
}

/// A removal, a deletion and the end of a story leave its photo to moderators
/// alone, and to its author the manifest of a story that ended is a deleted
/// one, reported or not.
#[sqlx::test(migrations = false)]
async fn the_photo_of_a_story_nobody_else_sees_is_shown_to_moderators_alone(pool: PgPool) {
    // check-allow(test-clock): staff sign at the real time, and the hub starts
    // from it.
    let at = now().as_secs();
    let hub = Hub::start(pool, at).await;
    let setup = &hub.setup;
    let owner = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let owner_id = enrolled_owner(setup, &owner).await;
    let by_owner = (&owner, owner_id.as_str());
    let (author, reporter) = (setup.device().await, setup.device().await);
    let photos = [1, 2, 3].map(|seed| png(PORTRAIT, seed));
    let (mut stories, mut contents) = (Vec::new(), Vec::new());
    for photo in &photos {
        contents.push(hub.photo_story(&author, &[photo], Some(at + DAY)).await);
        let story = signed(&author, at, contents[contents.len() - 1].clone());
        let published = put(setup, &author, &story).await;
        assert_eq!(published.status, StatusCode::CREATED);
        stories.push(story);
    }
    let removed = hub.case_of(by_owner, &reporter, &stories[0]).await;
    let kept = hub.case_of(by_owner, &reporter, &stories[1]).await;
    let shown = async || {
        for (case, photo) in [&removed, &kept].into_iter().zip(&photos) {
            let path = format!("{case}/images/{}", ContentId::of(photo).to_text());
            let reply = staff_reply(setup, by_owner, "GET", &path, None).await;
            assert!(reply.body == *photo && !hub.public(photo).await);
        }
    };

    let decision = json!({"outcome": "removed", "ground": "guideline", "rule": "spam",
                          "explanation": "It is an advert."});
    let decide = format!("{removed}/decision");
    let (status, _) = staff_call(setup, by_owner, "POST", &decide, Some(decision)).await;
    assert_eq!(status, StatusCode::CREATED);
    let path = format!("/stories/{}", id(&stories[1]));
    let deleted = setup.call(&author, "DELETE", &path).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    // Its record gives the photo of a removed story to no other story.
    let again = signed(&author, at + 1, contents[0].clone());
    let refused = put(setup, &author, &again).await;
    let refused = refused.assert_problem(StatusCode::CONFLICT);
    assert_eq!(refused["code"], "manifest_mismatch");
    hub.run_outbox().await;
    shown().await;
    assert!(hub.public(&photos[2]).await);

    hub.set(at + DAY);
    let ended = ws_stories::remove_ended_now(&setup.state).await;
    assert_eq!(ended, Ok(1));
    hub.run_outbox().await;
    shown().await;
    let (_, bundle) = setup.export(&author).await;
    let bundle = String::from_utf8_lossy(&bundle.unwrap_or_default()).into_owned();
    assert_eq!(bundle.matches("\"deleted_manifest\"").count(), 3);
}

/// The handlers of the worker know the posts and the stories: a photo that
/// two stories show stays until both are deleted, and then leaves.
#[sqlx::test(migrations = false)]
async fn a_deleted_storys_picture_leaves_with_the_last_story_that_shows_it(pool: PgPool) {
    // check-allow(test-clock): the worker's state reads the real time, and the
    // hub starts from it.
    let at = now().as_secs();
    let hub = Hub::start(pool, at).await;
    let setup = &hub.setup;
    let author = setup.device().await;
    let photo = png(PORTRAIT, 1);
    let content = hub.photo_story(&author, &[&photo], Some(at + DAY)).await;
    let mut stories = Vec::new();
    for made in [at, at + 1] {
        let story = signed(&author, made, content.clone());
        assert_eq!(
            put(setup, &author, &story).await.status,
            StatusCode::CREATED
        );
        stories.push(format!("/stories/{}", id(&story)));
    }
    for (path, then) in stories.iter().zip([true, false]) {
        let deleted = setup.call(&author, "DELETE", path).await;
        assert_eq!(deleted.status, StatusCode::NO_CONTENT);
        hub.run_outbox().await;
        assert_eq!(hub.public(&photo).await, then);
    }
}

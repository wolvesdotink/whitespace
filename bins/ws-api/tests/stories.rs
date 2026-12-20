//! Text stories with the real identity and directory modules, on a hub
//! clock the tests set: a story is published, served with what a viewer
//! that holds only the hub root key needs to verify it, and stops being
//! served at its end, whether or not the worker has removed it.

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now, request};
use common::hub::{Viewer, certificates, list, settings};
use common::{Reply, get};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_identity::ManualClock;
use ws_protocol::post::{AspectRatio, ImageBlock, TextBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{ContentId, UnixTime};

const DAY: u64 = 86_400;

async fn start(pool: PgPool) -> (Setup, Arc<ManualClock>) {
    // check-allow(test-clock): the hub's certificates start from a time the tests then set by hand.
    let start = now().as_secs() + 100_000;
    let clock = Arc::new(ManualClock::new(start));
    let setup = Setup::start_manual(pool, clock.clone(), settings(certificates(start)))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    (setup, clock)
}

fn signed(device: &Device, created_at: u64, content: StoryContent) -> Vec<u8> {
    Story::new(device.account, UnixTime::from_secs(created_at), content)
        .and_then(|story| story.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

fn text(device: &Device, created_at: u64, text: &str) -> Vec<u8> {
    let block = TextBlock::new(text).unwrap_or_else(|err| panic!("{err}"));
    signed(device, created_at, StoryContent::Text(block))
}

fn id(envelope: &[u8]) -> String {
    ContentId::of(envelope).to_text()
}

async fn put(setup: &Setup, device: &Device, envelope: &[u8]) -> Reply {
    let body = json!({ "story": URL_SAFE_NO_PAD.encode(envelope) }).to_string();
    let path = format!("/stories/{}", id(envelope));
    setup.send(setup.signed(device, "PUT", &path, &body)).await
}

async fn live(setup: &Setup, device: &Device) -> Value {
    let path = format!("/stories/by-account/{}", hex(device.account.as_bytes()));
    let reply = setup.send(get(&path)).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.header("cache-control"), "no-store");
    reply.json()
}

fn ids(page: &Value) -> Vec<String> {
    page["stories"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|story| story["story_id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

async fn remove_ended(setup: &Setup) -> u64 {
    ws_stories::remove_ended_now(&setup.state)
        .await
        .unwrap_or_else(|why| panic!("{why}"))
}

fn unb64(value: &Value) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(value.as_str().unwrap_or_default())
        .unwrap_or_else(|err| panic!("{err}"))
}

/// A viewer that learned the hub keys and pinned `device`'s root key.
async fn viewer(setup: &Setup, device: &Device) -> Viewer {
    let mut viewer = Viewer::of_test_root();
    let hub_keys = setup.send(get("/directory/hub-keys")).await;
    viewer
        .learn(&hub_keys.json(), setup.now())
        .unwrap_or_else(|err| panic!("{err}"));
    let path = format!(
        "/directory/accounts/{}/root-key",
        hex(device.account.as_bytes())
    );
    let statement = setup.send(get(&path)).await;
    viewer
        .pin(&device.account, &statement.json(), setup.now())
        .unwrap_or_else(|err| panic!("{err}"));
    viewer
}

#[sqlx::test(migrations = false)]
async fn a_story_is_served_until_its_end_and_never_published_again(pool: PgPool) {
    let (setup, clock) = start(pool).await;
    let quill = setup.device().await;
    let first_at = setup.now().as_secs();
    let first = text(&quill, first_at, "Off to the lake.");
    let published = put(&setup, &quill, &first).await;
    assert_eq!(
        published.status,
        StatusCode::CREATED,
        "{:?}",
        published.body
    );
    clock.advance(10);
    let second = text(&quill, first_at + 10, "Back home.");
    assert_eq!(
        put(&setup, &quill, &second).await.status,
        StatusCode::CREATED
    );
    // A retry gets the first record.
    let retry = put(&setup, &quill, &first).await;
    assert_eq!(retry.status, StatusCode::OK, "{:?}", retry.body);
    assert_eq!(retry.json(), published.json());

    // Newest first, and nothing but the stories, their directory answers
    // and the rule: no count, nothing about readers.
    let page = live(&setup, &quill).await;
    assert_eq!(ids(&page), [id(&second), id(&first)]);
    let mut members: Vec<&str> = page
        .as_object()
        .into_iter()
        .flat_map(|object| object.keys().map(String::as_str))
        .collect();
    members.sort_unstable();
    assert_eq!(members, ["directory", "rule", "stories"]);
    assert_eq!(page["rule"], "newest_first");
    let mut viewer = viewer(&setup, &quill).await;
    for certificate in list(&page["directory"]["hub_key_certificates"]) {
        viewer
            .state
            .keyring_mut()
            .add(&certificate, setup.now())
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let standings = list(&page["directory"]["key_standings"]);
    let shown = viewer
        .state
        .verify_published_story(
            &unb64(&page["stories"][1]["publication"]),
            &unb64(&page["stories"][1]["story"]),
            None,
            standings.iter().map(Vec::as_slice),
            None,
            Some(&quill.account),
            setup.now(),
        )
        .unwrap_or_else(|err| panic!("the served story does not verify: {err}"));
    assert_eq!(shown.id().to_text(), id(&first));
    assert_eq!(shown.expires_at().as_secs(), first_at + DAY);

    // The hub serves the first story until its last second, and from its
    // end on neither the list nor a retry has it, before the worker ran.
    clock.set(first_at + DAY - 1);
    assert_eq!(ids(&live(&setup, &quill).await), [id(&second), id(&first)]);
    clock.set(first_at + DAY);
    assert_eq!(ids(&live(&setup, &quill).await), [id(&second)]);
    let ended = put(&setup, &quill, &first).await;
    assert_eq!(
        ended.assert_problem(StatusCode::UNPROCESSABLE_ENTITY)["code"],
        "expired"
    );
    // The worker removes its row; the id is still never published again.
    assert_eq!(remove_ended(&setup).await, 1);
    let again = put(&setup, &quill, &first).await;
    assert_eq!(
        again.assert_problem(StatusCode::UNPROCESSABLE_ENTITY)["code"],
        "expired"
    );
    assert_eq!(ids(&live(&setup, &quill).await), [id(&second)]);
}

#[sqlx::test(migrations = false)]
async fn a_deleted_story_is_gone_and_its_id_refused_until_and_after_its_end(pool: PgPool) {
    let (setup, clock) = start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let at = setup.now().as_secs();
    let story = text(&quill, at, "Gone soon.");
    assert_eq!(
        put(&setup, &quill, &story).await.status,
        StatusCode::CREATED
    );
    let path = format!("/stories/{}", id(&story));

    // Another account's deletion reads as an unknown story.
    let theirs = setup.call(&moss, "DELETE", &path).await;
    assert_eq!(
        theirs.assert_problem(StatusCode::NOT_FOUND)["code"],
        "story_not_found"
    );
    for _ in 0..2 {
        let reply = setup.call(&quill, "DELETE", &path).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    }
    assert_eq!(ids(&live(&setup, &quill).await), Vec::<String>::new());
    let again = put(&setup, &quill, &story).await;
    assert_eq!(
        again.assert_problem(StatusCode::CONFLICT)["code"],
        "story_deleted"
    );

    // A story whose key is revoked in the second of its publication is
    // withheld; one published before the revocation stays.
    let kept = text(&moss, at, "Before the revocation.");
    assert_eq!(put(&setup, &moss, &kept).await.status, StatusCode::CREATED);
    clock.advance(1);
    let withheld = text(&moss, at + 1, "In the second of the revocation.");
    assert_eq!(
        put(&setup, &moss, &withheld).await.status,
        StatusCode::CREATED
    );
    setup.revoke(&moss).await;
    assert_eq!(ids(&live(&setup, &moss).await), [id(&kept)]);

    clock.set(at + DAY + 1);
    assert_eq!(remove_ended(&setup).await, 3);
    let after = put(&setup, &quill, &story).await;
    assert_eq!(
        after.assert_problem(StatusCode::UNPROCESSABLE_ENTITY)["code"],
        "expired"
    );
}

#[sqlx::test(migrations = false)]
async fn the_hub_refuses_what_section_10_refuses(pool: PgPool) {
    let (setup, _clock) = start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let at = setup.now().as_secs();
    let block = |s: &str| StoryContent::Text(TextBlock::new(s).unwrap_or_else(|e| panic!("{e}")));
    let image = ImageBlock::new(ContentId::of(b"photo"), AspectRatio::Portrait9x16, "")
        .unwrap_or_else(|err| panic!("{err}"));
    let image = StoryContent::Image {
        manifest: ContentId::of(b"manifest"),
        image,
    };
    let other = Story::new(moss.account, UnixTime::from_secs(at), block("Not mine."))
        .and_then(|story| story.sign(&quill.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec();
    let cases: [(&str, &Device, Vec<u8>, StatusCode, &str); 8] = [
        (
            "an image story",
            &quill,
            signed(&quill, at, image),
            StatusCode::UNPROCESSABLE_ENTITY,
            "image_story_not_supported",
        ),
        (
            "created 300 s before the hub clock",
            &quill,
            text(&quill, at - 300, "Late."),
            StatusCode::UNPROCESSABLE_ENTITY,
            "expired",
        ),
        (
            "created 299 s before the hub clock",
            &quill,
            text(&quill, at - 299, "Just in time."),
            StatusCode::CREATED,
            "",
        ),
        (
            "created 301 s after the hub clock",
            &quill,
            text(&quill, at + 301, "Early."),
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_yet_valid",
        ),
        (
            "a text not in NFC",
            &quill,
            text(&quill, at, "Cafe\u{301}"),
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_normalized",
        ),
        (
            "a text of 5001 clusters",
            &quill,
            text(&quill, at, &"a".repeat(5001)),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_long",
        ),
        (
            "a story for another account",
            &quill,
            other,
            StatusCode::FORBIDDEN,
            "wrong_account",
        ),
        (
            "another account's key",
            &moss,
            text(&quill, at, "Signed by quill."),
            StatusCode::FORBIDDEN,
            "wrong_signer",
        ),
    ];
    for (label, device, envelope, status, code) in cases {
        let reply = put(&setup, device, &envelope).await;
        assert_eq!(reply.status, status, "{label}: {:?}", reply.body);
        if !code.is_empty() {
            assert_eq!(reply.json()["code"], code, "{label}");
        }
    }

    // The path names another story than the body.
    let body = json!({ "story": URL_SAFE_NO_PAD.encode(text(&quill, at, "A.")) }).to_string();
    let path = format!("/stories/{}", id(b"another"));
    let reply = setup.send(setup.signed(&quill, "PUT", &path, &body)).await;
    assert_eq!(
        reply.assert_problem(StatusCode::BAD_REQUEST)["code"],
        "story_id_mismatch"
    );
    let account = hex(quill.account.as_bytes());
    for path in [
        format!("/stories/by-account/{}", account.to_uppercase()),
        format!("/stories/by-account/{}", &account[2..]),
        format!("/stories/by-account/{account}?limit=1"),
    ] {
        let reply = setup.send(request("GET", &path, String::new(), None)).await;
        assert_eq!(
            reply.assert_problem(StatusCode::BAD_REQUEST)["code"],
            "malformed",
            "{path}"
        );
    }
}

//! Stories for the tests that publish and read them.

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use ws_protocol::story::{PublishedStory, Story, StoryContent};
use ws_protocol::{ContentId, UnixTime};

use super::devices::{Device, Setup, hex};
use super::hub::{Viewer, list, unb64};
use super::{Reply, get};

pub const DAY: u64 = 86_400;

pub fn signed(device: &Device, created_at: u64, content: StoryContent) -> Vec<u8> {
    Story::new(device.account, UnixTime::from_secs(created_at), content)
        .and_then(|story| story.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

pub fn id(envelope: &[u8]) -> String {
    ContentId::of(envelope).to_text()
}

pub async fn put(setup: &Setup, device: &Device, envelope: &[u8]) -> Reply {
    let body = json!({ "story": URL_SAFE_NO_PAD.encode(envelope) }).to_string();
    let path = format!("/stories/{}", id(envelope));
    setup.send(setup.signed(device, "PUT", &path, &body)).await
}

/// The read by account of `device`'s stories.
pub async fn live(setup: &Setup, device: &Device) -> Value {
    let path = format!("/stories/by-account/{}", hex(device.account.as_bytes()));
    let reply = setup.send(get(&path)).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.header("cache-control"), "no-store");
    reply.json()
}

/// The story ids of a read by account, in its order.
pub fn ids(page: &Value) -> Vec<String> {
    page["stories"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|story| story["story_id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// `reader` follows `account` for the method `PUT`, and unfollows it for
/// `DELETE`.
pub async fn follow(setup: &Setup, reader: &Device, method: &str, account: &Device) {
    let path = format!("/social/following/{}", hex(account.account.as_bytes()));
    let reply = setup.call(reader, method, &path).await;
    assert!(reply.status.is_success(), "{:?}", reply.body);
}

/// The story at `index` of `page`, the read by account of `device`,
/// verified by a viewer that holds only the hub root key.
pub async fn verified(
    setup: &Setup,
    device: &Device,
    page: &Value,
    index: usize,
) -> PublishedStory {
    let mut viewer = Viewer::of_test_root();
    let now = setup.now();
    let hub_keys = setup.send(get("/directory/hub-keys")).await.json();
    let account = hex(device.account.as_bytes());
    let path = format!("/directory/accounts/{account}/root-key");
    let statement = setup.send(get(&path)).await.json();
    viewer
        .learn(&hub_keys, now)
        .and_then(|()| viewer.pin(&device.account, &statement, now))
        .unwrap_or_else(|err| panic!("{err}"));
    for certificate in list(&page["directory"]["hub_key_certificates"]) {
        viewer
            .state
            .keyring_mut()
            .add(&certificate, now)
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let story = &page["stories"][index];
    let manifest = story["manifest"]
        .as_str()
        .map(|_| unb64(&story["manifest"]));
    let standings = list(&page["directory"]["key_standings"]);
    viewer
        .state
        .verify_published_story(
            &unb64(&story["publication"]),
            &unb64(&story["story"]),
            manifest.as_deref(),
            standings.iter().map(Vec::as_slice),
            None,
            Some(&device.account),
            now,
        )
        .unwrap_or_else(|err| panic!("the served story does not verify: {err}"))
}

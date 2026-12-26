//! A viewer's view of the hub, end to end: the hub starts with its keys
//! checked, an account publishes over the HTTP routes, and a viewer that
//! holds only the hub root public key verifies what the hub serves with
//! `DirectoryState::verify_published_post`. Then the device key is revoked,
//! and the viewer sees what section 15 of the post protocol says for a post
//! received before R and for one received at R.
//!
//! The hub clock is set 200 seconds ahead of the system clock, so every
//! reading of it is a time this test chose. Signed requests carry the
//! system time, which stays within the identity module's 300 seconds of
//! skew of that hub clock. The test checks at the end that the system clock
//! did not catch up with the hub clock while it ran.

use crate::common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now, request};
use common::hub::{Viewer, list};
use common::{Reply, get};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_crypto::VerifyingKey;
use ws_protocol::directory::{HubKeyRole, HubKeyring};
use ws_protocol::post::{Block, KeyStatus, Post, TextBlock};
use ws_protocol::{ContentId, Error, KeyId, UnixTime};

fn t(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

/// Moves the stored hub clock to `at`, which must be ahead of the system
/// clock: every reading is then `at` until the test moves it again.
async fn set_hub_clock(pool: &PgPool, at: u64) {
    let moved = sqlx::query("UPDATE identity.clock SET value = $1 WHERE value <= $1")
        .bind(i64::try_from(at).unwrap_or(i64::MAX))
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .rows_affected();
    assert_eq!(moved, 1, "the hub clock never goes back");
}

/// Publishes a post of `device` created at `at`, and returns the post id.
/// The request is signed at the system time, which the identity module's
/// verifier checks it against.
async fn publish_at(setup: &Setup, device: &Device, text: &str, at: u64) -> String {
    let block = Block::Text(TextBlock::new(text).unwrap_or_else(|err| panic!("{err}")));
    let envelope = Post::new(device.account, t(at), None, vec![block])
        .and_then(|post| post.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec();
    let id = ContentId::of(&envelope).to_text();
    let path = format!("/posts/{id}");
    let body = json!({ "post": URL_SAFE_NO_PAD.encode(&envelope) }).to_string();
    let signature = setup.sign(device, device.account, "PUT", &path, &body);
    let reply = setup
        .send(request("PUT", &path, body, Some(&signature)))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    id
}

async fn read(setup: &Setup, id: &str) -> Reply {
    setup.send(get(&format!("/posts/{id}"))).await
}

/// A viewer that pinned the account's root key from the hub's answer at
/// `at`. With `all`, it learned every certificate of
/// `GET /directory/hub-keys` first. Without it, it learned only the
/// directory key certificates the pin needs, and the media key
/// certificate has to come with the post answers.
async fn viewer(setup: &Setup, device: &Device, at: u64, all: bool) -> Viewer {
    let mut viewer = Viewer::of_test_root();
    let hub_keys = setup.send(get("/directory/hub-keys")).await;
    assert_eq!(hub_keys.status, StatusCode::OK, "{:?}", hub_keys.body);
    let mut body = hub_keys.json();
    if !all {
        let root = viewer.state.keyring_mut().root_key().clone();
        let kept: Vec<Value> = list(&body["certificates"])
            .into_iter()
            .filter(|bytes| role_of(&root, bytes, at) == HubKeyRole::Directory)
            .map(|bytes| json!(URL_SAFE_NO_PAD.encode(bytes)))
            .collect();
        assert!(!kept.is_empty(), "no directory key certificate");
        body["certificates"] = json!(kept);
    }
    viewer
        .learn(&body, t(at))
        .unwrap_or_else(|err| panic!("{err}"));
    let statement = setup
        .send(get(&format!(
            "/directory/accounts/{}/root-key",
            hex(device.account.as_bytes())
        )))
        .await;
    assert_eq!(statement.status, StatusCode::OK, "{:?}", statement.body);
    viewer
        .pin(&device.account, &statement.json(), t(at))
        .unwrap_or_else(|err| panic!("{err}"));
    viewer
}

/// The role of the hub key certificate `bytes`, verified under `root`.
fn role_of(root: &VerifyingKey, bytes: &[u8], at: u64) -> HubKeyRole {
    let mut keyring = HubKeyring::new(root).unwrap_or_else(|err| panic!("{err}"));
    keyring
        .add(bytes, t(at))
        .unwrap_or_else(|err| panic!("{err}"));
    let (_, standing) = keyring
        .keys()
        .next()
        .unwrap_or_else(|| panic!("no key learned"));
    standing.role()
}

/// The status of `key_id` that `viewer` resolves from the standings in
/// `body` at `at`.
fn standing_of(viewer: &mut Viewer, body: &Value, key_id: &KeyId, at: u64) -> Option<KeyStatus> {
    let standings = list(&body["directory"]["key_standings"]);
    viewer
        .state
        .resolve(standings.iter().map(Vec::as_slice), t(at))
        .unwrap_or_else(|err| panic!("{err}"))
        .device_key(key_id)
        .map(|(_, status)| status)
}

#[sqlx::test(migrations = false)]
async fn a_viewer_with_only_the_root_key_verifies_served_posts_across_a_revocation(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let quill = setup.device().await;
    let key_id = KeyId::of(quill.key.verifying_key());

    let start = now().as_secs() + 200;
    set_hub_clock(&pool, start).await;
    let early = publish_at(&setup, &quill, "Received before R.", start).await;
    let r = start + 10;
    set_hub_clock(&pool, r).await;
    let late = publish_at(&setup, &quill, "Received at R.", r).await;

    // Both verify while the key is active, from the hub root key and the
    // served bytes alone: this viewer learns the media key certificate
    // from the post answers, not from the hub key list.
    let mut before = viewer(&setup, &quill, r, false).await;
    let early_body = read(&setup, &early).await.json();
    let late_body = read(&setup, &late).await.json();
    let mut received = Vec::new();
    for body in [&early_body, &late_body] {
        let published = before
            .verify(body, t(r))
            .unwrap_or_else(|err| panic!("does not verify: {err}"));
        assert_eq!(published.publication().contents().account(), quill.account);
        received.push(published.publication().contents().received_at());
    }
    assert_eq!(received, [t(start), t(r)]);
    assert_eq!(
        standing_of(&mut before, &late_body, &key_id, r),
        Some(KeyStatus::Active)
    );

    // The account revokes the key. The hub clock still reads r, so R is r:
    // the late post was received at R.
    assert_eq!(setup.revoke(&quill).await, r);

    // The early post is still served, and its answer now carries the
    // revocation at R, signed by the directory key. A viewer accepts it:
    // received before R.
    let mut after = viewer(&setup, &quill, r, true).await;
    let early_reply = read(&setup, &early).await;
    assert_eq!(early_reply.status, StatusCode::OK, "{:?}", early_reply.body);
    let published = after
        .verify(&early_reply.json(), t(r))
        .unwrap_or_else(|err| panic!("the early post does not verify: {err}"));
    assert_eq!(published.publication().contents().received_at(), t(start));
    assert_eq!(
        standing_of(&mut after, &early_reply.json(), &key_id, r),
        Some(KeyStatus::RevokedAt(t(r)))
    );

    // The late post is no longer served.
    let late_reply = read(&setup, &late).await;
    assert_eq!(late_reply.status, StatusCode::NOT_FOUND);
    assert_eq!(late_reply.json()["code"], "post_not_found");

    // A viewer that kept the late post's bytes asks the directory for the
    // key's standing, and refuses the post: received at R is not before R.
    let standing = setup
        .send(get(&format!(
            "/directory/key-standings/{}",
            hex(key_id.as_bytes())
        )))
        .await;
    assert_eq!(standing.status, StatusCode::OK, "{:?}", standing.body);
    let mut kept = late_body.clone();
    kept["directory"]["key_standings"] = json!([standing.json()["answer"]]);
    match after.verify(&kept, t(r)) {
        Err(err) => assert_eq!(err, Error::WrongSigner),
        Ok(_) => panic!("a post received at R verified"),
    }

    // The viewer that verified both before the revocation learns it from
    // the early post's answer, and refuses the late post from then on,
    // even with the answer that showed the key active.
    before
        .verify(&early_reply.json(), t(r))
        .unwrap_or_else(|err| panic!("{err}"));
    match before.verify(&late_body, t(r)) {
        Err(err) => assert_eq!(err, Error::WrongSigner),
        Ok(_) => panic!("a post received at R verified"),
    }

    // Every hub clock reading above was a time the test set.
    assert!(now().as_secs() < start, "the system clock caught up");
}

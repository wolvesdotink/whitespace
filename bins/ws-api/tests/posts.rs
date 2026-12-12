//! The posts module in the complete application, with the production
//! registry: real signatures, the identity module's key directory and hub
//! clock, the social module's follow graph, and the hub media key from
//! `ws_api::state`.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now, request};
use common::{Reply, get};
use serde_json::json;
use sqlx::PgPool;
use ws_crypto::VerifyingKey;
use ws_protocol::post::{Block, DirectoryAnswers, KeyStatus, Post, PublishedPost, TextBlock};
use ws_protocol::{AccountId, ContentId, UnixTime};

/// A text post of `device`'s account, signed by `device`, as envelope bytes.
fn post(device: &Device, text: &str) -> Vec<u8> {
    let block = Block::Text(TextBlock::new(text).unwrap_or_else(|err| panic!("{err}")));
    Post::new(device.account, now(), None, vec![block])
        .and_then(|post| post.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64(value: &serde_json::Value) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(value.as_str().unwrap_or_default())
        .unwrap_or_else(|err| panic!("{err}: {value}"))
}

/// Publishes `envelope` with a request signed by `signer`.
async fn publish(setup: &Setup, signer: &Device, envelope: &[u8]) -> Reply {
    let id = ContentId::of(envelope).to_text();
    let body = json!({ "post": b64(envelope) }).to_string();
    setup
        .send(setup.signed(signer, "PUT", &format!("/posts/{id}"), &body))
        .await
}

#[track_caller]
fn assert_refused(reply: &Reply, status: StatusCode, code: &str) {
    let problem = reply.assert_problem(status);
    assert_eq!(problem["code"], code, "{problem}");
}

/// Verifies what `GET /posts/{post_id}` returned with nothing else but
/// the pinned hub media key, as a viewer does.
fn verify_read(reply: &Reply, pinned: &VerifyingKey) -> PublishedPost {
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let body = reply.json();
    let keys: Vec<(VerifyingKey, serde_json::Value)> = body["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|view| {
            let key = VerifyingKey::from_bytes(&unb64(&view["key"]))
                .unwrap_or_else(|err| panic!("{err}"));
            (key, view.clone())
        })
        .collect();
    let mut directory = DirectoryAnswers::new();
    for (key, view) in &keys {
        let status = view["revoked_at"].as_u64().map_or(KeyStatus::Active, |at| {
            KeyStatus::RevokedAt(UnixTime::from_secs(at))
        });
        if view["role"] == "device" {
            let text = view["account"].as_str().unwrap_or_default();
            let bytes: Vec<u8> = (0..16)
                .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap_or_default())
                .collect();
            let account = AccountId::from_bytes(bytes.try_into().unwrap_or([0; 16]));
            directory = directory.with_device_key(key, account, status);
        } else if key == pinned {
            directory = directory.with_hub_media_key(key, status);
        }
    }
    let requested = ContentId::from_text(body["post_id"].as_str().unwrap_or_default())
        .unwrap_or_else(|err| panic!("{err}"));
    PublishedPost::verify_bytes(
        &unb64(&body["publication"]),
        &unb64(&body["post"]),
        None,
        &directory,
        Some(&requested),
        None,
        now(),
    )
    .unwrap_or_else(|err| panic!("the read post does not verify: {err}"))
}

#[sqlx::test(migrations = false)]
async fn a_signed_post_is_published_read_verified_and_deleted(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let envelope = post(&quill, "Morning light on the lake.");
    let id = ContentId::of(&envelope).to_text();

    let reply = publish(&setup, &quill, &envelope).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    assert_eq!(reply.header("location"), format!("/posts/{id}"));
    assert_eq!(reply.header("cache-control"), "no-store");
    let record = unb64(&reply.json()["publication"]);
    let again = publish(&setup, &quill, &envelope).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(unb64(&again.json()["publication"]), record);

    let read = setup.send(get(&format!("/posts/{id}"))).await;
    assert_eq!(read.header("cache-control"), "no-store");
    let published = verify_read(&read, setup.media_key.verifying_key());
    assert_eq!(published.post().as_bytes(), envelope.as_slice());
    assert_eq!(published.publication().contents().account(), quill.account);
    assert_eq!(published.publication().as_bytes(), record.as_slice());

    // The media keys route lists the key that signed the record.
    let keys = setup.send(get("/posts/media-keys")).await.json();
    assert_eq!(
        keys["keys"][0]["key"],
        b64(setup.media_key.verifying_key().as_bytes())
    );
    assert_eq!(keys["keys"][0]["current"], true);

    let reply = setup.call(&quill, "DELETE", &format!("/posts/{id}")).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    assert_refused(
        &setup.send(get(&format!("/posts/{id}"))).await,
        StatusCode::NOT_FOUND,
        "post_not_found",
    );
    assert_refused(
        &publish(&setup, &quill, &envelope).await,
        StatusCode::CONFLICT,
        "post_deleted",
    );
}

#[sqlx::test(migrations = false)]
async fn a_revoked_device_key_publishes_nothing_more(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let phone = setup.device().await;
    let laptop = setup.second_device(&phone).await;
    let early = post(&phone, "Before the revocation.");
    let reply = publish(&setup, &phone, &early).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let published = verify_read(
        &setup
            .send(get(&format!("/posts/{}", ContentId::of(&early).to_text())))
            .await,
        setup.media_key.verifying_key(),
    );
    let received_at = published.publication().contents().received_at().as_secs();

    let r = setup.revoke(&phone).await;
    assert!(
        r >= received_at,
        "R {r} before the receipt time {received_at}"
    );

    // The laptop signs the request, and the post is the phone's: refused.
    let late = post(&phone, "After the revocation.");
    assert_refused(
        &publish(&setup, &laptop, &late).await,
        StatusCode::FORBIDDEN,
        "wrong_signer",
    );
    // The early post is served while R is after its receipt time, and not
    // once R is at it, as section 15 says. Which one holds depends on the
    // second the revocation came in.
    let read = setup
        .send(get(&format!("/posts/{}", ContentId::of(&early).to_text())))
        .await;
    if r > received_at {
        let published = verify_read(&read, setup.media_key.verifying_key());
        assert_eq!(published.post().as_bytes(), early.as_slice());
    } else {
        assert_refused(&read, StatusCode::NOT_FOUND, "post_not_found");
    }
    // The laptop's own posts are fine.
    let reply = publish(&setup, &laptop, &post(&laptop, "From the laptop.")).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
}

#[sqlx::test(migrations = false)]
async fn the_feed_reads_the_follow_graph_of_the_social_module(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let wren = setup.device().await;
    let reader = setup.device().await;
    let quills = post(&quill, "From quill.");
    let wrens = post(&wren, "From wren.");
    for (device, envelope) in [(&quill, &quills), (&wren, &wrens)] {
        let reply = publish(&setup, device, envelope).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    }
    let follow = format!("/social/following/{}", hex(quill.account.as_bytes()));
    let reply = setup.call(&reader, "PUT", &follow).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);

    let feed = setup.call(&reader, "GET", "/posts/feed?limit=10").await;
    assert_eq!(feed.status, StatusCode::OK, "{:?}", feed.body);
    let body = feed.json();
    let ids: Vec<&str> = body["posts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|post| post["post_id"].as_str())
        .collect();
    assert_eq!(ids, [ContentId::of(&quills).to_text()]);
    assert_eq!(body["rule"], "newest_first");
    assert_eq!(body["caught_up"], true);

    // The signed query counts: a changed query breaks the signature.
    let signature = setup.sign(&reader, reader.account, "GET", "/posts/feed?limit=10", "");
    let reply = setup
        .send(request(
            "GET",
            "/posts/feed?limit=11",
            String::new(),
            Some(&signature),
        ))
        .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{:?}", reply.body);

    let reply = setup.call(&reader, "DELETE", &follow).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    let feed = setup.call(&reader, "GET", "/posts/feed").await;
    assert_eq!(feed.json()["posts"], json!([]));
}

#[sqlx::test(migrations = false)]
async fn a_path_that_is_not_utf_8_is_malformed_after_the_signature(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let reply = setup.call(&quill, "DELETE", "/posts/%FF").await;
    assert_refused(&reply, StatusCode::BAD_REQUEST, "malformed");
    let reply = setup
        .send(request("DELETE", "/posts/%FF", String::new(), None))
        .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{:?}", reply.body);
}

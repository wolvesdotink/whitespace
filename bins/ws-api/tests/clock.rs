//! The hub's working keys against the real identity clock: the last
//! second a key signs, the first it does not, a system time that goes
//! back, and a restart. And the certificates the hub accepted, across a
//! restart with other certificate files.
//!
//! Each hub runs on a test clock ahead of the real time, set by the test,
//! with the identity module, its verifier and its key directory all
//! reading it.

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now};
use common::hub::{self, DIRECTORY_SEED, MEDIA_SEED};
use common::{Reply, get};
use serde_json::json;
use sqlx::PgPool;
use ws_directory::CertificateFile;
use ws_identity::ManualClock;
use ws_posts::HubMediaKey;
use ws_protocol::ContentId;
use ws_protocol::directory::{HubKeyRole, HubKeyState};
use ws_protocol::post::{Block, Post, TextBlock};

/// A time well ahead of the real time, so the test clock decides every
/// reading of the hub clock.
fn ahead() -> u64 {
    now().as_secs() + 100_000
}

fn file(name: &str, seed: &[u8; 32], role: HubKeyRole, from: u64, until: u64) -> CertificateFile {
    CertificateFile {
        name: name.to_owned(),
        bytes: hub::certificate(seed, role, from, until, HubKeyState::Active),
    }
}

/// Settings with a media key certificate until `media_until` and a
/// directory key certificate until `directory_until`, both from `from`.
fn settings(from: u64, media_until: u64, directory_until: u64) -> ws_api::HubKeySettings {
    hub::settings(vec![
        file(
            "media.cert",
            &MEDIA_SEED,
            HubKeyRole::Media,
            from,
            media_until,
        ),
        file(
            "directory.cert",
            &DIRECTORY_SEED,
            HubKeyRole::Directory,
            from,
            directory_until,
        ),
    ])
}

async fn stored_clock(pool: &PgPool) -> u64 {
    let value: i64 = sqlx::query_scalar("SELECT value FROM identity.clock")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    value.unsigned_abs()
}

/// A text post of `device`'s account, signed at the hub's time.
fn post(setup: &Setup, device: &Device, text: &str) -> Vec<u8> {
    let block = Block::Text(TextBlock::new(text).unwrap_or_else(|err| panic!("{err}")));
    Post::new(device.account, setup.now(), None, vec![block])
        .and_then(|post| post.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

async fn publish(setup: &Setup, signer: &Device, envelope: &[u8]) -> Reply {
    let id = ContentId::of(envelope).to_text();
    let body = json!({ "post": URL_SAFE_NO_PAD.encode(envelope) }).to_string();
    setup
        .send(setup.signed(signer, "PUT", &format!("/posts/{id}"), &body))
        .await
}

#[track_caller]
fn assert_refused(reply: &Reply, status: StatusCode, code: &str) {
    let problem = reply.assert_problem(status);
    assert_eq!(problem["code"], code, "{problem}");
}

fn max_age(reply: &Reply) -> u64 {
    let value = reply
        .headers
        .get("cache-control")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    value
        .strip_prefix("public, max-age=")
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no max-age in {value:?}"))
}

#[sqlx::test(migrations = false)]
async fn the_directory_key_signs_until_its_last_second_and_never_after(pool: PgPool) {
    let start = ahead();
    let until = start + 1000;
    let clock = Arc::new(ManualClock::new(start));
    let setup = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start, start + 86_400, until),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let quill = setup.device().await;
    let path = format!(
        "/directory/key-standings/{}",
        hex(ws_protocol::KeyId::of(quill.key.verifying_key()).as_bytes())
    );

    // The last second of the window: a new answer, which a cache keeps
    // for the one second the key has left.
    clock.set(until - 1);
    let reply = setup.send(get(&path)).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(max_age(&reply), 1);
    assert_eq!(stored_clock(&pool).await, until - 1);

    // At valid until the hub refuses, also the answer it stored a second
    // ago, and the refusal stores the reading.
    clock.set(until);
    assert_refused(
        &setup.send(get(&path)).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    assert_eq!(stored_clock(&pool).await, until);

    // The system time goes back: the hub clock does not.
    clock.set(until - 10);
    assert_refused(
        &setup.send(get(&path)).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    assert_eq!(stored_clock(&pool).await, until);

    // A restart with the same certificates refuses to serve.
    let restarted = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start, start + 86_400, until),
    )
    .await;
    assert!(
        matches!(restarted, Err(ws_api::RunError::Keys(_))),
        "{:?}",
        restarted.err()
    );
}

#[sqlx::test(migrations = false)]
async fn the_media_key_signs_until_its_last_second_and_never_after(pool: PgPool) {
    let start = ahead();
    let until = start + 1000;
    let clock = Arc::new(ManualClock::new(start));
    let setup = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start, until, start + 86_400),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let quill = setup.device().await;
    let posts = |pool: PgPool| async move {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM posts.posts")
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        count
    };

    clock.set(until - 1);
    let first = post(&setup, &quill, "The last second.");
    let reply = publish(&setup, &quill, &first).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    assert_eq!(posts(pool.clone()).await, 1);

    // At valid until the publication is refused, nothing of it is stored
    // but the clock reading.
    clock.set(until);
    let second = post(&setup, &quill, "Too late.");
    assert_refused(
        &publish(&setup, &quill, &second).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    assert_eq!(posts(pool.clone()).await, 1);
    assert_eq!(stored_clock(&pool).await, until);

    // The system time goes back: the hub clock does not.
    clock.set(until - 10);
    let third = post(&setup, &quill, "Back in time.");
    assert_refused(
        &publish(&setup, &quill, &third).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    assert_eq!(posts(pool.clone()).await, 1);
    assert_eq!(stored_clock(&pool).await, until);

    let restarted = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start, until, start + 86_400),
    )
    .await;
    assert!(
        matches!(restarted, Err(ws_api::RunError::Keys(_))),
        "{:?}",
        restarted.err()
    );
}

fn certificates_of(reply: &Reply) -> Vec<Vec<u8>> {
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    hub::list(&reply.json()["certificates"])
}

#[sqlx::test(migrations = false)]
async fn a_certificate_the_hub_accepted_stays_when_its_file_goes(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let old_media = [0x09; 32];
    let revocation = hub::certificate(
        &old_media,
        HubKeyRole::Media,
        start - 100,
        start + 86_400,
        HubKeyState::Revoked(ws_protocol::UnixTime::from_secs(start - 100)),
    );
    let mut first = settings(start - 60, start + 86_400, start + 86_400);
    first.certificates.push(CertificateFile {
        name: "old-media-revoked.cert".to_owned(),
        bytes: revocation.clone(),
    });
    let setup = Setup::start_manual(pool.clone(), clock.clone(), first)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(certificates_of(&setup.send(get("/directory/hub-keys")).await).contains(&revocation));

    // The next deployment leaves the revocation's file out. The hub still
    // serves it.
    let restarted = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start - 60, start + 86_400, start + 86_400),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert!(
        certificates_of(&restarted.send(get("/directory/hub-keys")).await).contains(&revocation)
    );
}

#[sqlx::test(migrations = false)]
async fn a_post_whose_media_certificate_is_gone_is_not_served_as_verifiable(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let first = settings(start - 60, start + 86_400, start + 86_400);
    let media_certificate = first.certificates[0].bytes.clone();
    let setup = Setup::start_manual(pool.clone(), clock.clone(), first)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let quill = setup.device().await;
    let envelope = post(&setup, &quill, "Signed by the first media key.");
    let reply = publish(&setup, &quill, &envelope).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let path = format!("/posts/{}", ContentId::of(&envelope).to_text());
    let reply = setup.send(get(&path)).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);

    // The certificate of the first media key is lost: removed from the
    // database by hand, and not in the files of the next deployment, which
    // has a new media key.
    sqlx::query("DELETE FROM directory.hub_key_certificates WHERE certificate = $1")
        .bind(&media_certificate)
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let new_media = [0x0a; 32];
    let mut second = hub::settings(vec![
        file(
            "media.cert",
            &new_media,
            HubKeyRole::Media,
            start - 60,
            start + 86_400,
        ),
        file(
            "directory.cert",
            &DIRECTORY_SEED,
            HubKeyRole::Directory,
            start - 60,
            start + 86_400,
        ),
    ]);
    second.media_key = HubMediaKey::from_seed(&new_media);
    let restarted = Setup::start_manual(pool.clone(), clock.clone(), second)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // A viewer could not verify the post's record, so the hub says so.
    assert_refused(
        &restarted.send(get(&path)).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    // A post of the new media key is served.
    let envelope = post(&restarted, &quill, "Signed by the new media key.");
    let reply = publish(&restarted, &quill, &envelope).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let path = format!("/posts/{}", ContentId::of(&envelope).to_text());
    let reply = restarted.send(get(&path)).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
}

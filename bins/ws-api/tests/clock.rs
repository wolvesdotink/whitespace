//! The hub's working keys against the real identity clock: the last
//! second a key signs, the first it does not, a system time that goes
//! back, and a restart. The certificates the hub accepted, across a
//! restart with other certificate files. And two deployments that
//! overlap, in both orders.
//!
//! A working key that a later start replaced, a role left out between two
//! rotations, and a start that refuses after it stored a certificate the
//! running process has not loaded, or after it stored none. A stored
//! publication record whose media key is revoked, and a device key that is
//! also a certified hub key.
//!
//! Each hub runs on a test clock, set by the test, with its start, the
//! identity module, its verifier and its key directory all reading it.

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

/// Migrates the database and sets the stored hub clock to `value`, as a
/// hub that ran before left it.
async fn stored_clock_at(pool: &PgPool, clock: &Arc<ManualClock>, value: u64) {
    common::devices::manual_registry(clock)
        .migrate(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("UPDATE identity.clock SET value = $1")
        .bind(i64::try_from(value).unwrap_or(i64::MAX))
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// The stored hub clock is 1 second before the directory key's valid
/// until, and the system time is at it: the start refuses and stores that
/// reading. After the system time goes back a second, a start with no
/// request in between still refuses.
#[sqlx::test(migrations = false)]
async fn a_start_that_refuses_stores_the_reading_it_refused_at(pool: PgPool) {
    let start = ahead();
    let until = start + 100;
    let clock = Arc::new(ManualClock::new(until));
    stored_clock_at(&pool, &clock, until - 1).await;

    let refused = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start, start + 86_400, until),
    )
    .await;
    assert!(
        matches!(refused, Err(ws_api::RunError::Keys(_))),
        "{:?}",
        refused.err()
    );
    assert_eq!(stored_clock(&pool).await, until);

    clock.set(until - 1);
    let again = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start, start + 86_400, until),
    )
    .await;
    assert!(
        matches!(again, Err(ws_api::RunError::Keys(_))),
        "{:?}",
        again.err()
    );
    assert_eq!(stored_clock(&pool).await, until);
}

/// Certificates issued 300 seconds after the system time, the most the
/// clock skew allows at the start: the start accepts and stores them and
/// its reading. After the system time goes back a second, at which the
/// same certificates would be refused as not yet valid, a start with no
/// request in between accepts them again, at the stored reading.
#[sqlx::test(migrations = false)]
async fn a_start_that_accepts_stores_the_reading_it_accepted_at(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    stored_clock_at(&pool, &clock, start - 1).await;
    let issued = start + 300;

    let first = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(issued, issued + 86_400, issued + 86_400),
    )
    .await;
    assert!(first.is_ok(), "{:?}", first.err());
    assert_eq!(stored_clock(&pool).await, start);

    clock.set(start - 1);
    let restarted = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(issued, issued + 86_400, issued + 86_400),
    )
    .await;
    assert!(restarted.is_ok(), "{:?}", restarted.err());
    assert_eq!(stored_clock(&pool).await, start);
}

/// A revocation of the test media key since `since`. Signatures are
/// randomized, so a test makes it once and compares those bytes.
fn media_revocation(from: u64, until: u64, since: u64) -> Vec<u8> {
    hub::certificate(
        &MEDIA_SEED,
        HubKeyRole::Media,
        from,
        until,
        HubKeyState::Revoked(ws_protocol::UnixTime::from_secs(since)),
    )
}

/// The seed of the media key of the deployment after a rotation.
const NEW_MEDIA_SEED: [u8; 32] = [0x0b; 32];

/// The certificate files of a deployment that keeps the directory key and
/// gets a new media key, with the certificate `revocation`. Deployments
/// with the same settings share these bytes, as copies of one set of files
/// do.
fn rotated_files(from: u64, until: u64, revocation: &[u8]) -> Vec<CertificateFile> {
    vec![
        file(
            "media.cert",
            &NEW_MEDIA_SEED,
            HubKeyRole::Media,
            from,
            until,
        ),
        file(
            "directory.cert",
            &DIRECTORY_SEED,
            HubKeyRole::Directory,
            from,
            until,
        ),
        CertificateFile {
            name: "old-media-revoked.cert".to_owned(),
            bytes: revocation.to_vec(),
        },
    ]
}

/// The settings of a deployment with the new media key and `files`.
fn rotated(files: &[CertificateFile]) -> ws_api::HubKeySettings {
    let mut settings = hub::settings(files.to_vec());
    settings.media_key = HubMediaKey::from_seed(&NEW_MEDIA_SEED);
    settings
}

/// Deployment A runs, then deployment B starts with the same directory key
/// and providers, a new media key and a revocation of A's media key. Both
/// keep running. A no longer publishes, serves posts or directory answers,
/// or lists certificates, and B does all of it. A third deployment with
/// B's settings serves side by side with B.
#[sqlx::test(migrations = false)]
async fn a_deployment_with_other_keys_stops_the_one_before_it(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let a = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start - 60, start + 86_400, start + 86_400),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let quill = a.device().await;
    let early = post(&a, &quill, "Before the rotation.");
    assert_eq!(
        publish(&a, &quill, &early).await.status,
        StatusCode::CREATED
    );
    let early_path = format!("/posts/{}", ContentId::of(&early).to_text());
    assert_eq!(a.send(get(&early_path)).await.status, StatusCode::OK);
    let key_path = format!(
        "/directory/key-standings/{}",
        hex(ws_protocol::KeyId::of(quill.key.verifying_key()).as_bytes())
    );

    let revocation = media_revocation(start - 60, start + 86_400, start);
    let files = rotated_files(start - 60, start + 86_400, &revocation);
    let b = Setup::start_manual(pool.clone(), clock.clone(), rotated(&files))
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // A, still running, refuses everything that needs its keys.
    let late = post(&a, &quill, "After the rotation, through A.");
    assert_refused(
        &publish(&a, &quill, &late).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    for path in [&early_path, &key_path, &"/directory/hub-keys".to_owned()] {
        assert_refused(
            &a.send(get(path)).await,
            StatusCode::SERVICE_UNAVAILABLE,
            "hub_key_unusable",
        );
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM posts.posts")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(count, 1);

    // B serves, with the revocation, and refuses the post of the revoked
    // media key as unverifiable.
    assert!(certificates_of(&b.send(get("/directory/hub-keys")).await).contains(&revocation));
    assert_eq!(b.send(get(&key_path)).await.status, StatusCode::OK);
    let fresh = post(&b, &quill, "After the rotation, through B.");
    assert_eq!(
        publish(&b, &quill, &fresh).await.status,
        StatusCode::CREATED
    );
    let fresh_path = format!("/posts/{}", ContentId::of(&fresh).to_text());
    assert_eq!(b.send(get(&fresh_path)).await.status, StatusCode::OK);
    assert_refused(
        &b.send(get(&early_path)).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );

    // The same settings again: both serve.
    let c = Setup::start_manual(pool.clone(), clock.clone(), rotated(&files))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for setup in [&b, &c] {
        assert_eq!(
            setup.send(get("/directory/hub-keys")).await.status,
            StatusCode::OK
        );
        assert_eq!(setup.send(get(&fresh_path)).await.status, StatusCode::OK);
    }
    assert_refused(
        &a.send(get("/directory/hub-keys")).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
}

/// The other order: B runs, then A starts with the media key B revoked.
/// A's start reads B's revocation from the database and refuses. With
/// only certificates the database holds, it stores none, and B keeps
/// serving. With an active certificate of its own the database did not
/// hold, it stores that certificate and marks B's configuration unusable,
/// and B serves again after a restart of its settings.
#[sqlx::test(migrations = false)]
async fn a_deployment_with_a_revoked_key_does_not_start_after_the_one_that_revoked_it(
    pool: PgPool,
) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let revocation = media_revocation(start - 60, start + 86_400, start);
    let files = rotated_files(start - 60, start + 86_400, &revocation);
    let b = Setup::start_manual(pool.clone(), clock.clone(), rotated(&files))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let quill = b.device().await;

    let revoked = |result: &Result<Setup, ws_api::RunError>| {
        matches!(
            assert_keys_error(result),
            ws_directory::KeyError::Unusable {
                role: HubKeyRole::Media,
                why: ws_directory::Unusable::Revoked { .. },
                ..
            }
        )
    };
    let a = Setup::start_manual(pool.clone(), clock.clone(), hub::settings(files.clone())).await;
    assert!(revoked(&a), "{:?}", a.err());
    assert_serves(&b, &quill, "B still publishes.").await;

    let a = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start - 60, start + 86_400, start + 86_400),
    )
    .await;
    assert!(revoked(&a), "{:?}", a.err());
    assert_fenced(&b, &quill).await;
    let b_again = Setup::start_manual(pool.clone(), clock.clone(), rotated(&files))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_serves(&b_again, &quill, "B serves after its restart.").await;
}

/// Waits until a backend in this test's database waits for a lock.
async fn wait_for_a_lock_waiter(pool: &PgPool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT l.pid) FROM pg_locks l
             JOIN pg_stat_activity a ON a.pid = l.pid
             WHERE a.datname = current_database() AND NOT l.granted",
        )
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        if waiting > 0 {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "no start waited");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

/// A start waits for another start in progress and reads the certificates
/// that start committed: here a revocation of its own media key, which it
/// refuses. The other start is a transaction of the test that holds the
/// configuration row, as a start does, and commits the revocation.
#[sqlx::test(migrations = false)]
async fn a_start_reads_the_certificates_a_start_before_it_committed(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    stored_clock_at(&pool, &clock, start).await;
    sqlx::query(
        "INSERT INTO directory.configuration (singleton, fingerprint, activated_at)
         VALUES (true, $1, 0) ON CONFLICT (singleton) DO NOTHING",
    )
    .bind(&[7u8; 32][..])
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let mut other = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM directory.configuration FOR UPDATE")
        .execute(&mut *other)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let starting = {
        let (pool, clock) = (pool.clone(), clock.clone());
        tokio::spawn(async move {
            Setup::start_manual(
                pool,
                clock,
                settings(start - 60, start + 86_400, start + 86_400),
            )
            .await
            .err()
            .map(|err| err.to_string())
        })
    };
    wait_for_a_lock_waiter(&pool).await;
    let revocation = media_revocation(start - 60, start + 86_400, start);
    sqlx::query(
        "INSERT INTO directory.hub_key_certificates
             (certificate_hash, key_id, certificate, stored_at)
         VALUES ($1, $2, $3, 0)",
    )
    .bind(&ws_crypto::ContentHash::of(&revocation).as_bytes()[..])
    .bind(&ws_protocol::KeyId::of(hub::working(&MEDIA_SEED).verifying_key()).as_bytes()[..])
    .bind(&revocation)
    .execute(&mut *other)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    other.commit().await.unwrap_or_else(|err| panic!("{err}"));

    let refused = starting.await.unwrap_or_else(|err| panic!("{err}"));
    assert!(
        refused
            .as_deref()
            .is_some_and(|e| e.contains("media key") && e.contains("revokes")),
        "{refused:?}"
    );
}

/// The seed of the directory key of the deployment after a rotation.
const NEW_DIRECTORY_SEED: [u8; 32] = [0x0c; 32];

async fn posts_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM posts.posts")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

#[track_caller]
fn assert_keys_error(result: &Result<Setup, ws_api::RunError>) -> &ws_directory::KeyError {
    match result {
        Err(ws_api::RunError::Keys(err)) => err,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("the start was accepted"),
    }
}

/// What B, the deployment that serves, must still do while A's router is
/// live: list certificates, answer for `quill`'s key, publish and serve.
async fn assert_serves(setup: &Setup, quill: &Device, text: &str) {
    let reply = setup.send(get("/directory/hub-keys")).await;
    assert_eq!(reply.status, StatusCode::OK, "{text}: {:?}", reply.body);
    let key_path = format!(
        "/directory/key-standings/{}",
        hex(ws_protocol::KeyId::of(quill.key.verifying_key()).as_bytes())
    );
    let reply = setup.send(get(&key_path)).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let envelope = post(setup, quill, text);
    let reply = publish(setup, quill, &envelope).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let path = format!("/posts/{}", ContentId::of(&envelope).to_text());
    let reply = setup.send(get(&path)).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
}

/// What A, a fenced deployment whose router stays live, refuses.
async fn assert_fenced(setup: &Setup, quill: &Device) {
    assert_refused(
        &setup.send(get("/directory/hub-keys")).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    let envelope = post(setup, quill, "Through a fenced deployment.");
    assert_refused(
        &publish(setup, quill, &envelope).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
}

/// The seeds of the media and directory keys of deployment B of a
/// rotation of `role`: the successor for that role, A's key for the other.
fn successor_seeds(role: HubKeyRole) -> ([u8; 32], [u8; 32]) {
    match role {
        HubKeyRole::Media => (NEW_MEDIA_SEED, DIRECTORY_SEED),
        _ => (MEDIA_SEED, NEW_DIRECTORY_SEED),
    }
}

/// The certificate files of deployment B of a rotation of `role`: the
/// successor certified as active next to A's other key. No certificate
/// retires A's key. Restarts of B share these bytes.
fn successor_files(role: HubKeyRole, from: u64, until: u64) -> Vec<CertificateFile> {
    let (media_seed, directory_seed) = successor_seeds(role);
    vec![
        file("media.cert", &media_seed, HubKeyRole::Media, from, until),
        file(
            "directory.cert",
            &directory_seed,
            HubKeyRole::Directory,
            from,
            until,
        ),
    ]
}

/// The settings of deployment B of a rotation of `role`, with `files`.
fn successor(role: HubKeyRole, files: &[CertificateFile]) -> ws_api::HubKeySettings {
    let (media_seed, directory_seed) = successor_seeds(role);
    let mut settings = hub::settings(files.to_vec());
    settings.media_key = HubMediaKey::from_seed(&media_seed);
    settings.directory_key = ws_directory::DirectoryKey::from_seed(&directory_seed);
    settings
}

/// A starts with its keys, B activates a successor for `role` with both
/// certificates active and no retirement, then A restarts with its old
/// settings. The stale start refuses, names the role and the key, stores
/// its clock reading and leaves B active: B keeps serving and publishing
/// while A's router stays live. Identical restarts of B serve side by
/// side, also after the refused start.
async fn a_replaced_key_never_comes_back(pool: PgPool, role: HubKeyRole) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let a_files = settings(start - 60, start + 86_400, start + 86_400).certificates;
    let a_settings = || hub::settings(a_files.clone());
    let a = Setup::start_manual(pool.clone(), clock.clone(), a_settings())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let quill = a.device().await;
    assert_serves(&a, &quill, "Through A.").await;

    let b_files = successor_files(role, start - 60, start + 86_400);
    let b = Setup::start_manual(pool.clone(), clock.clone(), successor(role, &b_files))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_fenced(&a, &quill).await;
    assert_serves(&b, &quill, "Through B.").await;

    clock.set(start + 10);
    let stale = Setup::start_manual(pool.clone(), clock.clone(), a_settings()).await;
    let replaced = match role {
        HubKeyRole::Media => hub::working(&MEDIA_SEED),
        _ => hub::working(&DIRECTORY_SEED),
    };
    let err = assert_keys_error(&stale);
    assert_eq!(
        *err,
        ws_directory::KeyError::Superseded {
            role,
            key_id: ws_protocol::KeyId::of(replaced.verifying_key()),
        }
    );
    let message = err.to_string();
    assert!(
        message.contains(&hex(
            ws_protocol::KeyId::of(replaced.verifying_key()).as_bytes()
        )) && message.contains("a later start activated another"),
        "{message}"
    );
    assert_eq!(stored_clock(&pool).await, start + 10);
    assert_fenced(&a, &quill).await;
    assert_serves(&b, &quill, "Through B, after the stale start.").await;

    let b_again = Setup::start_manual(pool.clone(), clock.clone(), successor(role, &b_files))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_serves(&b, &quill, "Through B, next to its restart.").await;
    assert_serves(&b_again, &quill, "Through the restart of B.").await;
}

#[sqlx::test(migrations = false)]
async fn a_replaced_directory_key_never_comes_back(pool: PgPool) {
    a_replaced_key_never_comes_back(pool, HubKeyRole::Directory).await;
}

#[sqlx::test(migrations = false)]
async fn a_replaced_media_key_never_comes_back(pool: PgPool) {
    a_replaced_key_never_comes_back(pool, HubKeyRole::Media).await;
}

/// A runs. A replacement start carries a revocation of A's media key and
/// configures a new media key without a certificate, so it refuses. The
/// revocation is stored anyway, and A stops publishing and serving at
/// once, while its router stays live. A restart of A's settings that
/// leaves the revocation's file out refuses: the stored revocation
/// applies.
#[sqlx::test(migrations = false)]
async fn a_refused_start_keeps_the_revocation_it_carried(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let a_files = settings(start - 60, start + 86_400, start + 86_400).certificates;
    let a_settings = || hub::settings(a_files.clone());
    let a = Setup::start_manual(pool.clone(), clock.clone(), a_settings())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let quill = a.device().await;
    let early = post(&a, &quill, "Before the revocation.");
    assert_eq!(
        publish(&a, &quill, &early).await.status,
        StatusCode::CREATED
    );
    let early_path = format!("/posts/{}", ContentId::of(&early).to_text());
    assert_eq!(a.send(get(&early_path)).await.status, StatusCode::OK);

    let revocation = media_revocation(start - 60, start + 86_400, start);
    let mut replacement = hub::settings(vec![
        file(
            "directory.cert",
            &DIRECTORY_SEED,
            HubKeyRole::Directory,
            start - 60,
            start + 86_400,
        ),
        CertificateFile {
            name: "old-media-revoked.cert".to_owned(),
            bytes: revocation.clone(),
        },
    ]);
    replacement.media_key = HubMediaKey::from_seed(&NEW_MEDIA_SEED);
    let refused = Setup::start_manual(pool.clone(), clock.clone(), replacement).await;
    assert!(
        matches!(
            assert_keys_error(&refused),
            ws_directory::KeyError::Uncertified {
                role: HubKeyRole::Media,
                ..
            }
        ),
        "{:?}",
        refused.err()
    );

    // A is still running and returns 503 `hub_key_unusable` on requests
    // that reach the configuration check.
    assert_fenced(&a, &quill).await;
    assert_refused(
        &a.send(get(&early_path)).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    assert_eq!(posts_count(&pool).await, 1);

    // A again, without the revocation's file: the stored one applies.
    let restarted = Setup::start_manual(pool.clone(), clock.clone(), a_settings()).await;
    assert!(
        matches!(
            assert_keys_error(&restarted),
            ws_directory::KeyError::Unusable {
                role: HubKeyRole::Media,
                why: ws_directory::Unusable::Revoked { .. },
                ..
            }
        ),
        "{:?}",
        restarted.err()
    );
    assert_fenced(&a, &quill).await;
}

/// A runs. A replacement start carries a retirement of A's directory key
/// and configures a new directory key without a certificate, so it
/// refuses. The refused start commits the retirement and marks A's
/// configuration unusable. A returns 503 `hub_key_unusable` on requests
/// that reach the configuration check, and a restart with A's settings
/// refuses.
#[sqlx::test(migrations = false)]
async fn a_refused_start_keeps_the_retirement_it_carried(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let a_files = settings(start - 60, start + 86_400, start + 86_400).certificates;
    let a_settings = || hub::settings(a_files.clone());
    let a = Setup::start_manual(pool.clone(), clock.clone(), a_settings())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let quill = a.device().await;
    assert_serves(&a, &quill, "Before the retirement.").await;

    let (_, new_directory_seed) = successor_seeds(HubKeyRole::Directory);
    let mut replacement = hub::settings(vec![
        file(
            "media.cert",
            &MEDIA_SEED,
            HubKeyRole::Media,
            start - 60,
            start + 86_400,
        ),
        CertificateFile {
            name: "old-directory-retired.cert".to_owned(),
            bytes: hub::certificate(
                &DIRECTORY_SEED,
                HubKeyRole::Directory,
                start - 60,
                start + 86_400,
                HubKeyState::Retired(ws_protocol::UnixTime::from_secs(start)),
            ),
        },
    ]);
    replacement.directory_key = ws_directory::DirectoryKey::from_seed(&new_directory_seed);
    let refused = Setup::start_manual(pool.clone(), clock.clone(), replacement).await;
    assert!(
        matches!(
            assert_keys_error(&refused),
            ws_directory::KeyError::Uncertified {
                role: HubKeyRole::Directory,
                ..
            }
        ),
        "{:?}",
        refused.err()
    );

    // A is still running and returns 503 `hub_key_unusable` on requests
    // that reach the configuration check.
    assert_fenced(&a, &quill).await;
    assert_eq!(posts_count(&pool).await, 1);

    // A again, without the retirement's file: the stored one applies.
    let restarted = Setup::start_manual(pool.clone(), clock.clone(), a_settings()).await;
    assert!(
        matches!(
            assert_keys_error(&restarted),
            ws_directory::KeyError::Unusable {
                role: HubKeyRole::Directory,
                why: ws_directory::Unusable::Retired { .. },
                ..
            }
        ),
        "{:?}",
        restarted.err()
    );
    assert_fenced(&a, &quill).await;
}

/// A refused start that carries only a renewal of A's media key stores the
/// renewal, a certificate A has not loaded, so it marks A's configuration
/// unusable: A stops serving and publishing until a start activates, as an
/// accepted start with the renewal would stop it. A restart of A's
/// settings loads the retained renewal, activates, lists it and serves.
#[sqlx::test(migrations = false)]
async fn a_refused_start_with_a_renewal_stops_the_running_process_until_a_restart(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let a_files = settings(start - 60, start + 86_400, start + 86_400).certificates;
    let a = Setup::start_manual(pool.clone(), clock.clone(), hub::settings(a_files.clone()))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let quill = a.device().await;
    assert_serves(&a, &quill, "Before the renewal.").await;

    let renewal = hub::certificate(
        &MEDIA_SEED,
        HubKeyRole::Media,
        start,
        start + 2 * 86_400,
        HubKeyState::Active,
    );
    let mut replacement = hub::settings(a_files.clone());
    replacement.certificates.push(CertificateFile {
        name: "media-renewed.cert".to_owned(),
        bytes: renewal.clone(),
    });
    // A grant key without a certificate refuses the start.
    replacement.grant_key = Some(hub::working(&hub::GRANT_SEED).verifying_key().clone());
    let refused = Setup::start_manual(pool.clone(), clock.clone(), replacement).await;
    assert!(
        matches!(
            assert_keys_error(&refused),
            ws_directory::KeyError::Uncertified {
                role: HubKeyRole::Grant,
                ..
            }
        ),
        "{:?}",
        refused.err()
    );
    let stored: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM directory.hub_key_certificates WHERE certificate = $1",
    )
    .bind(&renewal)
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(stored, 1);
    assert_fenced(&a, &quill).await;

    // A restart of A's settings, without the renewal's file, loads the
    // retained renewal and activates.
    let restarted = Setup::start_manual(pool.clone(), clock.clone(), hub::settings(a_files))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(certificates_of(&restarted.send(get("/directory/hub-keys")).await).contains(&renewal));
    assert_serves(&restarted, &quill, "After the restart.").await;
    assert_fenced(&a, &quill).await;
}

/// A runs with its media key retired at a future time T. A later start
/// carries the same certificates and refuses for another reason, a grant
/// key without a certificate. It stores no new certificate, so A keeps
/// serving and publishing before T, and stops signing records at T.
#[sqlx::test(migrations = false)]
async fn a_refused_start_with_no_new_certificate_leaves_a_scheduled_retirement_in_force(
    pool: PgPool,
) {
    let start = ahead();
    let retire_at = start + 100;
    let clock = Arc::new(ManualClock::new(start));
    let a_files = vec![
        CertificateFile {
            name: "media-retiring.cert".to_owned(),
            bytes: hub::certificate(
                &MEDIA_SEED,
                HubKeyRole::Media,
                start - 60,
                start + 86_400,
                HubKeyState::Retired(ws_protocol::UnixTime::from_secs(retire_at)),
            ),
        },
        file(
            "directory.cert",
            &DIRECTORY_SEED,
            HubKeyRole::Directory,
            start - 60,
            start + 86_400,
        ),
    ];
    let a = Setup::start_manual(pool.clone(), clock.clone(), hub::settings(a_files.clone()))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let quill = a.device().await;
    assert_serves(&a, &quill, "Before the refused start.").await;

    let mut same = hub::settings(a_files);
    same.grant_key = Some(hub::working(&hub::GRANT_SEED).verifying_key().clone());
    let refused = Setup::start_manual(pool.clone(), clock.clone(), same).await;
    assert!(
        matches!(
            assert_keys_error(&refused),
            ws_directory::KeyError::Uncertified {
                role: HubKeyRole::Grant,
                ..
            }
        ),
        "{:?}",
        refused.err()
    );

    assert_serves(&a, &quill, "After the refused start.").await;
    clock.set(retire_at - 1);
    assert_serves(&a, &quill, "In the last second before the retirement.").await;
    clock.set(retire_at);
    let envelope = post(&a, &quill, "At the retirement.");
    assert_refused(
        &publish(&a, &quill, &envelope).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    assert_eq!(
        a.send(get("/directory/hub-keys")).await.status,
        StatusCode::OK
    );
}

/// Media key A publishes. B rotates to a new media key while A stays
/// certified as active, and still serves and returns A's record. A start
/// then carries a valid revocation of A and a grant key without a
/// certificate: it refuses, stores the revocation and marks B's
/// configuration unusable. B answers 503 `hub_key_unusable` to a read of
/// A's record, to a fresh signed retry and to the certificate list. A
/// restart of B's settings loads the retained revocation, activates, lists
/// it, and withholds A's record on a read and on a retry.
#[sqlx::test(migrations = false)]
async fn a_refused_start_that_revokes_a_historical_media_key_stops_the_rotated_process(
    pool: PgPool,
) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let a = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start - 60, start + 86_400, start + 86_400),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let quill = a.device().await;
    let early = post(&a, &quill, "Published under media key A.");
    assert_eq!(
        publish(&a, &quill, &early).await.status,
        StatusCode::CREATED
    );
    let early_path = format!("/posts/{}", ContentId::of(&early).to_text());

    let b_files = successor_files(HubKeyRole::Media, start - 60, start + 86_400);
    let b = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        successor(HubKeyRole::Media, &b_files),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_serves(&b, &quill, "Through B.").await;
    assert_eq!(b.send(get(&early_path)).await.status, StatusCode::OK);
    assert_eq!(publish(&b, &quill, &early).await.status, StatusCode::OK);

    let revocation = media_revocation(start - 60, start + 86_400, start);
    let mut revoking = b_files.clone();
    revoking.push(CertificateFile {
        name: "old-media-revoked.cert".to_owned(),
        bytes: revocation.clone(),
    });
    let mut revoking = successor(HubKeyRole::Media, &revoking);
    revoking.grant_key = Some(hub::working(&hub::GRANT_SEED).verifying_key().clone());
    let refused = Setup::start_manual(pool.clone(), clock.clone(), revoking).await;
    assert!(
        matches!(
            assert_keys_error(&refused),
            ws_directory::KeyError::Uncertified {
                role: HubKeyRole::Grant,
                ..
            }
        ),
        "{:?}",
        refused.err()
    );

    clock.set(start + 1);
    for reply in [
        b.send(get(&early_path)).await,
        publish(&b, &quill, &early).await,
        b.send(get("/directory/hub-keys")).await,
    ] {
        assert_refused(&reply, StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    }

    let restarted = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        successor(HubKeyRole::Media, &b_files),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert!(
        certificates_of(&restarted.send(get("/directory/hub-keys")).await).contains(&revocation)
    );
    for reply in [
        restarted.send(get(&early_path)).await,
        publish(&restarted, &quill, &early).await,
    ] {
        assert_refused(&reply, StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    }
    assert_serves(&restarted, &quill, "Through the restart of B.").await;
}

/// The seed of a second grant key.
const NEW_GRANT_SEED: [u8; 32] = [0x0d; 32];

/// The settings of a deployment with A's media and directory keys, the
/// certificates `files` and the grant key of `grant`, if any.
fn with_grant(files: &[CertificateFile], grant: Option<&[u8; 32]>) -> ws_api::HubKeySettings {
    let mut settings = hub::settings(files.to_vec());
    settings.grant_key = grant.map(|seed| hub::working(seed).verifying_key().clone());
    settings
}

/// A start with grant key A, then one with no grant key, then one with
/// grant key B. Leaving the role out keeps A as its last working key, so
/// B supersedes A, and a stale start with A refuses as superseded.
#[sqlx::test(migrations = false)]
async fn omitting_the_grant_key_keeps_its_last_key_for_the_next_rotation(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let mut files = settings(start - 60, start + 86_400, start + 86_400).certificates;
    for (name, seed) in [
        ("grant-a.cert", &hub::GRANT_SEED),
        ("grant-b.cert", &NEW_GRANT_SEED),
    ] {
        files.push(file(
            name,
            seed,
            HubKeyRole::Grant,
            start - 60,
            start + 86_400,
        ));
    }
    for grant in [Some(&hub::GRANT_SEED), None, Some(&NEW_GRANT_SEED)] {
        Setup::start_manual(pool.clone(), clock.clone(), with_grant(&files, grant))
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    let stale = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        with_grant(&files, Some(&hub::GRANT_SEED)),
    )
    .await;
    assert_eq!(
        *assert_keys_error(&stale),
        ws_directory::KeyError::Superseded {
            role: HubKeyRole::Grant,
            key_id: ws_protocol::KeyId::of(hub::working(&hub::GRANT_SEED).verifying_key()),
        }
    );
}

/// A post published under media key A: a retry returns its record while A
/// is usable. Then B revokes A and activates. A fresh signed retry through
/// B gets 503 and the stored record stays as it was.
#[sqlx::test(migrations = false)]
async fn a_retry_never_returns_a_record_of_a_revoked_media_key(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let a = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start - 60, start + 86_400, start + 86_400),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let quill = a.device().await;
    let envelope = post(&a, &quill, "Published under media key A.");
    let first = publish(&a, &quill, &envelope).await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.body);
    let record = first.json()["publication"].clone();
    let retry = publish(&a, &quill, &envelope).await;
    assert_eq!(retry.status, StatusCode::OK, "{:?}", retry.body);
    assert_eq!(retry.json()["publication"], record);

    let stored = |pool: PgPool| async move {
        let record: Vec<u8> = sqlx::query_scalar("SELECT record FROM posts.posts")
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        record
    };
    let before = stored(pool.clone()).await;
    let revocation = media_revocation(start - 60, start + 86_400, start);
    let files = rotated_files(start - 60, start + 86_400, &revocation);
    let b = Setup::start_manual(pool.clone(), clock.clone(), rotated(&files))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    clock.set(start + 1);
    assert_refused(
        &publish(&b, &quill, &envelope).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    assert_eq!(stored(pool.clone()).await, before);
    assert_eq!(posts_count(&pool).await, 1);
}

/// A hub key certificate for the verifying key of `device`, for `role`,
/// signed by the test root.
fn certificate_for_device(device: &Device, role: HubKeyRole, from: u64, until: u64) -> Vec<u8> {
    ws_protocol::directory::HubKeyCertificate::new(
        role,
        device.key.verifying_key(),
        ws_protocol::UnixTime::from_secs(from),
        ws_protocol::UnixTime::from_secs(until),
        HubKeyState::Active,
    )
    .and_then(|c| c.sign(&hub::root()))
    .unwrap_or_else(|err| panic!("{err}"))
    .as_bytes()
    .to_vec()
}

/// Quill publishes. Then a start stores a certificate that names quill's
/// device key as a grant key, outside the working keys. A verifier leaves
/// that device key out of a post's answers, so the hub withholds the post
/// it published before, from the read and the account's list, and
/// refuses a new post the key signs with `wrong_signer`.
#[sqlx::test(migrations = false)]
async fn a_device_key_that_is_also_a_hub_key_signs_no_post_the_hub_serves(pool: PgPool) {
    let start = ahead();
    let clock = Arc::new(ManualClock::new(start));
    let a = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start - 60, start + 86_400, start + 86_400),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let quill = a.device().await;
    let ink = a.device().await;
    let early = post(&a, &quill, "Before the hub certificate.");
    assert_eq!(
        publish(&a, &quill, &early).await.status,
        StatusCode::CREATED
    );
    let other = post(&a, &ink, "By another account.");
    assert_eq!(publish(&a, &ink, &other).await.status, StatusCode::CREATED);
    let early_path = format!("/posts/{}", ContentId::of(&early).to_text());
    assert_eq!(a.send(get(&early_path)).await.status, StatusCode::OK);

    let mut second = settings(start - 60, start + 86_400, start + 86_400);
    second.certificates.push(CertificateFile {
        name: "grant.cert".to_owned(),
        bytes: certificate_for_device(&quill, HubKeyRole::Grant, start - 60, start + 86_400),
    });
    let b = Setup::start_manual(pool.clone(), clock.clone(), second)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    assert_refused(
        &b.send(get(&early_path)).await,
        StatusCode::NOT_FOUND,
        "post_not_found",
    );
    let list = b
        .send(get(&format!(
            "/posts/by-account/{}",
            hex(quill.account.as_bytes())
        )))
        .await;
    assert_eq!(list.status, StatusCode::OK, "{:?}", list.body);
    assert_eq!(list.json()["posts"].as_array().map(Vec::len), Some(0));
    let late = post(&b, &quill, "After the hub certificate.");
    assert_refused(
        &publish(&b, &quill, &late).await,
        StatusCode::FORBIDDEN,
        "wrong_signer",
    );
    // A retry of the post published before is refused the same way.
    assert_refused(
        &publish(&b, &quill, &early).await,
        StatusCode::FORBIDDEN,
        "wrong_signer",
    );
    // Another account's post is untouched.
    let other_path = format!("/posts/{}", ContentId::of(&other).to_text());
    assert_eq!(b.send(get(&other_path)).await.status, StatusCode::OK);
    assert_eq!(posts_count(&pool).await, 2);
}

/// The hub clock of the identity module, which moves the system time to
/// `after` once a start peeked at it: so the peek and the final reading
/// of one start fall on two sides of a certificate boundary.
struct PeekThenJump {
    inner: ws_identity::IdentityDirectory,
    clock: Arc<ManualClock>,
    after: u64,
}

impl ws_core::KeyDirectory for PeekThenJump {
    fn lock_device_key<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        key_id: &'a ws_protocol::KeyId,
    ) -> ws_core::LookupFuture<'a, Option<ws_core::DeviceKeyRecord>> {
        self.inner.lock_device_key(conn, key_id)
    }

    fn device_keys<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        key_ids: &'a [ws_protocol::KeyId],
    ) -> ws_core::LookupFuture<'a, Vec<(ws_protocol::KeyId, ws_core::DeviceKeyRecord)>> {
        self.inner.device_keys(conn, key_ids)
    }

    fn hub_clock<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
    ) -> ws_core::LookupFuture<'a, ws_protocol::UnixTime> {
        self.inner.hub_clock(conn)
    }

    fn peek_hub_clock<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
    ) -> ws_core::LookupFuture<'a, ws_protocol::UnixTime> {
        Box::pin(async move {
            let peeked = self.inner.peek_hub_clock(conn).await?;
            self.clock.set(self.after);
            Ok(peeked)
        })
    }

    fn hub_clock_at_least<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        floor: ws_protocol::UnixTime,
    ) -> ws_core::LookupFuture<'a, ws_protocol::UnixTime> {
        self.inner.hub_clock_at_least(conn, floor)
    }
}

/// The peek of a start is the media key's last second, which the checks
/// accept. The final reading is its valid until, which refuses: the start
/// refuses, stores the final reading and activates nothing.
#[sqlx::test(migrations = false)]
async fn a_start_whose_final_reading_crosses_valid_until_refuses(pool: PgPool) {
    let start = ahead();
    let until = start + 100;
    let clock = Arc::new(ManualClock::new(until - 1));
    stored_clock_at(&pool, &clock, until - 1).await;
    let jumping = PeekThenJump {
        inner: ws_identity::IdentityDirectory::with_clock(clock.clone()),
        clock: clock.clone(),
        after: until,
    };
    let refused =
        ws_api::load_hub_keys(&pool, &jumping, settings(start, until, start + 86_400)).await;
    assert!(
        matches!(
            refused,
            Err(ws_api::RunError::Keys(ws_directory::KeyError::Unusable {
                role: HubKeyRole::Media,
                why: ws_directory::Unusable::Expired { .. },
                ..
            }))
        ),
        "{:?}",
        refused.err()
    );
    assert_eq!(stored_clock(&pool).await, until);
    let active: Vec<u8> = sqlx::query_scalar("SELECT fingerprint FROM directory.configuration")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(active, [0u8; 32]);
}

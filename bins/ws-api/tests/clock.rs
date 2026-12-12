//! The hub's working keys against the real identity clock: the last
//! second a key signs, the first it does not, a system time that goes
//! back, and a restart. The certificates the hub accepted, across a
//! restart with other certificate files. And two deployments that
//! overlap, in both orders.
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
/// A's start reads B's revocation from the database and refuses, and B
/// keeps serving.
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

    let a = Setup::start_manual(
        pool.clone(),
        clock.clone(),
        settings(start - 60, start + 86_400, start + 86_400),
    )
    .await;
    assert!(
        matches!(
            a,
            Err(ws_api::RunError::Keys(ws_directory::KeyError::Unusable {
                role: HubKeyRole::Media,
                ..
            }))
        ),
        "{:?}",
        a.err()
    );

    assert_eq!(
        b.send(get("/directory/hub-keys")).await.status,
        StatusCode::OK
    );
    let envelope = post(&b, &quill, "B still publishes.");
    assert_eq!(
        publish(&b, &quill, &envelope).await.status,
        StatusCode::CREATED
    );
    let path = format!("/posts/{}", ContentId::of(&envelope).to_text());
    assert_eq!(b.send(get(&path)).await.status, StatusCode::OK);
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
        "INSERT INTO directory.hub_key_certificates (certificate_hash, certificate, stored_at)
         VALUES ($1, $2, 0)",
    )
    .bind(&ws_crypto::ContentHash::of(&revocation).as_bytes()[..])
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

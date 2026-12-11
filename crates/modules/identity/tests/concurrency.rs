//! The atomic steps of sections 9.4 and 11 under real concurrency, and the
//! hub clock.
//!
//! Each test makes requests overlap deterministically: it holds a lock in
//! its own transaction, starts the requests on their own connections,
//! waits until Postgres reports them waiting for that lock, and then lets
//! them go. Postgres grants a row lock to its waiters in the order they
//! queued, so when two requests wait for the same row, the one that queued
//! first goes first. No test relies on a sleep for ordering.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use sqlx::PgPool;
use ws_protocol::AccountId;

/// Opens a transaction that holds the lock on the device key `key`: the
/// row lock every acceptance, revocation and replay cleanup takes first.
async fn hold_key_lock(
    pool: &PgPool,
    key: ws_protocol::KeyId,
) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM identity.device_keys WHERE key_id = $1 FOR NO KEY UPDATE")
        .bind(&key.as_bytes()[..])
        .fetch_one(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx
}

fn request_with(path: &str, header: &str) -> Request<Body> {
    Request::get(path)
        .header("whitespace-signature", header)
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"))
}

fn keys_path(account: AccountId) -> String {
    format!("/identity/accounts/{}/keys", hex(account.as_bytes()))
}

async fn replay_records(pool: &PgPool, nonce: [u8; 16]) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM identity.replay_records WHERE nonce = $1")
        .bind(&nonce[..])
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn two_copies_sent_at_once_are_accepted_exactly_once(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let path = keys_path(account.id);
    let header = sign(
        &account.device,
        account.id,
        &hub.audience,
        "GET",
        &path,
        "",
        b"",
        T0,
        None,
    );

    // Both copies pass the signature check, then wait for the key's lock.
    let lock = hold_key_lock(&pool, key_id(&account.device)).await;
    let first = tokio::spawn({
        let hub = hub.clone();
        let request = request_with(&path, &header);
        async move { hub.send(request).await }
    });
    let second = tokio::spawn({
        let hub = hub.clone();
        let request = request_with(&path, &header);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(2).await;
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));

    let a = first.await.unwrap_or_else(|err| panic!("{err}"));
    let b = second.await.unwrap_or_else(|err| panic!("{err}"));
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::UNAUTHORIZED],
        "{a:?} {b:?}"
    );
    let refused = if a.status == StatusCode::OK { &b } else { &a };
    refused.assert_refused(StatusCode::UNAUTHORIZED, "replayed");
}

#[sqlx::test(migrations = false)]
async fn a_request_accepted_before_a_revocation_stands(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let other = device_key();
    hub.add_device(&account, &other).await;
    let device = key_id(&account.device);

    let lock = hold_key_lock(&pool, device).await;
    let request = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_keys_request(account.id, &account.device, account.id, T0);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;
    let revocation = tokio::spawn({
        let hub = hub.clone();
        let envelope = revocation(&account.root, account.id, device, T0);
        let path = format!("/identity/accounts/{}/revocations", account.hex());
        async move {
            hub.post(&path, serde_json::json!({"revocation": b64(&envelope)}))
                .await
        }
    });
    hub.wait_for_lock_waiters(2).await;
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));

    let request = request.await.unwrap_or_else(|err| panic!("{err}"));
    let revocation = revocation.await.unwrap_or_else(|err| panic!("{err}"));
    request.assert_status(StatusCode::OK);
    revocation.assert_status(StatusCode::CREATED);

    // From R on, the key is refused.
    hub.read_keys(&account, &account.device)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
}

#[sqlx::test(migrations = false)]
async fn a_revocation_recorded_while_a_request_is_in_flight_refuses_it(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let device = key_id(&account.device);

    // The revocation queues for the key's lock first. The request has
    // already looked up the key, which was not revoked then, and verified
    // its signature, when it queues behind.
    let lock = hold_key_lock(&pool, device).await;
    let revocation = tokio::spawn({
        let hub = hub.clone();
        let envelope = revocation(&account.root, account.id, device, T0);
        let path = format!("/identity/accounts/{}/revocations", account.hex());
        async move {
            hub.post(&path, serde_json::json!({"revocation": b64(&envelope)}))
                .await
        }
    });
    hub.wait_for_lock_waiters(1).await;
    let request = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_keys_request(account.id, &account.device, account.id, T0);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(2).await;
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));

    let revocation = revocation.await.unwrap_or_else(|err| panic!("{err}"));
    let request = request.await.unwrap_or_else(|err| panic!("{err}"));
    revocation.assert_status(StatusCode::CREATED);
    request.assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
}

#[sqlx::test(migrations = false)]
async fn a_replay_after_cleanup_is_refused_as_expired(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let path = keys_path(account.id);
    let nonce = [1; 16];
    let header = sign(
        &account.device,
        account.id,
        &hub.audience,
        "GET",
        &path,
        "",
        b"",
        T0,
        Some(nonce),
    );
    hub.send(request_with(&path, &header))
        .await
        .assert_status(StatusCode::OK);
    assert_eq!(replay_records(&pool, nonce).await, 1);

    // Past the record's expiry, the next request of the key cleans it up.
    hub.clock.set(T0 + 301);
    hub.read_keys(&account, &account.device)
        .await
        .assert_status(StatusCode::OK);
    assert_eq!(replay_records(&pool, nonce).await, 0);

    hub.send(request_with(&path, &header))
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "expired");
}

#[sqlx::test(migrations = false)]
async fn a_copy_that_waited_while_its_record_was_cleaned_up_is_expired(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let device = key_id(&account.device);
    let path = keys_path(account.id);
    let nonce = [2; 16];
    let header = sign(
        &account.device,
        account.id,
        &hub.audience,
        "GET",
        &path,
        "",
        b"",
        T0,
        Some(nonce),
    );
    hub.send(request_with(&path, &header))
        .await
        .assert_status(StatusCode::OK);

    // At T0 + 300 the copy is still within the skew, so it passes the
    // signature check and waits for the key's lock.
    hub.clock.set(T0 + 300);
    let mut lock = hold_key_lock(&pool, device).await;
    let copy = tokio::spawn({
        let hub = hub.clone();
        let request = request_with(&path, &header);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;

    // Meanwhile, under the lock, the clock moves on and the cleanup deletes
    // the record, exactly as the acceptance step of another request does.
    hub.clock.set(T0 + 301);
    sqlx::query("UPDATE identity.clock SET value = $1")
        .bind(i64::try_from(T0 + 301).unwrap_or_default())
        .execute(&mut *lock)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("DELETE FROM identity.replay_records WHERE key_id = $1 AND expires_at < $2")
        .bind(&device.as_bytes()[..])
        .bind(i64::try_from(T0 + 301).unwrap_or_default())
        .execute(&mut *lock)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(replay_records(&pool, nonce).await, 0);

    // The copy reads the clock only once it holds the lock, so it sees the
    // clock the cleanup acted on.
    let copy = copy.await.unwrap_or_else(|err| panic!("{err}"));
    copy.assert_refused(StatusCode::UNAUTHORIZED, "expired");
}

#[sqlx::test(migrations = false)]
async fn two_creations_racing_for_one_key_id_record_it_once(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let device = device_key();
    let roots = [root_key(), root_key()];
    let mut accounts = Vec::new();
    for root in &roots {
        accounts.push(hub.reserve(root).await);
    }

    // Both creations insert the same key id. They wait for the table lock
    // first, then race for the row.
    let mut lock = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("LOCK TABLE identity.device_keys IN EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let tasks: Vec<_> = roots
        .iter()
        .zip(&accounts)
        .map(|(root, &account)| {
            let hub = hub.clone();
            let certificate = certificate(root, account, &device, T0);
            tokio::spawn(async move { hub.complete(account, &certificate).await })
        })
        .collect();
    hub.wait_for_lock_waiters(2).await;
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));

    let mut replies = Vec::new();
    for task in tasks {
        replies.push(task.await.unwrap_or_else(|err| panic!("{err}")));
    }
    let created: Vec<&Reply> = replies
        .iter()
        .filter(|r| r.status == StatusCode::CREATED)
        .collect();
    let refused: Vec<&Reply> = replies
        .iter()
        .filter(|r| r.status != StatusCode::CREATED)
        .collect();
    assert_eq!(created.len(), 1, "{replies:?}");
    refused[0].assert_refused(StatusCode::CONFLICT, "key_in_use");

    // One account, one device key, and the loser's reservation is open.
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM identity.accounts),
                (SELECT count(*) FROM identity.device_keys),
                (SELECT count(*) FROM identity.reservations)",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(counts, (1, 1, 1));
}

#[sqlx::test(migrations = false)]
async fn the_hub_clock_does_not_go_back_with_the_system_time(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    hub.read_keys(&account, &account.device)
        .await
        .assert_status(StatusCode::OK);

    // The system clock jumps back 1000 seconds.
    hub.clock.set(T0 - 1000);

    // A request signed by a device whose clock agrees with the system
    // passes the signature check at T0 - 1000, but the replay clock is
    // still T0, after the request's expiry.
    hub.read_keys(&account, &account.device)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "expired");

    // Recorded times do not go back either.
    let laptop = device_key();
    let certificate = certificate(&account.root, account.id, &laptop, T0 - 1000);
    let reply = hub.add_certificate(&account, &certificate).await;
    assert_eq!(reply.assert_status(StatusCode::CREATED)["recorded_at"], T0);
    let reservation = hub
        .post(
            "/identity/reservations",
            serde_json::json!({"root_key": b64(root_key().verifying_key().as_bytes())}),
        )
        .await;
    assert_eq!(
        reservation.assert_status(StatusCode::CREATED)["expires_at"],
        T0 + 600
    );

    let stored: i64 = sqlx::query_scalar("SELECT value FROM identity.clock")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(u64::try_from(stored).ok(), Some(T0));

    // Once the system time passes the stored value, the clock follows it.
    hub.clock.set(T0 + 50);
    let second = device_key();
    let certificate = certificate_at(&account, &second, T0 + 50);
    let reply = hub.add_certificate(&account, &certificate).await;
    assert_eq!(
        reply.assert_status(StatusCode::CREATED)["recorded_at"],
        T0 + 50
    );
}

fn certificate_at(account: &Account, device: &ws_crypto::SigningKey, at: u64) -> Vec<u8> {
    certificate(&account.root, account.id, device, at)
}

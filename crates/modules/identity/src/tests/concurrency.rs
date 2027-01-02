//! The atomic steps of sections 9.4 and 11 under real concurrency, the
//! isolation level and lock order of the store, and the hub clock.
//!
//! Two kinds of control make operations overlap without sleeps:
//!
//! - Where a test needs one operation to happen before another, it fixes
//!   that order with a test hook (`crate::hooks`): it arms a named
//!   point, waits until an operation reached it and stops there, starts the
//!   other operation, and then releases the first. No test relies on the
//!   order in which Postgres grants a lock to its waiters.
//! - Where a test only needs operations to overlap, it holds a lock in its
//!   own transaction and waits until Postgres reports the operations
//!   waiting for it. The count proves that they wait, not who goes first.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use ws_core::{KeyRecords, LookupError};
use ws_protocol::AccountId;

use super::common::*;
use super::gated_hub;
use crate::IdentityDirectory;
use crate::hooks::Point;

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
    let (hub, gates) = gated_hub(pool.clone()).await;
    let account = hub.create_account().await;
    let other = device_key();
    hub.add_device(&account, &other).await;

    // The request records its nonce and stops before it commits, holding
    // the key's lock.
    let accepted = gates.arm(Point::RequestAccepted);
    let request = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_keys_request(account.id, &account.device, account.id, T0);
        async move { hub.send(request).await }
    });
    accepted.reached().await;

    // The revocation waits for that lock.
    let revocation = tokio::spawn({
        let hub = hub.clone();
        let envelope = sign_out(&account.device, account.id, T0);
        let path = format!("/identity/accounts/{}/sign-outs", account.hex());
        async move {
            hub.post(&path, serde_json::json!({"sign_out": b64(&envelope)}))
                .await
        }
    });
    hub.wait_for_lock_waiters(1).await;
    accepted.release();

    let request = request.await.unwrap_or_else(|err| panic!("{err}"));
    let revocation = revocation.await.unwrap_or_else(|err| panic!("{err}"));
    request.assert_status(StatusCode::OK);
    revocation.assert_status(StatusCode::CREATED);

    // From R on, the key is refused.
    hub.read_keys(&account, &account.device)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
}

/// A pool on the same database whose transactions default to `REPEATABLE
/// READ`, as a server's database might be configured.
async fn repeatable_read_pool(pool: &PgPool) -> PgPool {
    let options = (*pool.connect_options())
        .clone()
        .options([("default_transaction_isolation", "repeatable read")]);
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let level: String = sqlx::query_scalar("SHOW default_transaction_isolation")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(level, "repeatable read");
    pool
}

#[sqlx::test(migrations = false)]
async fn a_revocation_committed_while_a_request_waits_for_the_lock_refuses_it(pool: PgPool) {
    // The hub's connections default to REPEATABLE READ. A transaction that
    // kept the snapshot it took before it waited for the key's lock would
    // not see the revocation.
    let (hub, gates) = gated_hub(repeatable_read_pool(&pool).await).await;
    let account = hub.create_account().await;

    // The revocation is recorded and holds the key's lock. Revoking leaves
    // the key's row as it is, and the hub clock does not move, so the
    // request's own statements change nothing it would conflict with.
    let recorded = gates.arm(Point::RevocationRecorded);
    let revocation = tokio::spawn({
        let hub = hub.clone();
        let envelope = sign_out(&account.device, account.id, T0);
        let path = format!("/identity/accounts/{}/sign-outs", account.hex());
        async move {
            hub.post(&path, serde_json::json!({"sign_out": b64(&envelope)}))
                .await
        }
    });
    recorded.reached().await;

    // The request looked up the key before the revocation committed, and
    // now waits for the key's lock.
    let request = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_keys_request(account.id, &account.device, account.id, T0);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;
    recorded.release();

    let revocation = revocation.await.unwrap_or_else(|err| panic!("{err}"));
    let request = request.await.unwrap_or_else(|err| panic!("{err}"));
    revocation.assert_status(StatusCode::CREATED);
    request.assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
    let accepted: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.replay_records")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(accepted, 0);
}

/// What commits after a request's call began and before it got the key's lock
/// counts, although nobody holds the key by then: each statement of
/// `identity.accept_request` reads anew. A lock on the whole table keeps the
/// call at that place.
#[sqlx::test(migrations = false)]
async fn what_commits_just_before_a_request_gets_a_free_lock_counts(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    what_commits_before_the_lock_counts(&pool, hub).await;
}

/// The same where the database defaults to `REPEATABLE READ`, at which the
/// statements of the function would share the snapshot from before the lock.
#[sqlx::test(migrations = false)]
async fn what_commits_just_before_the_lock_counts_at_repeatable_read_too(pool: PgPool) {
    let hub = Hub::start(repeatable_read_pool(&pool).await).await;
    what_commits_before_the_lock_counts(&pool, hub).await;
}

async fn what_commits_before_the_lock_counts(pool: &PgPool, hub: Hub) {
    let nonce = [3; 16];
    for (meanwhile, status, code) in [
        (
            "INSERT INTO identity.revocations VALUES ($1, 'sign_out', 'x', 7)",
            StatusCode::UNAUTHORIZED,
            "wrong_signer",
        ),
        (
            "INSERT INTO identity.waiting_revocations VALUES ($1, 'x', 7)",
            StatusCode::UNAUTHORIZED,
            "wrong_signer",
        ),
        (
            "INSERT INTO identity.replay_records
             VALUES ($1, decode(repeat('03', 16), 'hex'), 9000000000)",
            StatusCode::UNAUTHORIZED,
            "replayed",
        ),
        (
            "INSERT INTO identity.suspensions
             SELECT account, decode(repeat('04', 16), 'hex'), 9000000000
             FROM identity.device_keys WHERE key_id = $1",
            StatusCode::FORBIDDEN,
            "account_suspended",
        ),
    ] {
        let account = hub.create_account().await;
        let mut table = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("LOCK TABLE identity.device_keys IN EXCLUSIVE MODE")
            .execute(&mut *table)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let path = keys_path(account.id);
        let (key, audience) = (&account.device, &hub.audience);
        let header = sign(
            key,
            account.id,
            audience,
            "GET",
            &path,
            "",
            b"",
            T0,
            Some(nonce),
        );
        let request = tokio::spawn({
            let hub = hub.clone();
            async move { hub.send(request_with(&path, &header)).await }
        });
        hub.wait_for_lock_waiters(1).await;
        sqlx::query(meanwhile)
            .bind(&key_id(&account.device).as_bytes()[..])
            .execute(&mut *table)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        table.commit().await.unwrap_or_else(|err| panic!("{err}"));
        let reply = request.await.unwrap_or_else(|err| panic!("{err}"));
        reply.assert_refused(status, code);
    }
}

/// A request that waits for its key until it is expired is refused, although no
/// other transaction stored that time: the system time is read after the wait.
#[sqlx::test(migrations = false)]
async fn a_request_that_expires_while_it_waits_for_its_key_is_refused(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let lock = hold_key_lock(&pool, key_id(&account.device)).await;
    let request = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_keys_request(account.id, &account.device, account.id, T0);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;
    hub.clock.set(T0 + 301);
    lock.commit().await.unwrap_or_else(|err| panic!("{err}"));
    let request = request.await.unwrap_or_else(|err| panic!("{err}"));
    request.assert_refused(StatusCode::UNAUTHORIZED, "expired");
    // The refusal stores the time that it acted on.
    assert_eq!(stored_clock(&pool).await, T0 + 301);
}

/// A request that waits for the hub clock acts on the time that the other
/// writer stored, and not on its own.
#[sqlx::test(migrations = false)]
async fn a_request_that_waits_for_the_clock_acts_on_the_later_time(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let mut clock = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("UPDATE identity.clock SET value = value + 301")
        .execute(&mut *clock)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    hub.clock.set(T0 + 1);
    let request = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_keys_request(account.id, &account.device, account.id, T0);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;
    clock.commit().await.unwrap_or_else(|err| panic!("{err}"));
    let request = request.await.unwrap_or_else(|err| panic!("{err}"));
    request.assert_refused(StatusCode::UNAUTHORIZED, "expired");
}

/// A request accepted in one call holds its key until the call ends, so a
/// sign-out at the same moment comes after it. Another transaction that holds
/// the clock keeps the call between the two.
#[sqlx::test(migrations = false)]
async fn a_sign_out_waits_for_a_request_that_is_accepted_in_one_call(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let mut clock = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM identity.clock FOR NO KEY UPDATE")
        .execute(&mut *clock)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    hub.clock.set(T0 + 1);
    let request = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_keys_request(account.id, &account.device, account.id, T0);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;
    // Waiting for the clock, the request holds its key.
    sqlx::query("SELECT 1 FROM identity.device_keys FOR NO KEY UPDATE NOWAIT")
        .execute(&pool)
        .await
        .expect_err("the request holds its key");
    let sign_out = tokio::spawn({
        let hub = hub.clone();
        let envelope = sign_out(&account.device, account.id, T0);
        let path = format!("/identity/accounts/{}/sign-outs", account.hex());
        async move {
            hub.post(&path, serde_json::json!({"sign_out": b64(&envelope)}))
                .await
        }
    });
    hub.wait_for_lock_waiters(2).await;
    clock.commit().await.unwrap_or_else(|err| panic!("{err}"));
    let request = request.await.unwrap_or_else(|err| panic!("{err}"));
    request.assert_status(StatusCode::OK);
    let sign_out = sign_out.await.unwrap_or_else(|err| panic!("{err}"));
    sign_out.assert_status(StatusCode::CREATED);
}

/// Two overlapping sets of keys, each asked for in descending order, wait
/// for a writer that holds the lowest key they share. They hold no other key
/// meanwhile, so the writer gets the rest and nobody waits in a circle, and
/// both see what the writer recorded.
#[sqlx::test(migrations = false)]
async fn several_keys_are_locked_in_order_and_read_after_the_wait(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    for _ in 0..2 {
        hub.add_device(&account, &device_key()).await;
    }
    let directory = Arc::new(IdentityDirectory::with_clock(hub.clock.clone()));
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let keys = directory.account_device_keys(&mut tx, &account.id).await;
    let mut keys = keys.ok().flatten().unwrap_or_default();
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    let first = keys[0];
    let mut writer = hold_key_lock(&pool, first).await;
    keys.reverse();
    let lookups = [keys.clone(), keys[1..].to_vec()].map(|keys| {
        let (pool, directory) = (pool.clone(), Arc::clone(&directory));
        tokio::spawn(async move {
            let mut tx = pool.begin().await?;
            let found = directory.lock_recorded_devices(&mut tx, &keys).await;
            tx.commit().await?;
            found.map(|found| (keys.len(), found))
        })
    });
    hub.wait_for_lock_waiters(2).await;
    sqlx::query("SELECT 1 FROM identity.device_keys WHERE account = $1 FOR NO KEY UPDATE NOWAIT")
        .bind(&account.id.as_bytes()[..])
        .execute(&mut *writer)
        .await
        .unwrap_or_else(|err| panic!("a lookup holds a later key while it waits: {err}"));
    sqlx::query("INSERT INTO identity.revocations VALUES ($1, 'device_revocation', 'x', 7)")
        .bind(&first.as_bytes()[..])
        .execute(&mut *writer)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    writer.commit().await.unwrap_or_else(|err| panic!("{err}"));
    for lookup in lookups {
        let (asked, found) = lookup
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|err: LookupError| panic!("{err}"));
        assert_eq!(found.len(), asked);
        let revoked: Vec<_> = found
            .iter()
            .filter(|(_, device)| device.revocation.is_some())
            .map(|(key, _)| *key)
            .collect();
        assert_eq!(revoked, [first]);
    }
}

/// The device that asks for a revocation signs out after its request was
/// accepted. The step that would record the revocation sees that.
#[sqlx::test(migrations = false)]
async fn a_device_that_ended_meanwhile_revokes_no_other(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let account = hub.create_account().await;
    let laptop = device_key();
    hub.add_device(&account, &laptop).await;
    let envelope = revocation(&account.root, account.id, key_id(&laptop), T0);
    let request = hub.revocation_request(&account, &envelope, &account.device);
    let verified = gates.arm(Point::RevocationVerified);
    let reply = tokio::spawn({
        let hub = hub.clone();
        async move { hub.send(request).await }
    });
    verified.reached().await;
    hub.sign_out(&account, &sign_out(&account.device, account.id, T0))
        .await
        .assert_status(StatusCode::CREATED);
    verified.release();
    let reply = reply.await.unwrap_or_else(|err| panic!("{err}"));
    reply.assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
    hub.read_keys(&account, &laptop)
        .await
        .assert_status(StatusCode::OK);
}

/// Signs `device` of `account` out and stops once the sign-out is recorded,
/// holding the key's lock. Returns the task and the gate to release it.
async fn pause_revocation(
    hub: &Hub,
    gates: &super::Gates,
    account: &Account,
    device: &ws_crypto::SigningKey,
) -> (tokio::task::JoinHandle<Reply>, std::sync::Arc<super::Gate>) {
    let recorded = gates.arm(Point::RevocationRecorded);
    let task = tokio::spawn({
        let hub = hub.clone();
        let envelope = sign_out(device, account.id, T0);
        let path = format!("/identity/accounts/{}/sign-outs", account.hex());
        async move {
            hub.post(&path, serde_json::json!({"sign_out": b64(&envelope)}))
                .await
        }
    });
    recorded.reached().await;
    (task, recorded)
}

#[sqlx::test(migrations = false)]
async fn an_enrolment_retry_that_waited_for_a_revocation_is_refused(pool: PgPool) {
    let (hub, gates) = gated_hub(pool.clone()).await;
    let account = hub.create_account().await;
    let laptop = device_key();
    let certificate = certificate(&account.root, account.id, &laptop, T0);
    hub.add_certificate(&account, &certificate, &laptop)
        .await
        .assert_status(StatusCode::CREATED);

    // The revocation of the laptop is recorded and holds the key's lock.
    let (revoking, recorded) = pause_revocation(&hub, &gates, &account, &laptop).await;

    // A retry of the enrolment, signed again, finds the key recorded and
    // waits for its lock.
    let retry = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_post(
            &format!("/identity/accounts/{}/certificates", account.hex()),
            &serde_json::json!({"certificate": b64(&certificate)}),
            &laptop,
            account.id,
        );
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;
    recorded.release();

    let revoking = revoking.await.unwrap_or_else(|err| panic!("{err}"));
    revoking.assert_status(StatusCode::CREATED);
    let retry = retry.await.unwrap_or_else(|err| panic!("{err}"));
    retry.assert_refused(StatusCode::CONFLICT, "revoked");
    assert_eq!(replay_records_of(&pool, key_id(&laptop)).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_creation_retry_that_waited_for_a_revocation_is_refused(pool: PgPool) {
    let (hub, gates) = gated_hub(pool.clone()).await;
    let root = root_key();
    let device = device_key();
    let id = hub.reserve(&root).await;
    let certificate = certificate(&root, id, &device, T0);
    hub.complete(id, &certificate, &device)
        .await
        .assert_status(StatusCode::CREATED);
    let account = Account { id, root, device };

    // The revocation of the creation key is recorded and holds its lock.
    let (revoking, recorded) = pause_revocation(&hub, &gates, &account, &account.device).await;

    // A retry of the creation, signed again, finds the account created with
    // this certificate and waits for the key's lock.
    let retry = tokio::spawn({
        let hub = hub.clone();
        let request = hub.creation(account.id, &certificate, &account.device);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;
    recorded.release();

    let revoking = revoking.await.unwrap_or_else(|err| panic!("{err}"));
    revoking.assert_status(StatusCode::CREATED);
    let retry = retry.await.unwrap_or_else(|err| panic!("{err}"));
    retry.assert_refused(StatusCode::CONFLICT, "revoked");
    assert_eq!(replay_records_of(&pool, key_id(&account.device)).await, 0);
}

/// The rows of the identity tables, in the order accounts, device keys,
/// reservations and replay records.
async fn row_counts(pool: &PgPool) -> (i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM identity.accounts),
                (SELECT count(*) FROM identity.device_keys),
                (SELECT count(*) FROM identity.reservations),
                (SELECT count(*) FROM identity.replay_records)",
    )
    .fetch_one(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// Sends `request`, stops it once it passed the signature check, sets the
/// system time to `later` and lets it go on to its atomic step.
async fn send_then_set_clock(
    hub: &Hub,
    gates: &super::Gates,
    request: Request<Body>,
    later: u64,
) -> Reply {
    send_then_set_clock_at(hub, gates, Point::RequestVerified, request, later).await
}

/// Sends `request`, stops it at `point`, sets the system time to `later`
/// and lets it go on.
async fn send_then_set_clock_at(
    hub: &Hub,
    gates: &super::Gates,
    point: Point,
    request: Request<Body>,
    later: u64,
) -> Reply {
    let verified = gates.arm(point);
    let task = tokio::spawn({
        let hub = hub.clone();
        async move { hub.send(request).await }
    });
    verified.reached().await;
    hub.clock.set(later);
    verified.release();
    task.await.unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_refused_enrolment_leaves_no_rows_and_keeps_the_clock(pool: PgPool) {
    let (hub, gates) = gated_hub(pool.clone()).await;
    let account = hub.create_account().await;
    let root = root_key();
    let reserved = hub.reserve(&root).await;
    let before = row_counts(&pool).await;
    assert_eq!(before, (1, 1, 1, 1));

    // Each request passes the signature check and stops before its atomic
    // step. Meanwhile the system time moves past the request's expiry, so
    // the hub clock reading in the atomic step refuses it. Nothing of the
    // request is left, the reservation stays open, and the reading the
    // refusal acted on is stored.
    let phone = device_key();
    let creation = hub.creation(reserved, &certificate(&root, reserved, &phone, T0), &phone);
    send_then_set_clock(&hub, &gates, creation, T0 + 301)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "expired");
    assert_eq!(row_counts(&pool).await, before);
    assert_eq!(stored_clock(&pool).await, T0 + 301);

    let laptop = device_key();
    let enrolment = hub.signed_post(
        &format!("/identity/accounts/{}/certificates", account.hex()),
        &serde_json::json!({
            "certificate": b64(&certificate(&account.root, account.id, &laptop, T0 + 301)),
        }),
        &laptop,
        account.id,
    );
    send_then_set_clock(&hub, &gates, enrolment, T0 + 602)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "expired");
    assert_eq!(row_counts(&pool).await, before);
    assert_eq!(stored_clock(&pool).await, T0 + 602);

    // A new hub on the same database, whose system time is back at T0,
    // still starts from the stored reading: a request signed at T0 + 300,
    // within the skew of the system time, is past its expiry.
    let restarted = Hub::start(pool.clone()).await;
    assert_eq!(restarted.now(), T0);
    assert_eq!(stored_clock(&pool).await, T0 + 602);
    restarted
        .send(restarted.signed_keys_request(account.id, &account.device, account.id, T0 + 300))
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "expired");
}

#[sqlx::test(migrations = false)]
async fn a_creation_that_waited_for_its_reservation_reads_the_clock_after(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let root = root_key();
    let device = device_key();
    let account = hub.reserve(&root).await;
    hub.clock.set(T0 + 599);

    // Another transaction, standing in for a competing creation, holds the
    // reservation, while the creation waits for it.
    let mut holder = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM identity.reservations WHERE account = $1 FOR UPDATE")
        .bind(&account.as_bytes()[..])
        .fetch_one(&mut *holder)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let request = hub.creation(
        account,
        &certificate(&root, account, &device, T0 + 599),
        &device,
    );
    let creation = tokio::spawn({
        let hub = hub.clone();
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;

    // It holds the reservation past its expiry, then rolls back.
    hub.clock.set(T0 + 601);
    holder
        .rollback()
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // The creation reads the clock once it holds the reservation, so it
    // finds the reservation expired.
    let creation = creation.await.unwrap_or_else(|err| panic!("{err}"));
    creation.assert_refused(StatusCode::NOT_FOUND, "unknown_account");
    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.accounts")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(accounts, 0);
}

#[sqlx::test(migrations = false)]
async fn the_first_of_two_copies_decides_a_creation_whose_terms_changed(pool: PgPool) {
    let (hub, gates) = gated_hub(pool.clone()).await;
    let [old, new] = ["terms v1", "terms v2"].map(|text| hub.publishing(&[text]));
    let root = root_key();
    for (late, early, answers, accounts) in [
        (&old, &new, [StatusCode::CONFLICT, StatusCode::NOT_FOUND], 0),
        (&new, &old, [StatusCode::CREATED, StatusCode::OK], 1),
    ] {
        let id = hub.reserve(&root).await;
        let device = device_key();
        let body = serde_json::json!({
            "account": hex(id.as_bytes()),
            "certificate": b64(&certificate(&root, id, &device, T0)),
            "terms": {
                "version": "d24a52646caca68ff74fe2234eb81cea6588e7166fc195d54961ec7c0a6a6535",
                "minimum_age": 16,
            },
        });
        let copy = || hub.signed_post("/identity/accounts", &body, &device, id);

        // One copy read the terms of its process and stops before its
        // transaction, while the other one runs to its end.
        let verified = gates.arm(Point::RequestVerified);
        let waiting = tokio::spawn({
            let (hub, request) = (late.clone(), copy());
            async move { hub.send(request).await }
        });
        verified.reached().await;
        let first = early.send(copy()).await;
        verified.release();
        let second = waiting.await.unwrap_or_else(|err| panic!("{err}"));

        assert_eq!(
            [first.status, second.status],
            answers,
            "{first:?} {second:?}"
        );
        let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.terms_acceptances")
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(recorded, accounts);
    }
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
            let request = hub.creation(account, &certificate(root, account, &device, T0), &device);
            tokio::spawn(async move { hub.send(request).await })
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

    // So is an enrolment, which is a signed request too, and nothing is
    // recorded for it.
    let laptop = device_key();
    let certificate = certificate(&account.root, account.id, &laptop, T0 - 1000);
    hub.add_certificate(&account, &certificate, &laptop)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "expired");

    // Recorded times do not go back either.
    let revoked = hub
        .sign_out(&account, &sign_out(&account.device, account.id, T0 - 1000))
        .await;
    assert_eq!(
        revoked.assert_status(StatusCode::CREATED)["recorded_at"],
        T0
    );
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
    let certificate = certificate_at(&account, &laptop, T0 + 50);
    let reply = hub.add_certificate(&account, &certificate, &laptop).await;
    assert_eq!(
        reply.assert_status(StatusCode::CREATED)["recorded_at"],
        T0 + 50
    );
}

async fn revocation_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM identity.revocations")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// Each statement passes its check against the system time, which is
/// ahead of the stored hub clock, and stops before the transaction that
/// records it. Then the system time goes back. The reading that would
/// record it is the stored clock, more than the skew before the
/// statement's own date, so the hub refuses it, records nothing of it
/// and keeps the clock: a key standing with that record would not
/// verify (section 11.3 of the directory protocol).
#[sqlx::test(migrations = false)]
async fn a_statement_dated_past_the_recording_clock_is_refused(pool: PgPool) {
    let (hub, gates) = gated_hub(pool.clone()).await;
    let account = hub.create_account().await;
    let root = root_key();
    let reserved = hub.reserve(&root).await;
    let before = row_counts(&pool).await;
    assert_eq!(stored_clock(&pool).await, T0);
    let ahead = T0 + 301;

    // Account creation.
    hub.clock.set(ahead);
    let phone = device_key();
    let creation = hub.creation(
        reserved,
        &certificate(&root, reserved, &phone, ahead),
        &phone,
    );
    send_then_set_clock(&hub, &gates, creation, T0)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_yet_valid");
    assert_eq!(row_counts(&pool).await, before);
    assert_eq!(stored_clock(&pool).await, T0);

    // Device enrollment.
    hub.clock.set(ahead);
    let laptop = device_key();
    let enrolment = hub.signed_post(
        &format!("/identity/accounts/{}/certificates", account.hex()),
        &serde_json::json!({
            "certificate": b64(&certificate(&account.root, account.id, &laptop, ahead)),
        }),
        &laptop,
        account.id,
    );
    send_then_set_clock(&hub, &gates, enrolment, T0)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_yet_valid");
    assert_eq!(row_counts(&pool).await, before);
    assert_eq!(stored_clock(&pool).await, T0);

    // Sign-out.
    hub.clock.set(ahead);
    let envelope = sign_out(&account.device, account.id, ahead);
    let request = post_request(
        &format!("/identity/accounts/{}/sign-outs", account.hex()),
        &serde_json::json!({"sign_out": b64(&envelope)}).to_string(),
    );
    send_then_set_clock_at(&hub, &gates, Point::RevocationVerified, request, T0)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_yet_valid");
    assert_eq!(revocation_count(&pool).await, 0);
    assert_eq!(stored_clock(&pool).await, T0);

    // At the last second the skew allows, each is recorded, at T0.
    let edge = T0 + 300;
    hub.clock.set(edge);
    let creation = hub.creation(
        reserved,
        &certificate(&root, reserved, &phone, edge),
        &phone,
    );
    let reply = send_then_set_clock(&hub, &gates, creation, T0).await;
    reply.assert_status(StatusCode::CREATED);
    hub.clock.set(edge);
    let envelope = sign_out(&account.device, account.id, edge);
    let request = post_request(
        &format!("/identity/accounts/{}/sign-outs", account.hex()),
        &serde_json::json!({"sign_out": b64(&envelope)}).to_string(),
    );
    let reply = send_then_set_clock_at(&hub, &gates, Point::RevocationVerified, request, T0).await;
    assert_eq!(reply.assert_status(StatusCode::CREATED)["recorded_at"], T0);
    assert_eq!(stored_clock(&pool).await, T0);
}

fn certificate_at(account: &Account, device: &ws_crypto::SigningKey, at: u64) -> Vec<u8> {
    certificate(&account.root, account.id, device, at)
}

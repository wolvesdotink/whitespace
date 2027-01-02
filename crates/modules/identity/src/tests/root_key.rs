//! The records of root key changes: the races of a change with every other
//! step of the account, what the directory module reads, and the migration
//! that adds them.

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;
use ws_core::{KeyDirectory, KeyRecords, Module, RecordedRevocation, RecordedRootKey};
use ws_crypto::SigningKey;
use ws_protocol::UnixTime;
use ws_protocol::limits::NEW_DEVICE_SECS;

use super::common::*;
use super::gated_hub;
use crate::hooks::Point;
use crate::{Identity, IdentityDirectory};

async fn joined<T>(handle: tokio::task::JoinHandle<T>) -> T {
    handle.await.unwrap_or_else(|err| panic!("{err}"))
}

/// Sends `envelope` as a root key change in a task of its own.
fn spawn_change(hub: &Hub, account: &Account, envelope: &[u8]) -> tokio::task::JoinHandle<Reply> {
    spawn_change_by(hub, account, envelope, &account.device)
}

/// As [`spawn_change`], in a request signed by `signer`.
fn spawn_change_by(
    hub: &Hub,
    account: &Account,
    envelope: &[u8],
    signer: &SigningKey,
) -> tokio::task::JoinHandle<Reply> {
    let request = hub.signed_post(
        &format!("/identity/accounts/{}/root-key-changes", account.hex()),
        &json!({"change": b64(envelope)}),
        signer,
        account.id,
    );
    let hub = hub.clone();
    tokio::spawn(async move { hub.send(request).await })
}

/// An enrolment, a revocation and a deletion that the old root key signed
/// pass their verification, then wait for a change, which holds the
/// account. Each is refused, and a lookup that waited too reads the new root
/// key with the change that made it.
#[sqlx::test(migrations = false)]
async fn a_change_that_commits_first_refuses_what_the_old_root_key_signed(pool: PgPool) {
    let (hub, gates) = gated_hub(pool.clone()).await;
    let account = hub.create_account().await;
    let kept = device_key();
    hub.add_device(&account, &kept).await;
    let (id, path) = (account.id, format!("/identity/accounts/{}", account.hex()));
    let new_root = root_key();
    let envelope = hub.root_key_change(&account, &new_root, None, &[&account.device, &kept], &[]);
    let revoked = revocation(&account.root, id, key_id(&kept), T0);
    let verified = gates.arm(Point::RevocationVerified);
    let request = hub.revocation_request(&account, &revoked, &account.device);
    let revoked = tokio::spawn({
        let hub = hub.clone();
        async move { hub.send(request).await }
    });
    verified.reached().await;
    let recorded = gates.arm(Point::ChangeRecorded);
    let change = spawn_change(&hub, &account, &envelope);
    recorded.reached().await;
    verified.release();

    let new_device = device_key();
    let enrolment = hub.signed_post(
        &format!("{path}/certificates"),
        &json!({"certificate": b64(&certificate(&account.root, id, &new_device, T0))}),
        &new_device,
        id,
    );
    let deleted = deletion(&account.root, id, &hub.audience, T0);
    let mut refused: Vec<_> = [
        enrolment,
        hub.deletion_request(&account, &deleted, &account.device),
    ]
    .into_iter()
    .map(|request| {
        let hub = hub.clone();
        tokio::spawn(async move { hub.send(request).await })
    })
    .collect();
    refused.push(revoked);
    let lookup = tokio::spawn({
        let clock = hub.clock.clone();
        async move {
            let mut tx = pool.begin().await?;
            let directory = IdentityDirectory::with_clock(clock);
            Ok::<_, sqlx::Error>(directory.lock_root_keys(&mut tx, &[id]).await)
        }
    });
    hub.wait_for_lock_waiters(4).await;
    recorded.release();

    joined(change).await.assert_status(StatusCode::CREATED);
    for reply in refused {
        joined(reply)
            .await
            .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    }
    let read = joined(lookup).await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        read.unwrap_or_else(|err| panic!("{err}")),
        [(
            id,
            RecordedRootKey {
                root_key: new_root.verifying_key().as_bytes().to_vec(),
                recorded_at: UnixTime::from_secs(T0),
                changes: vec![envelope],
            }
        )]
    );
    // The device goes on, and the account has no third one.
    let keys = hub.read_keys(&account, &kept).await;
    let devices = &keys.assert_status(StatusCode::OK)["devices"];
    assert_eq!(devices.as_array().map(Vec::len), Some(2));
}

/// A copy of a change, another change of the same root key and a backup key
/// that this root key signed pass their verification, then wait for the
/// change.
#[sqlx::test(migrations = false)]
async fn a_copy_of_a_change_gets_its_receipt_and_another_change_is_refused(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let account = hub.create_account().await;
    let change = hub.root_key_change(&account, &root_key(), None, &[&account.device], &[]);
    let other = hub.root_key_change(&account, &root_key(), None, &[&account.device], &[]);
    let mut waiting = Vec::new();
    for envelope in [&change, &other] {
        let verified = gates.arm(Point::ChangeVerified);
        let reply = spawn_change(&hub, &account, envelope);
        verified.reached().await;
        waiting.push((verified, reply));
    }
    let verified = gates.arm(Point::BackupKeyVerified);
    let late = hub.backup_key(&account, &account.root, 1);
    let late = hub.backup_key_request(&account, &late);
    let reply = tokio::spawn({
        let hub = hub.clone();
        async move { hub.send(late).await }
    });
    verified.reached().await;
    waiting.push((verified, reply));
    let recorded = gates.arm(Point::ChangeRecorded);
    let first = spawn_change(&hub, &account, &change);
    recorded.reached().await;
    hub.clock.advance(10);
    let mut replies = Vec::new();
    for (verified, reply) in waiting {
        verified.release();
        replies.push(reply);
    }
    hub.wait_for_lock_waiters(3).await;
    recorded.release();

    let first = joined(first).await;
    let receipt = first.assert_status(StatusCode::CREATED);
    assert_eq!(receipt, &json!({"recorded_at": T0}));
    for refused in replies.split_off(1) {
        joined(refused)
            .await
            .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    }
    for copy in replies {
        assert_eq!(joined(copy).await.assert_status(StatusCode::OK), receipt);
    }
}

/// While a change is recorded, another account asks for the same new root
/// key, and two new accounts for it and for the replaced one.
#[sqlx::test(migrations = false)]
async fn a_root_key_that_a_change_brings_or_replaces_opens_no_other_account(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let (account, other) = (hub.create_account().await, hub.create_account().await);
    let new_root = root_key();
    let envelope = hub.root_key_change(&account, &new_root, None, &[&account.device], &[]);
    let recorded = gates.arm(Point::ChangeRecorded);
    let change = spawn_change(&hub, &account, &envelope);
    recorded.reached().await;

    let envelope = hub.root_key_change(&other, &new_root, None, &[&other.device], &[]);
    let mut waiting = vec![("root_key_in_use", spawn_change(&hub, &other, &envelope))];
    for root in [&new_root, &account.root] {
        let (id, device) = (hub.reserve(root).await, device_key());
        let certified = certificate(root, id, &device, T0);
        let hub = hub.clone();
        let reply = tokio::spawn(async move { hub.complete(id, &certified, &device).await });
        waiting.push(("account_exists", reply));
    }
    hub.wait_for_lock_waiters(3).await;
    recorded.release();

    joined(change).await.assert_status(StatusCode::CREATED);
    for (code, reply) in waiting {
        joined(reply)
            .await
            .assert_refused(StatusCode::CONFLICT, code);
    }
}

/// A change passed its verification when something else about the account
/// commits first.
#[sqlx::test(migrations = false)]
async fn a_change_sees_what_committed_before_its_step(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    for (first, status, code) in [
        ("enrolment", StatusCode::CREATED, ""),
        ("revocation", StatusCode::CONFLICT, "revoked"),
        ("sign-out", StatusCode::UNAUTHORIZED, "wrong_signer"),
        ("deletion", StatusCode::GONE, "account_deleted"),
    ] {
        let account = hub.create_account().await;
        let (kept, new) = (device_key(), device_key());
        hub.add_device(&account, &kept).await;
        let kept_ones = [&account.device, &kept];
        let envelope = hub.root_key_change(&account, &root_key(), None, &kept_ones, &[]);
        let verified = gates.arm(Point::ChangeVerified);
        let change = spawn_change(&hub, &account, &envelope);
        verified.reached().await;
        match first {
            "enrolment" => hub.add_device(&account, &new).await,
            "revocation" => {
                let revoked = revocation(&account.root, account.id, key_id(&kept), T0);
                let reply = hub.revoke(&account, &revoked).await;
                reply.assert_status(StatusCode::CREATED);
            }
            "sign-out" => {
                let ended = sign_out(&account.device, account.id, T0);
                let reply = hub.sign_out(&account, &ended).await;
                reply.assert_status(StatusCode::CREATED);
            }
            _ => {
                let reply = hub.delete_account(&account).await;
                reply.assert_status(StatusCode::ACCEPTED);
            }
        }
        verified.release();
        let reply = joined(change).await;
        if status == StatusCode::CREATED {
            reply.assert_status(status);
            hub.read_keys(&account, &new)
                .await
                .assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
        } else {
            reply.assert_refused(status, code);
        }
    }
}

/// The system clock is ahead when the hub verifies a change, and back when it
/// records it: a change with a time that no verifier would accept yet, and one
/// from a device that is new again.
#[sqlx::test(migrations = false)]
async fn a_change_counts_by_the_clock_that_records_it(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let account = hub.create_account().await;
    let new = device_key();
    hub.add_device(&account, &new).await;
    for (signer, ahead, signed_at, status, code) in [
        (
            &account.device,
            301,
            T0 + 301,
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_yet_valid",
        ),
        (
            &new,
            NEW_DEVICE_SECS,
            T0,
            StatusCode::FORBIDDEN,
            "device_too_new",
        ),
    ] {
        hub.clock.set(signed_at);
        let envelope = hub.root_key_change(&account, &root_key(), None, &[signer], &[]);
        hub.clock.set(T0);
        let accepted = gates.arm(Point::RequestAccepted);
        let change = spawn_change_by(&hub, &account, &envelope, signer);
        accepted.reached().await;
        hub.clock.set(T0 + ahead);
        let verified = gates.arm(Point::ChangeVerified);
        accepted.release();
        verified.reached().await;
        hub.clock.set(T0);
        verified.release();
        joined(change).await.assert_refused(status, code);
    }
}

/// Another module dates something by the hub clock while it holds a key, also
/// one that was revoked before. C is not before that.
#[sqlx::test(migrations = false)]
async fn a_change_is_dated_after_a_lookup_that_holds_any_key_of_the_account(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let revoked = device_key();
    hub.add_device(&account, &revoked).await;
    let ended = sign_out(&revoked, account.id, T0);
    let ended = hub.sign_out(&account, &ended).await;
    ended.assert_status(StatusCode::CREATED);
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let locked = directory.lock_device_key(&mut tx, &key_id(&revoked)).await;
    assert!(locked.is_ok_and(|key| key.is_some()));

    let change = hub.root_key_change(&account, &root_key(), None, &[&account.device], &[]);
    let change = spawn_change(&hub, &account, &change);
    hub.wait_for_lock_waiters(1).await;
    hub.clock.advance(10);
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    let change = joined(change).await;
    let receipt = change.assert_status(StatusCode::CREATED);
    assert_eq!(receipt["recorded_at"], T0 + 10);
}

/// The owner replaces the root key while a thief downloads the export.
#[sqlx::test(migrations = false)]
async fn a_change_does_not_wait_for_an_export(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let account = hub.create_account().await;
    let locked = gates.arm(Point::ExportLocked);
    let (request, _) = hub.begin_export(account.id, &account.device, account.id);
    let export = tokio::spawn({
        let hub = hub.clone();
        async move { hub.send_stream(request).await }
    });
    locked.reached().await;
    let change = hub.root_key_change(&account, &root_key(), None, &[&account.device], &[]);
    let reply = spawn_change(&hub, &account, &change);
    let reply = tokio::time::timeout(WAIT_LIMIT, reply).await;
    locked.release();
    let reply = reply.unwrap_or_else(|err| panic!("{err}"));
    let reply = reply.unwrap_or_else(|err| panic!("{err}"));
    reply.assert_status(StatusCode::CREATED);
    assert_eq!(joined(export).await.0, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_change_is_the_revocation_of_the_keys_it_ends_and_hides_those_it_leaves_out(
    pool: PgPool,
) {
    let hub = Hub::start(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let mut account = hub.create_account().await;
    let [revoked, ended, left_out, revoked_and_left_out] = [(); 4].map(|()| device_key());
    for device in [&revoked, &ended, &left_out, &revoked_and_left_out] {
        hub.add_device(&account, device).await;
    }
    let [revocation, other] = [&revoked, &revoked_and_left_out]
        .map(|key| revocation(&account.root, account.id, key_id(key), T0));
    for envelope in [&revocation, &other] {
        let reply = hub.revoke(&account, envelope).await;
        reply.assert_status(StatusCode::CREATED);
    }

    // The second change lists none of the keys that the first one ended.
    let mut changes: Vec<Vec<u8>> = Vec::new();
    for listed in [&[&revoked, &ended][..], &[]] {
        hub.clock.advance(5);
        let (new_root, kept) = (root_key(), [&account.device]);
        let previous = changes.last().map(Vec::as_slice);
        let change = hub.root_key_change(&account, &new_root, previous, &kept, listed);
        let reply = hub.change_root_key(&account, &change, &account.device);
        reply.await.assert_status(StatusCode::CREATED);
        account.root = new_root;
        changes.push(change);
    }

    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let read = directory.root_key(&mut tx, &account.id).await;
    let read = read.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(read.map(|r| r.changes), Some(changes.clone()));
    for (key, expected) in [
        (&account.device, None),
        (&revoked, Some((revocation, T0))),
        (&ended, Some((changes.swap_remove(0), T0 + 5))),
    ] {
        let devices = directory
            .lock_recorded_devices(&mut tx, &[key_id(key)])
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            devices.into_iter().find_map(|(_, d)| d.revocation),
            expected.map(|(envelope, at)| RecordedRevocation {
                envelope,
                revoked_at: UnixTime::from_secs(at),
            })
        );
    }
    for (key, shown) in [
        (&ended, true),
        (&left_out, false),
        (&revoked_and_left_out, false),
    ] {
        let key = key_id(key);
        let recorded = directory.lock_recorded_devices(&mut tx, &[key]).await;
        assert_eq!(recorded.map(|d| d.len()).ok(), Some(usize::from(shown)));
        let locked = directory.lock_device_key(&mut tx, &key).await;
        assert_eq!(locked.map(|d| d.is_some()).ok(), Some(shown));
        let listed = directory.device_keys(&mut tx, &[key]).await;
        assert_eq!(listed.map(|l| l.len()).ok(), Some(usize::from(shown)));
    }
}

#[sqlx::test(migrations = false)]
async fn the_migration_keeps_accounts_and_their_revocations(pool: PgPool) {
    let migrations = Identity::new().migrations();
    let before = migrations.partition_point(|m| m.version() < 7);
    ws_core::migrate(&pool, "identity", &migrations[..before])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::raw_sql(
        r"INSERT INTO identity.account_ids VALUES (decode(repeat('aa', 16), 'hex'), 1);
          BEGIN;
          INSERT INTO identity.accounts
          VALUES (decode(repeat('aa', 16), 'hex'), '\x41', 1, decode(repeat('01', 32), 'hex'));
          INSERT INTO identity.device_keys
          SELECT decode(repeat('0' || n, 32), 'hex'), decode(repeat('aa', 16), 'hex'), '\x42', '\x43', 1
          FROM generate_series(1, 3) n;
          COMMIT;
          INSERT INTO identity.revocations VALUES
          (decode(repeat('01', 32), 'hex'), 'device_revocation', '\x44', 2),
          (decode(repeat('02', 32), 'hex'), 'sign_out', '\x45', 3);",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));

    ws_core::migrate(&pool, "identity", &migrations)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let kept: Vec<(String, Option<Vec<u8>>, i64)> = sqlx::query_as(
        "SELECT kind, envelope, recorded_at FROM identity.revocations ORDER BY key_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        kept,
        [
            ("device_revocation".to_owned(), Some(vec![0x44]), 2),
            ("sign_out".to_owned(), Some(vec![0x45]), 3),
        ]
    );
    // A row names a change or holds an envelope, never both and never none.
    let record = |kind: &'static str, envelope: Option<&'static [u8]>, change: Option<i32>| {
        sqlx::query(
            "INSERT INTO identity.revocations (key_id, kind, envelope, change_number, recorded_at)
             VALUES (decode(repeat('03', 32), 'hex'), $1, $2, $3, 4)",
        )
        .bind(kind)
        .bind(envelope)
        .bind(change)
        .execute(&pool)
    };
    assert!(record("sign_out", None, None).await.is_err());
    assert!(record("root_key_change", None, None).await.is_err());
    assert!(
        record("root_key_change", Some(b"D"), Some(1))
            .await
            .is_err()
    );
    assert!(record("root_key_change", None, Some(1)).await.is_ok());
}

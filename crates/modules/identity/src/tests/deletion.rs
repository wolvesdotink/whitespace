//! Account deletion against everything that may run at the same time: a
//! request in its acceptance step, an enrolment, another module's
//! standing lock or key lock, and an export.
//!
//! As in `concurrency`, a test fixes which operation goes first with a
//! test hook, then starts the other and waits until Postgres reports it
//! waiting for a lock, then lets the first go on. No test sleeps.

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_core::{AccountStanding, KeyDirectory, KeyRecords, Standing};

use super::common::*;
use super::gated_hub;
use crate::IdentityDirectory;
use crate::hooks::Point;

fn spawn_deletion(hub: &Hub, account: &Account) -> tokio::task::JoinHandle<Reply> {
    let envelope = deletion(&account.root, account.id, &hub.audience, hub.now());
    let request = hub.deletion_request(account, &envelope, &account.device);
    let hub = hub.clone();
    tokio::spawn(async move { hub.send(request).await })
}

async fn joined<T>(handle: tokio::task::JoinHandle<T>) -> T {
    handle.await.unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_deletion_waits_for_a_request_in_its_acceptance_step(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let account = hub.create_account().await;
    let reader = device_key();
    hub.add_device(&account, &reader).await;
    let accepted = gates.arm(Point::RequestAccepted);
    let request = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_keys_request(account.id, &reader, account.id, T0);
        async move { hub.send(request).await }
    });
    accepted.reached().await;
    let deletion = spawn_deletion(&hub, &account);
    // The deletion holds the account and waits for the key the request
    // holds.
    hub.wait_for_lock_waiters(1).await;
    accepted.release();

    // The request was accepted. Its handler reads the keys after the
    // acceptance committed, before or after the deletion did.
    let request = joined(request).await;
    assert!(
        [StatusCode::OK, StatusCode::GONE].contains(&request.status),
        "{request:?}"
    );
    joined(deletion).await.assert_status(StatusCode::ACCEPTED);
    hub.read_keys(&account, &account.device)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
}

#[sqlx::test(migrations = false)]
async fn a_request_that_reaches_its_acceptance_step_during_a_deletion_is_refused(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let account = hub.create_account().await;
    let locked = gates.arm(Point::DeletionLocked);
    let deletion = spawn_deletion(&hub, &account);
    locked.reached().await;
    // The request found its key before the deletion committed, so its
    // signature verifies, and its acceptance step waits for the key.
    let request = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_keys_request(account.id, &account.device, account.id, T0);
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;
    locked.release();

    joined(deletion).await.assert_status(StatusCode::ACCEPTED);
    joined(request)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
    assert_eq!(
        replay_records_of(&hub.pool, key_id(&account.device)).await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn an_enrolment_during_a_deletion_finds_the_account_deleted(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let account = hub.create_account().await;
    let locked = gates.arm(Point::DeletionLocked);
    let deletion = spawn_deletion(&hub, &account);
    locked.reached().await;
    let new_device = device_key();
    let certificate = certificate(&account.root, account.id, &new_device, T0);
    let enrolment = tokio::spawn({
        let hub = hub.clone();
        let request = hub.signed_post(
            &format!("/identity/accounts/{}/certificates", account.hex()),
            &serde_json::json!({"certificate": b64(&certificate)}),
            &new_device,
            account.id,
        );
        async move { hub.send(request).await }
    });
    hub.wait_for_lock_waiters(1).await;
    locked.release();

    joined(deletion).await.assert_status(StatusCode::ACCEPTED);
    joined(enrolment)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.device_keys")
        .fetch_one(&hub.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 0);
}

#[sqlx::test(migrations = false)]
async fn another_modules_standing_lock_and_a_deletion_exclude_each_other(pool: PgPool) {
    let (hub, gates) = gated_hub(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let first = hub.create_account().await;
    let unknown = ws_protocol::AccountId::from_bytes([9; 16]);

    // A writer that holds the lock first: the deletion waits until it
    // commits, so the deletion's handlers see what it wrote.
    let mut writer = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let standing = directory
        .lock_standing(&mut writer, &[first.id, unknown])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(standing, [Standing::Active, Standing::Unknown]);
    let deletion = spawn_deletion(&hub, &first);
    hub.wait_for_lock_waiters(1).await;
    writer.commit().await.unwrap_or_else(|err| panic!("{err}"));
    joined(deletion).await.assert_status(StatusCode::ACCEPTED);

    // A writer that comes while the deletion holds the account waits, and
    // then sees the account deleted.
    let second = hub.create_account().await;
    let locked = gates.arm(Point::DeletionLocked);
    let deletion = spawn_deletion(&hub, &second);
    locked.reached().await;
    let writer = tokio::spawn({
        let pool = pool.clone();
        let clock = hub.clock.clone();
        let ids = [second.id, first.id];
        async move {
            let directory = IdentityDirectory::with_clock(clock);
            let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
            directory
                .lock_standing(&mut tx, &ids)
                .await
                .unwrap_or_else(|err| panic!("{err}"))
        }
    });
    hub.wait_for_lock_waiters(1).await;
    locked.release();
    joined(deletion).await.assert_status(StatusCode::ACCEPTED);
    assert_eq!(joined(writer).await, [Standing::Deleted, Standing::Deleted]);

    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    let mut deleted = directory
        .deleted(&mut conn, &[first.id, second.id, unknown])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    deleted.sort();
    let mut expected = vec![first.id, second.id];
    expected.sort();
    assert_eq!(deleted, expected);
}

/// A locking root key lookup of another module, the directory's, holds
/// the account until its transaction ends, so an answer it stores about
/// the account commits before the deletion and its erasure handler runs
/// after it; and one that comes during the deletion finds no root key. The
/// plain root key read, which a key standing lookup makes while it holds
/// device key locks, waits for nothing, so it never closes a cycle with
/// the deletion, which takes the account before the device keys.
#[sqlx::test(migrations = false)]
async fn a_root_key_lookup_and_a_deletion_exclude_each_other(pool: PgPool) {
    let (hub, gates) = gated_hub(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let first = hub.create_account().await;

    let mut lookup = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let recorded = directory
        .lock_root_key(&mut lookup, &first.id)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(recorded.is_some());
    let deletion = spawn_deletion(&hub, &first);
    hub.wait_for_lock_waiters(1).await;
    lookup.commit().await.unwrap_or_else(|err| panic!("{err}"));
    joined(deletion).await.assert_status(StatusCode::ACCEPTED);

    let second = hub.create_account().await;
    let locked = gates.arm(Point::DeletionLocked);
    let deletion = spawn_deletion(&hub, &second);
    locked.reached().await;
    let mut reader = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let read = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        directory.root_key(&mut reader, &second.id),
    )
    .await
    .unwrap_or_else(|_| panic!("the plain root key read waited for the deletion"))
    .unwrap_or_else(|err| panic!("{err}"));
    assert!(read.is_some(), "the deletion has not committed yet");
    reader.commit().await.unwrap_or_else(|err| panic!("{err}"));
    let lookup = tokio::spawn({
        let pool = pool.clone();
        let clock = hub.clock.clone();
        let id = second.id;
        async move {
            let directory = IdentityDirectory::with_clock(clock);
            let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
            directory
                .lock_root_key(&mut tx, &id)
                .await
                .unwrap_or_else(|err| panic!("{err}"))
        }
    });
    hub.wait_for_lock_waiters(1).await;
    locked.release();
    joined(deletion).await.assert_status(StatusCode::ACCEPTED);
    assert!(joined(lookup).await.is_none());
}

#[sqlx::test(migrations = false)]
async fn a_key_lock_and_a_deletion_exclude_each_other(pool: PgPool) {
    let (hub, gates) = gated_hub(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let first = hub.create_account().await;
    let publishing = device_key();
    hub.add_device(&first, &publishing).await;
    let key = key_id(&publishing);

    // A post published under the key's lock commits before the deletion
    // takes the key.
    let mut publisher = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let record = directory
        .lock_device_key(&mut publisher, &key)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(record.map(|r| r.account), Some(first.id));
    let deletion = spawn_deletion(&hub, &first);
    hub.wait_for_lock_waiters(1).await;
    publisher
        .commit()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    joined(deletion).await.assert_status(StatusCode::ACCEPTED);

    // One that comes during the deletion finds no key.
    let second = hub.create_account().await;
    let key = key_id(&second.device);
    let locked = gates.arm(Point::DeletionLocked);
    let deletion = spawn_deletion(&hub, &second);
    locked.reached().await;
    let publisher = tokio::spawn({
        let pool = pool.clone();
        let clock = hub.clock.clone();
        async move {
            let directory = IdentityDirectory::with_clock(clock);
            let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
            directory
                .lock_device_key(&mut tx, &key)
                .await
                .unwrap_or_else(|err| panic!("{err}"))
        }
    });
    hub.wait_for_lock_waiters(1).await;
    locked.release();
    joined(deletion).await.assert_status(StatusCode::ACCEPTED);
    assert_eq!(joined(publisher).await, None);
}

#[sqlx::test(migrations = false)]
async fn a_deletion_waits_for_a_running_export(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let account = hub.create_account().await;
    let locked = gates.arm(Point::ExportLocked);
    let (request, recipient) = hub.begin_export(account.id, &account.device, account.id);
    let export = tokio::spawn({
        let hub = hub.clone();
        async move { hub.send_stream(request).await }
    });
    locked.reached().await;

    // A second export of the account is refused at once.
    hub.send(hub.export_request(account.id, &account.device, account.id))
        .await
        .assert_refused(StatusCode::CONFLICT, "export_in_progress");

    let deletion = spawn_deletion(&hub, &account);
    hub.wait_for_lock_waiters(1).await;
    locked.release();

    let (status, _, sealed, failed) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!failed);
    let body = hub
        .open_export(&recipient, &sealed)
        .unwrap_or_else(|err| panic!("{err}"));
    let lines = json_lines(&body);
    assert_eq!(lines[0]["type"], "header");
    assert_eq!(lines[1]["kind"], "account");
    assert_eq!(lines.last().map(|l| l["type"].clone()), Some("end".into()));
    joined(deletion).await.assert_status(StatusCode::ACCEPTED);
}

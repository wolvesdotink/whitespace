//! The export's limits and its races with a deletion: the shared slots,
//! the account's own export lock, the deadline from acceptance, a reader
//! that goes away, a snapshot that a deletion overtakes, the
//! deletion's checks before and under its locks, and how long the export
//! holds the configuration row a start takes.
//!
//! As in `deletion`, hooks fix the order of operations. A slot that
//! another process holds is a session advisory lock that the test takes on
//! a connection of its own.

use std::time::Duration;

use axum::http::StatusCode;
use std::sync::Arc;

use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{Connection, PgConnection, PgPool};
use tokio::time::Instant;
use ws_protocol::identity::ExportOpenError;

use super::common::*;
use super::proxy::Proxy;
use super::{Gates, gated_hub, gated_hub_with};
use crate::env::ExportLimits;
use crate::hooks::Point;
use crate::store::{EXPORT_SLOT_CLASS, MAX_EXPORTS};

async fn joined<T>(handle: tokio::task::JoinHandle<T>) -> T {
    handle.await.unwrap_or_else(|err| panic!("{err}"))
}

/// A connection outside the test pool.
async fn connection(pool: &PgPool) -> PgConnection {
    PgConnection::connect_with(&pool.connect_options())
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// Takes export slot `n` the way another process's export would, on a
/// connection of its own, until the connection closes.
async fn hold_slot(pool: &PgPool, n: i32) -> PgConnection {
    let mut conn = connection(pool).await;
    sqlx::query("SELECT pg_advisory_lock($1, $2)")
        .bind(EXPORT_SLOT_CLASS)
        .bind(n)
        .execute(&mut conn)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    conn
}

/// How many export slots some session holds.
async fn slots_held(pool: &PgPool) -> i64 {
    let mut conn = connection(pool).await;
    let held: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks
         WHERE locktype = 'advisory' AND granted AND classid = $1::oid AND objsubid = 2
           AND database = (SELECT oid FROM pg_database WHERE datname = current_database())",
    )
    .bind(i64::from(EXPORT_SLOT_CLASS))
    .fetch_one(&mut conn)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    conn.close().await.unwrap_or_else(|err| panic!("{err}"));
    held
}

/// Waits until no session holds an export slot and no backend waits for a
/// lock: every export ended and released what it held.
async fn wait_until_released(pool: &PgPool) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while slots_held(pool).await > 0 {
        assert!(Instant::now() < deadline, "an export kept its slot");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    lock_waiters(pool, 0).await;
}

/// Reads a response body until it ends or fails: the bytes that arrived
/// and whether it failed.
async fn read_body(response: axum::response::Response) -> (Vec<u8>, bool) {
    use futures_util::StreamExt;
    let mut stream = response.into_body().into_data_stream();
    let mut bytes = Vec::new();
    while let Some(next) = stream.next().await {
        match next {
            Ok(chunk) => bytes.extend_from_slice(&chunk),
            Err(_) => return (bytes, true),
        }
    }
    (bytes, false)
}

/// Limits under which the export's statements wait for a lock longer
/// than any wait of a test, so only a cancel or the deadline ends them.
fn patient_locks() -> ExportLimits {
    ExportLimits {
        lock_timeout: WAIT_LIMIT * 2,
        ..ExportLimits::default()
    }
}

fn small_chunks() -> ExportLimits {
    ExportLimits {
        chunk_len: 64,
        channel_chunks: 1,
        ..ExportLimits::default()
    }
}

/// What [`Hub::send_stream`] returns: status, headers, bytes, and whether
/// the body failed.
type Streamed = (StatusCode, axum::http::HeaderMap, Vec<u8>, bool);

/// Starts an export of `account` in a task and returns what the device
/// keeps and the task, which ends with the status, the bytes and whether
/// the body failed.
fn spawn_export(hub: &Hub, account: &Account) -> (Recipient, tokio::task::JoinHandle<Streamed>) {
    let (request, recipient) = hub.begin_export(account.id, &account.device, account.id);
    let task = tokio::spawn({
        let hub = hub.clone();
        async move { hub.send_stream(request).await }
    });
    (recipient, task)
}

fn spawn_deletion_signed_at(
    hub: &Hub,
    account: &Account,
    at: u64,
) -> tokio::task::JoinHandle<Reply> {
    let envelope = deletion(&account.root, account.id, &hub.audience, at);
    let request = hub.deletion_request(account, &envelope, &account.device);
    let hub = hub.clone();
    tokio::spawn(async move { hub.send(request).await })
}

async fn deleted_rows(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM identity.deleted_accounts")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

async fn erasures(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM ws_core.erasures")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

// The race with a deletion that overtakes the export's snapshot.

#[sqlx::test(migrations = false)]
async fn an_export_overtaken_by_a_deletion_answers_gone(pool: PgPool) {
    let (hub, gates) = gated_hub_with(pool, |identity| identity).await;
    let account = hub.create_account().await;
    let snapshot = gates.arm(Point::ExportSnapshot);
    let (_, export) = spawn_export(&hub, &account);
    snapshot.reached().await;
    // The export holds its snapshot and no row lock. The deletion commits.
    hub.delete_account(&account)
        .await
        .assert_status(StatusCode::ACCEPTED);
    snapshot.release();

    // The lock finds the row deleted after the snapshot. The route rolls
    // back, looks again on a new snapshot and finds the deletion.
    let (status, _, body, _) = joined(export).await;
    assert_eq!(
        status,
        StatusCode::GONE,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let problem: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    assert_eq!(problem["code"], "account_deleted");
    wait_until_released(&hub.pool).await;
}

#[sqlx::test(migrations = false)]
async fn an_export_whose_rows_changed_after_its_snapshot_tries_again(pool: PgPool) {
    let (hub, gates) = gated_hub_with(pool, |identity| identity).await;
    let account = hub.create_account().await;
    let snapshot = gates.arm(Point::ExportSnapshot);
    let (recipient, export) = spawn_export(&hub, &account);
    snapshot.reached().await;
    // A change of a row the export locks that is not a deletion.
    sqlx::query("UPDATE identity.account_ids SET issued_at = issued_at WHERE account = $1")
        .bind(&account.id.as_bytes()[..])
        .execute(&hub.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    snapshot.release();

    let (status, _, sealed, failed) = joined(export).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&sealed)
    );
    assert!(!failed);
    let lines = json_lines(
        &hub.open_export(&recipient, &sealed)
            .unwrap_or_else(|e| panic!("{e}")),
    );
    assert_eq!(lines.last().map(|l| l["type"].clone()), Some("end".into()));
}

// The fence.

/// Whether a start could take the configuration row now, as the
/// activation does, exclusively, without waiting.
async fn start_takes_the_configuration(pool: &PgPool) -> bool {
    let mut conn = connection(pool).await;
    let mut tx = conn.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let taken =
        sqlx::query("SELECT 1 FROM test_fence.configuration WHERE singleton FOR UPDATE NOWAIT")
            .execute(&mut *tx)
            .await;
    let _ = tx.rollback().await;
    match taken {
        Ok(_) => true,
        Err(err) if err.as_database_error().and_then(|e| e.code()).as_deref() == Some("55P03") => {
            false
        }
        Err(err) => panic!("{err}"),
    }
}

/// The export holds the configuration row from its check until the header
/// is signed. While it writes the bundle, a start takes the row at once.
#[sqlx::test(migrations = false)]
async fn a_start_does_not_wait_for_a_running_export(pool: PgPool) {
    let (hub, gates) = gated_hub_with(pool, |identity| identity).await;
    let account = hub.create_account().await;
    let locked = gates.arm(Point::ExportLocked);
    let writing = gates.arm(Point::ExportWriting);
    let (recipient, export) = spawn_export(&hub, &account);
    locked.reached().await;
    assert!(
        !start_takes_the_configuration(&hub.pool).await,
        "the export holds its fence before it signs"
    );
    locked.release();
    writing.reached().await;
    assert!(
        start_takes_the_configuration(&hub.pool).await,
        "a start waits for a running export"
    );
    writing.release();
    let (status, _, sealed, failed) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!failed);
    assert!(hub.open_export(&recipient, &sealed).is_ok());
    wait_until_released(&hub.pool).await;
}

// The slots and the account's export lock.

#[sqlx::test(migrations = false)]
async fn the_slots_bound_exports_across_processes(pool: PgPool) {
    let (hub, gates) = gated_hub_with(pool, |identity| identity).await;
    let account = hub.create_account().await;
    let other = hub.create_account().await;
    // Three exports of other processes hold three slots.
    let mut others = Vec::new();
    for n in 0..MAX_EXPORTS - 1 {
        others.push(hold_slot(&hub.pool, n).await);
    }
    let locked = gates.arm(Point::ExportLocked);
    let (recipient, export) = spawn_export(&hub, &account);
    locked.reached().await;
    assert_eq!(slots_held(&hub.pool).await, i64::from(MAX_EXPORTS));

    // The fifth export is refused, for another account and for the same
    // one: at capacity, the slots decide first.
    hub.send(hub.export_request(other.id, &other.device, other.id))
        .await
        .assert_refused(StatusCode::TOO_MANY_REQUESTS, "export_busy");
    hub.send(hub.export_request(account.id, &account.device, account.id))
        .await
        .assert_refused(StatusCode::TOO_MANY_REQUESTS, "export_busy");

    // With a slot free, the same account is refused by its own export
    // lock, and another account is not.
    let freed = others.pop().unwrap_or_else(|| panic!("a held slot"));
    freed.close().await.unwrap_or_else(|err| panic!("{err}"));
    hub.send(hub.export_request(account.id, &account.device, account.id))
        .await
        .assert_refused(StatusCode::CONFLICT, "export_in_progress");
    let other_lines = hub.export_lines(&other).await;
    assert_eq!(other_lines[0]["account"], other.hex());

    locked.release();
    let (status, _, sealed, failed) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!failed);
    assert!(hub.open_export(&recipient, &sealed).is_ok());
    for conn in others {
        conn.close().await.unwrap_or_else(|err| panic!("{err}"));
    }
    // Every slot and lock came back.
    wait_until_released(&hub.pool).await;
    let lines = hub.export_lines(&account).await;
    assert_eq!(lines[0]["account"], account.hex());
}

#[sqlx::test(migrations = false)]
async fn a_deletion_during_an_export_is_refused_and_changes_nothing(pool: PgPool) {
    let (hub, gates) = gated_hub_with(pool, |identity| {
        identity.with_deletion_lock_timeout(Duration::from_millis(50))
    })
    .await;
    let account = hub.create_account().await;
    let writing = gates.arm(Point::ExportWriting);
    let (recipient, export) = spawn_export(&hub, &account);
    writing.reached().await;
    let clock_before = stored_clock(&hub.pool).await;

    hub.delete_account(&account)
        .await
        .assert_refused(StatusCode::CONFLICT, "account_busy");
    assert_eq!(deleted_rows(&hub.pool).await, 0);
    assert_eq!(erasures(&hub.pool).await, 0);
    assert_eq!(stored_clock(&hub.pool).await, clock_before);

    writing.release();
    let (status, _, sealed, failed) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!failed);
    assert!(hub.open_export(&recipient, &sealed).is_ok());
    // Once the export ended, the deletion goes through.
    wait_until_released(&hub.pool).await;
    hub.delete_account(&account)
        .await
        .assert_status(StatusCode::ACCEPTED);
}

// A reader that goes away, and the deadline.

/// Starts the export of `account` without reading its body, lets it take
/// its locks, then makes its first read of device keys wait for a table
/// lock that the returned connection, outside the hub's pool, holds in an
/// open transaction. Returns the response once that read waits. End the
/// transaction with [`end_block`].
async fn export_blocked_in_a_query(
    hub: &Hub,
    gates: &super::Gates,
    account: &Account,
) -> ((Recipient, axum::response::Response), PgConnection) {
    export_blocked_by(hub, gates, account, &hub.pool).await
}

/// As [`export_blocked_in_a_query`], with the blocking connection opened
/// to the database of `blocker_pool`, with its settings.
async fn export_blocked_by(
    hub: &Hub,
    gates: &super::Gates,
    account: &Account,
    blocker_pool: &PgPool,
) -> ((Recipient, axum::response::Response), PgConnection) {
    let locked = gates.arm(Point::ExportLocked);
    let (request, recipient) = hub.begin_export(account.id, &account.device, account.id);
    let response = tokio::spawn({
        let router = hub.router.clone();
        async move {
            use tower::ServiceExt;
            router
                .oneshot(request)
                .await
                .unwrap_or_else(|err| match err {})
        }
    });
    locked.reached().await;
    let mut blocker = connection(blocker_pool).await;
    for statement in [
        "BEGIN",
        "LOCK TABLE identity.device_keys IN ACCESS EXCLUSIVE MODE",
    ] {
        sqlx::query(statement)
            .execute(&mut blocker)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    locked.release();
    let response = joined(response).await;
    assert_eq!(response.status(), StatusCode::OK);
    hub.wait_for_lock_waiters(1).await;
    ((recipient, response), blocker)
}

/// Ends the transaction of [`export_blocked_in_a_query`] and its
/// connection.
async fn end_block(mut blocker: PgConnection) {
    sqlx::query("ROLLBACK")
        .execute(&mut blocker)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    blocker.close().await.unwrap_or_else(|err| panic!("{err}"));
}

#[sqlx::test(migrations = false)]
async fn a_reader_that_leaves_during_a_query_frees_the_export_at_once(pool: PgPool) {
    // One connection in the hub's pool, which the export holds: ending the
    // export must not need another one.
    let single = single_connection_pool(&pool).await;
    let (hub, gates) = gated_hub_with(single.clone(), |identity| {
        identity.with_export_limits(patient_locks())
    })
    .await;
    let account = hub.create_account().await;
    let ((_, response), blocker) = export_blocked_in_a_query(&hub, &gates, &account).await;
    // The reader goes away while the export's query waits. The export
    // closes its connection, the server finds the socket closed at its
    // next check, ends the query and the session, and the slot and locks
    // come back before the table lock ends, long before the deadline.
    drop(response);
    wait_until_released(&hub.pool).await;
    end_block(blocker).await;
    // The pool's one connection is free again.
    tokio::time::timeout(WAIT_LIMIT, hub.delete_account(&account))
        .await
        .unwrap_or_else(|_| panic!("the export kept the pool's connection"))
        .assert_status(StatusCode::ACCEPTED);
    single.close().await;
}

#[sqlx::test(migrations = false)]
async fn a_server_that_refuses_the_client_check_still_exports(pool: PgPool) {
    // An interval beyond the setting's range: the server refuses it, as a
    // server without the check refuses any nonzero value.
    let (hub, _gates) = gated_hub_with(pool, |identity| {
        identity.with_export_limits(ExportLimits {
            client_check_interval: Some(Duration::from_secs(30 * 24 * 3600)),
            ..ExportLimits::default()
        })
    })
    .await;
    let account = hub.create_account().await;
    let lines = hub.export_lines(&account).await;
    assert_eq!(lines.last().map(|l| l["type"].clone()), Some("end".into()));
    wait_until_released(&hub.pool).await;
}

#[sqlx::test(migrations = false)]
async fn the_server_ends_an_export_blocked_past_its_deadline(pool: PgPool) {
    // One connection in the hub's pool, and the export's query waits for a
    // lock that is held beyond the deadline. The reader stays. The server
    // ends the query and the transaction at the deadline by itself.
    let single = single_connection_pool(&pool).await;
    let (hub, gates) = gated_hub_with(single.clone(), |identity| {
        identity.with_export_limits(ExportLimits {
            deadline: Duration::from_secs(3),
            client_check_interval: None,
            ..patient_locks()
        })
    })
    .await;
    let account = hub.create_account().await;
    let ((recipient, response), blocker) = export_blocked_in_a_query(&hub, &gates, &account).await;
    let (sealed, failed) = read_body(response).await;
    assert!(failed, "the body ends with an error");
    assert!(matches!(
        hub.open_export(&recipient, &sealed),
        Err(ExportOpenError::Incomplete)
    ));
    // The table lock is still held, so only the server's timeouts can have
    // ended the export's backend and freed its slot and locks.
    wait_until_released(&hub.pool).await;
    end_block(blocker).await;
    tokio::time::timeout(WAIT_LIMIT, hub.delete_account(&account))
        .await
        .unwrap_or_else(|_| panic!("the export kept the pool's connection"))
        .assert_status(StatusCode::ACCEPTED);
    single.close().await;
}

#[sqlx::test(migrations = false)]
async fn waiting_for_a_pool_connection_counts_against_the_deadline(pool: PgPool) {
    // The pool waits far longer than the deadline for a connection. The
    // export gives up at its deadline.
    let single = single_connection_pool(&pool).await;
    let (hub, gates) = gated_hub_with(single.clone(), |identity| {
        identity.with_export_limits(ExportLimits {
            deadline: Duration::from_secs(1),
            ..ExportLimits::default()
        })
    })
    .await;
    let account = hub.create_account().await;
    let accepted = gates.arm(Point::ExportAccepted);
    let (_, export) = spawn_export(&hub, &account);
    accepted.reached().await;
    // The request was accepted. Now the pool's only connection is taken.
    let held = single.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    accepted.release();
    let (status, _, body, _) = tokio::time::timeout(WAIT_LIMIT, joined(export))
        .await
        .unwrap_or_else(|_| panic!("the export waited for the pool past its deadline"));
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let problem: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    assert_eq!(problem["code"], "export_busy");
    drop(held);
    single.close().await;
}

#[sqlx::test(migrations = false)]
async fn a_reader_that_leaves_while_the_export_waits_for_it_frees_the_export(pool: PgPool) {
    let (hub, gates) =
        gated_hub_with(pool, |identity| identity.with_export_limits(small_chunks())).await;
    let account = hub.create_account().await;
    // Enough replay records for many more chunks than the channel holds.
    for _ in 0..40 {
        hub.read_keys(&account, &account.device)
            .await
            .assert_status(StatusCode::OK);
    }
    let (request, _) = hub.begin_export(account.id, &account.device, account.id);
    let writing = gates.arm(Point::ExportWriting);
    let response = {
        use tower::ServiceExt;
        hub.router
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|err| match err {})
    };
    writing.reached().await;
    writing.release();
    // Read the opening and one chunk, then leave while the writer waits
    // for room in the channel.
    let mut stream = response.into_body().into_data_stream();
    {
        use futures_util::StreamExt;
        for _ in 0..2 {
            assert!(matches!(stream.next().await, Some(Ok(_))));
        }
    }
    drop(stream);
    wait_until_released(&hub.pool).await;
    hub.delete_account(&account)
        .await
        .assert_status(StatusCode::ACCEPTED);
}

#[sqlx::test(migrations = false)]
async fn an_export_past_its_deadline_ends_incomplete_and_frees_everything(pool: PgPool) {
    let (hub, gates) = gated_hub_with(pool, |identity| {
        identity.with_export_limits(ExportLimits {
            deadline: Duration::from_secs(1),
            ..ExportLimits::default()
        })
    })
    .await;
    let account = hub.create_account().await;
    // The writer stops at the hook and never goes on: the deadline,
    // counted from the request's acceptance, ends it.
    let writing = gates.arm(Point::ExportWriting);
    let (recipient, export) = spawn_export(&hub, &account);
    writing.reached().await;
    let (status, _, sealed, failed) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    assert!(failed, "the body ends with an error");
    assert!(matches!(
        hub.open_export(&recipient, &sealed),
        Err(ExportOpenError::Incomplete)
    ));
    wait_until_released(&hub.pool).await;
    let lines = hub.export_lines(&account).await;
    assert_eq!(lines.last().map(|l| l["type"].clone()), Some("end".into()));
}

// A database that stops answering. The pool's permit must come back at
// every ending without the database's help.

/// How soon after an export ends its pool permit must be back.
const PERMIT_BOUND: Duration = Duration::from_secs(1);

/// Waits until `pool`, a pool of one connection whose connection the
/// export held, holds no connection: the export gave its permit back.
async fn permit_returned(pool: &PgPool) {
    let deadline = Instant::now() + PERMIT_BOUND;
    while pool.size() > 0 {
        assert!(
            Instant::now() < deadline,
            "the export kept its pool permit past {PERMIT_BOUND:?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[sqlx::test(migrations = false)]
async fn a_complete_export_returns_its_permit_when_the_database_stops_answering(pool: PgPool) {
    let proxy = Proxy::start(&pool).await;
    let single = proxy.single_connection_pool(&pool).await;
    let (hub, gates) = gated_hub_with(single.clone(), |identity| identity).await;
    let account = hub.create_account().await;
    let ended = gates.arm(Point::ExportEnded);
    let (recipient, export) = spawn_export(&hub, &account);
    ended.reached().await;
    // The last chunk is queued. From now on the database answers nothing.
    proxy.freeze();
    ended.release();
    let (status, _, sealed, failed) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!failed);
    assert!(hub.open_export(&recipient, &sealed).is_ok());
    permit_returned(&single).await;
}

#[sqlx::test(migrations = false)]
async fn a_left_export_returns_its_permit_when_the_database_stops_answering(pool: PgPool) {
    let proxy = Proxy::start(&pool).await;
    let single = proxy.single_connection_pool(&pool).await;
    let (hub, gates) = gated_hub_with(single.clone(), |identity| identity).await;
    let account = hub.create_account().await;
    let writing = gates.arm(Point::ExportWriting);
    let (request, _) = hub.begin_export(account.id, &account.device, account.id);
    let response = {
        use tower::ServiceExt;
        hub.router
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|err| match err {})
    };
    writing.reached().await;
    // The writer's next query gets no answer, and no new connection gets
    // one either.
    proxy.freeze();
    writing.release();
    // check-allow(test-clock): gives the writer time to block on the frozen database; the assertion below holds however long it takes.
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(response);
    permit_returned(&single).await;
}

#[sqlx::test(migrations = false)]
async fn an_export_past_its_deadline_returns_its_permit_when_the_database_stops_answering(
    pool: PgPool,
) {
    let proxy = Proxy::start(&pool).await;
    let single = proxy.single_connection_pool(&pool).await;
    let (hub, gates) = gated_hub_with(single.clone(), |identity| {
        identity.with_export_limits(ExportLimits {
            deadline: Duration::from_secs(2),
            ..ExportLimits::default()
        })
    })
    .await;
    let account = hub.create_account().await;
    let writing = gates.arm(Point::ExportWriting);
    let (recipient, export) = spawn_export(&hub, &account);
    writing.reached().await;
    proxy.freeze();
    writing.release();
    let (status, _, sealed, failed) = tokio::time::timeout(WAIT_LIMIT, joined(export))
        .await
        .unwrap_or_else(|_| panic!("the export's body did not end"));
    assert_eq!(status, StatusCode::OK);
    assert!(failed, "the body ends with an error");
    assert!(matches!(
        hub.open_export(&recipient, &sealed),
        Err(ExportOpenError::Incomplete)
    ));
    permit_returned(&single).await;
}

#[sqlx::test(migrations = false)]
async fn a_failed_export_returns_its_permit(pool: PgPool) {
    // The export's backend is terminated while its query waits: the module
    // fails with a database error.
    let single = single_connection_pool(&pool).await;
    let (hub, gates) = gated_hub_with(single.clone(), |identity| {
        identity.with_export_limits(patient_locks())
    })
    .await;
    let account = hub.create_account().await;
    let ((recipient, response), blocker) = export_blocked_by(&hub, &gates, &account, &pool).await;
    let mut admin = connection(&pool).await;
    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
         WHERE datname = current_database() AND wait_event_type = 'Lock'",
    )
    .execute(&mut admin)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    admin.close().await.unwrap_or_else(|err| panic!("{err}"));
    let (sealed, failed) = tokio::time::timeout(WAIT_LIMIT, read_body(response))
        .await
        .unwrap_or_else(|_| panic!("the export's body did not end"));
    assert!(failed, "the body ends with an error");
    assert!(matches!(
        hub.open_export(&recipient, &sealed),
        Err(ExportOpenError::Incomplete)
    ));
    permit_returned(&single).await;
    end_block(blocker).await;
    single.close().await;
}

// Limits the session inherits from the server, the database or the role.

/// A hub whose pool connects with `options`, and whose sessions inherit
/// `settings` the way a role or database default would set them, with
/// export limits `limits`. The migrations run first on `pool`, without the
/// settings, so a short inherited limit cannot end them.
async fn hub_with_session_defaults(
    pool: PgPool,
    options: PgConnectOptions,
    settings: &[(&str, &str)],
    limits: ExportLimits,
) -> (Hub, Arc<Gates>) {
    drop(gated_hub(pool).await);
    let session = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(SINGLE_POOL_ACQUIRE)
        .connect_with(options.options(settings.iter().copied()))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    gated_hub_with(session, |identity| identity.with_export_limits(limits)).await
}

/// Runs an export whose query waits for a table lock, in sessions that
/// inherit `settings`, and checks that the server ends it by itself, with
/// the table lock still held, once `limit` passed: an export of `deadline`
/// whose reader stays.
async fn the_server_ends_a_blocked_export(
    pool: PgPool,
    settings: &[(&str, &str)],
    deadline: Duration,
    limit: Duration,
) {
    let limits = ExportLimits {
        deadline,
        client_check_interval: None,
        ..patient_locks()
    };
    let options = (*pool.connect_options()).clone();
    let (hub, gates) = hub_with_session_defaults(pool.clone(), options, settings, limits).await;
    let account = hub.create_account().await;
    let started = Instant::now();
    let ((recipient, response), blocker) = export_blocked_by(&hub, &gates, &account, &pool).await;
    let (sealed, failed) = tokio::time::timeout(WAIT_LIMIT, read_body(response))
        .await
        .unwrap_or_else(|_| panic!("the export's body did not end"));
    assert!(failed, "the body ends with an error");
    assert!(matches!(
        hub.open_export(&recipient, &sealed),
        Err(ExportOpenError::Incomplete)
    ));
    // The blocker still holds the table lock, so only the server's own
    // timers can end the export's backend.
    wait_until_released(&pool).await;
    let took = started.elapsed();
    assert!(took < limit, "the server ended the export after {took:?}");
    end_block(blocker).await;
}

#[sqlx::test(migrations = false)]
async fn an_inherited_longer_transaction_timeout_does_not_outlast_the_deadline(pool: PgPool) {
    // The inherited timer starts at `BEGIN` and outlasts every wait of the
    // test. The export's own timer must replace it.
    the_server_ends_a_blocked_export(
        pool,
        &[("transaction_timeout", "60s")],
        Duration::from_secs(3),
        WAIT_LIMIT,
    )
    .await;
}

#[sqlx::test(migrations = false)]
async fn inherited_longer_limits_do_not_outlast_the_deadline(pool: PgPool) {
    the_server_ends_a_blocked_export(
        pool,
        &[
            ("transaction_timeout", "60s"),
            ("statement_timeout", "60s"),
            ("idle_in_transaction_session_timeout", "60s"),
            ("lock_timeout", "60s"),
        ],
        Duration::from_secs(2),
        WAIT_LIMIT,
    )
    .await;
}

#[sqlx::test(migrations = false)]
async fn an_inherited_longer_statement_timeout_does_not_outlast_the_deadline(pool: PgPool) {
    the_server_ends_a_blocked_export(
        pool,
        &[("statement_timeout", "60s")],
        Duration::from_secs(3),
        WAIT_LIMIT,
    )
    .await;
}

#[sqlx::test(migrations = false)]
async fn an_inherited_shorter_transaction_timeout_still_ends_the_export(pool: PgPool) {
    // The export's deadline is 15 minutes. The shorter inherited limit
    // stays in force: the export does not lift it.
    the_server_ends_a_blocked_export(
        pool,
        &[("transaction_timeout", "2s")],
        ExportLimits::default().deadline,
        Duration::from_secs(15),
    )
    .await;
}

#[sqlx::test(migrations = false)]
async fn an_inherited_longer_idle_timeout_does_not_outlast_the_deadline(pool: PgPool) {
    // The hub stops talking to the server while the export's session is
    // idle in its transaction: only the server's timers can end it.
    let proxy = Proxy::start(&pool).await;
    let limits = ExportLimits {
        deadline: Duration::from_secs(2),
        ..ExportLimits::default()
    };
    let (hub, gates) = hub_with_session_defaults(
        pool.clone(),
        proxy.options(&pool),
        &[("idle_in_transaction_session_timeout", "60s")],
        limits,
    )
    .await;
    let account = hub.create_account().await;
    let writing = gates.arm(Point::ExportWriting);
    let (recipient, export) = spawn_export(&hub, &account);
    writing.reached().await;
    proxy.freeze();
    writing.release();
    // The proxy holds the hub's sockets open, so the server sees no
    // closed connection either.
    wait_until_released(&pool).await;
    let (status, _, sealed, failed) = tokio::time::timeout(WAIT_LIMIT, joined(export))
        .await
        .unwrap_or_else(|_| panic!("the export's body did not end"));
    assert_eq!(status, StatusCode::OK);
    assert!(failed, "the body ends with an error");
    assert!(matches!(
        hub.open_export(&recipient, &sealed),
        Err(ExportOpenError::Incomplete)
    ));
}

#[sqlx::test(migrations = false)]
async fn a_server_timeout_while_preparing_answers_export_busy(pool: PgPool) {
    // The server's transaction timer ends preparation long before the
    // export's own deadline, while the export waits for the account's
    // row. The session is gone, and the route answers busy all the same.
    let options = (*pool.connect_options()).clone();
    let (hub, _gates) = hub_with_session_defaults(
        pool.clone(),
        options,
        &[("transaction_timeout", "1s")],
        patient_locks(),
    )
    .await;
    let account = hub.create_account().await;
    let mut holder = connection(&pool).await;
    let mut tx = holder.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM identity.accounts WHERE account = $1 FOR UPDATE")
        .bind(&account.id.as_bytes()[..])
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = tokio::time::timeout(
        WAIT_LIMIT,
        hub.send(hub.export_request(account.id, &account.device, account.id)),
    )
    .await
    .unwrap_or_else(|_| panic!("the export did not answer"));
    reply.assert_refused(StatusCode::TOO_MANY_REQUESTS, "export_busy");
    tx.rollback().await.unwrap_or_else(|err| panic!("{err}"));
    holder.close().await.unwrap_or_else(|err| panic!("{err}"));
    wait_until_released(&pool).await;
}

#[sqlx::test(migrations = false)]
async fn a_server_timeout_during_a_deletion_answers_account_busy(pool: PgPool) {
    // The deletion's session inherits a statement timeout shorter than
    // the deletion's lock timeout. Waiting behind an export, the
    // deletion's statement is cancelled by that timer.
    let options = (*pool.connect_options()).clone();
    let (hub, gates) = hub_with_session_defaults(
        pool.clone(),
        options,
        &[("statement_timeout", "1s")],
        ExportLimits::default(),
    )
    .await;
    let account = hub.create_account().await;
    let writing = gates.arm(Point::ExportWriting);
    let (_, export) = spawn_export(&hub, &account);
    writing.reached().await;
    tokio::time::timeout(WAIT_LIMIT, hub.delete_account(&account))
        .await
        .unwrap_or_else(|_| panic!("the deletion did not answer"))
        .assert_refused(StatusCode::CONFLICT, "account_busy");
    writing.release();
    let (status, _, _, failed) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!failed);
    assert_eq!(deleted_rows(&pool).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_deletion_keeps_a_shorter_inherited_lock_timeout(pool: PgPool) {
    // The deletion's own lock timeout is five seconds. The session
    // inherits 200 ms, and the deletion does not lift it.
    let options = (*pool.connect_options()).clone();
    let (hub, gates) = hub_with_session_defaults(
        pool.clone(),
        options,
        &[("lock_timeout", "200ms")],
        ExportLimits::default(),
    )
    .await;
    let account = hub.create_account().await;
    let writing = gates.arm(Point::ExportWriting);
    let (_, export) = spawn_export(&hub, &account);
    writing.reached().await;
    let started = Instant::now();
    hub.delete_account(&account)
        .await
        .assert_refused(StatusCode::CONFLICT, "account_busy");
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(3),
        "the deletion waited {took:?}"
    );
    writing.release();
    let (status, _, _, _) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
}

// The deletion's own checks.

#[sqlx::test(migrations = false)]
async fn a_deletion_that_does_not_verify_takes_no_lock(pool: PgPool) {
    let (hub, gates) = gated_hub_with(pool, |identity| identity).await;
    let account = hub.create_account().await;
    let writing = gates.arm(Point::ExportWriting);
    let (_, export) = spawn_export(&hub, &account);
    writing.reached().await;

    // Signed by another root key: refused at once, while the export still
    // holds the account, without waiting for its lock.
    let stranger = root_key();
    let forged = deletion(&stranger, account.id, &hub.audience, hub.now());
    let refused = hub.delete(&account, &forged).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{:?}", refused.body);
    lock_waiters(&hub.pool, 0).await;

    // A valid deletion waits for the export, with nothing queued before it.
    let valid = spawn_deletion_signed_at(&hub, &account, hub.now());
    hub.wait_for_lock_waiters(1).await;
    writing.release();
    let (status, _, _, _) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    joined(valid).await.assert_status(StatusCode::ACCEPTED);
}

#[sqlx::test(migrations = false)]
async fn an_expired_deletion_stays_expired_after_the_clock_goes_back(pool: PgPool) {
    let (hub, gates) = gated_hub_with(pool, |identity| identity).await;
    let account = hub.create_account().await;
    let envelope = deletion(&account.root, account.id, &hub.audience, T0);
    let accepted = gates.arm(Point::RequestAccepted);
    let late = spawn_deletion_signed_at(&hub, &account, T0);
    accepted.reached().await;
    hub.clock.set(T0 + 301);
    accepted.release();
    joined(late)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expired");
    // The refusal stored the reading it acted on.
    assert_eq!(stored_clock(&hub.pool).await, T0 + 301);

    // The system clock goes back into the deletion's window. The hub clock
    // does not, and the copy is still refused.
    hub.clock.set(T0 + 150);
    hub.delete(&account, &envelope)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expired");
    assert_eq!(deleted_rows(&hub.pool).await, 0);
    // With the system clock right again, the account still stands.
    hub.clock.set(T0 + 400);
    hub.read_keys(&account, &account.device)
        .await
        .assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_deletion_that_waits_too_long_for_the_clock_row_is_busy(pool: PgPool) {
    let (hub, gates) = gated_hub_with(pool, |identity| {
        identity.with_deletion_lock_timeout(Duration::from_millis(50))
    })
    .await;
    let account = hub.create_account().await;
    let verified = gates.arm(Point::DeletionVerified);
    let deletion = spawn_deletion_signed_at(&hub, &account, hub.now());
    verified.reached().await;
    // The deletion must raise the stored clock, so it needs the clock row.
    hub.clock.set(T0 + 10);
    let mut holder = connection(&hub.pool).await;
    let mut tx = holder.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT value FROM identity.clock FOR UPDATE")
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    verified.release();
    joined(deletion)
        .await
        .assert_refused(StatusCode::CONFLICT, "account_busy");
    tx.rollback().await.unwrap_or_else(|err| panic!("{err}"));
    holder.close().await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(deleted_rows(&hub.pool).await, 0);
    assert_eq!(erasures(&hub.pool).await, 0);
    hub.delete_account(&account)
        .await
        .assert_status(StatusCode::ACCEPTED);
}

// The directory key's certificate, checked for each export.

#[sqlx::test(migrations = false)]
async fn an_export_needs_a_signer_certificate_valid_at_its_time(pool: PgPool) {
    let (hub, _gates) = gated_hub(pool).await;
    let account = hub.create_account().await;

    // One second before the certificate ends, by the hub clock: the export
    // is sent, and a device that reads it at that time opens it.
    hub.clock.set(SIGNER_VALID_UNTIL - 1);
    let (recipient, export) = spawn_export(&hub, &account);
    let (status, _, sealed, failed) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!failed);
    let lines = json_lines(
        &hub.open_export(&recipient, &sealed)
            .unwrap_or_else(|e| panic!("{e}")),
    );
    assert_eq!(lines[0]["exported_at"], SIGNER_VALID_UNTIL - 1);

    // The same hub, without a restart, once the certificate ended: no
    // export is sent, and nothing of one stays behind.
    hub.clock.set(SIGNER_VALID_UNTIL);
    hub.send(hub.export_request(account.id, &account.device, account.id))
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "export_unavailable");
    wait_until_released(&hub.pool).await;
}

// The configuration fence of the directory key.

/// A process whose hub key configuration is not the active one signs no
/// export header: the export answers 503 `hub_key_unusable`, as every
/// other use of the directory key does, and leaves no slot or lock behind.
#[sqlx::test(migrations = false)]
async fn an_export_of_a_process_whose_configuration_is_not_active_is_refused(pool: PgPool) {
    let (hub, _gates) = gated_hub(pool).await;
    let account = hub.create_account().await;
    hub.configuration_active
        .store(false, std::sync::atomic::Ordering::SeqCst);
    hub.send(hub.export_request(account.id, &account.device, account.id))
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hub_key_unusable");
    wait_until_released(&hub.pool).await;

    // Once the configuration is the active one again, the same account
    // exports: the refusal kept nothing of the export.
    hub.configuration_active
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (recipient, export) = spawn_export(&hub, &account);
    let (status, _, sealed, failed) = joined(export).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!failed);
    hub.open_export(&recipient, &sealed)
        .unwrap_or_else(|e| panic!("{e}"));
}
